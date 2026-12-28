//! ratatui panel for rex-snippets.
//!
//! Layout, interaction model, icon set, modal system and mouse handling follow
//! rex-ssh: a header row of icon buttons with an inline search control, a
//! list with hover actions, a detail pane, a
//! hint bar, rounded modals and a toast line above the hint bar.

use crate::icons::{self, Icon, IconSet};
use crate::model::{parse_tags, Snippet};
use crate::paths::Paths;
use crate::settings::{self, EffectiveSettings, ResolvedSettings};
use crate::storage;
use crate::theme::{self, ToastLevel};
use crossterm::cursor::Show;
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState,
    Wrap,
};
use ratatui::{Frame, Terminal};
use std::io::{self, BufRead, BufReader, IsTerminal, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/* ------------------------------------------------------------------ */
/* Bridge client                                                       */
/* ------------------------------------------------------------------ */

struct BridgeClient {
    socket: PathBuf,
    reader: Option<BufReader<Box<dyn crate::platform::traits::IpcStream>>>,
    next_id: u64,
}

impl BridgeClient {
    fn new(socket: &str) -> Self {
        Self {
            socket: PathBuf::from(socket),
            reader: None,
            next_id: 1,
        }
    }

    fn connect(&mut self) -> Result<(), String> {
        let mut last_err = String::new();
        for attempt in 0..20 {
            match crate::platform::current().ipc().connect(&self.socket) {
                Ok(stream) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                    self.reader = Some(BufReader::new(stream));
                    return Ok(());
                }
                Err(e) => {
                    last_err = e.to_string();
                    if attempt < 19 {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        }
        Err(format!("bridge not ready: {last_err}"))
    }

    fn call(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        if self.reader.is_none() {
            self.connect()?;
        }
        let id = format!("panel-{}", self.next_id);
        self.next_id += 1;
        let req = serde_json::json!({"id": id, "method": method, "params": params});
        let line = format!("{req}\n");
        let result = (|| -> Result<serde_json::Value, String> {
            let reader = self
                .reader
                .as_mut()
                .ok_or_else(|| "bridge not connected".to_string())?;
            reader
                .get_mut()
                .write_all(line.as_bytes())
                .map_err(|e| format!("bridge write failed: {e}"))?;
            reader
                .get_mut()
                .flush()
                .map_err(|e| format!("bridge flush failed: {e}"))?;
            loop {
                let mut resp_line = String::new();
                let n = reader
                    .read_line(&mut resp_line)
                    .map_err(|e| format!("bridge read failed: {e}"))?;
                if n == 0 {
                    return Err("bridge connection closed".to_string());
                }
                let parsed: serde_json::Value = match serde_json::from_str(resp_line.trim()) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                if parsed.get("id").and_then(|v| v.as_str()) != Some(id.as_str()) {
                    continue;
                }
                if parsed.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                    return Ok(parsed
                        .get("result")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null));
                }
                let err = parsed
                    .get("error")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "bridge request failed".to_string());
                let detail = parsed
                    .get("error_params")
                    .and_then(|p| p.get("error"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if !detail.is_empty() && !err.contains(detail) {
                    return Err(format!("{err}: {detail}"));
                }
                return Err(err);
            }
        })();
        if result.is_err() {
            self.reader = None;
        }
        result
    }
}

/* ------------------------------------------------------------------ */
/* Icons and language                                                  */
/* ------------------------------------------------------------------ */

fn icons() -> &'static IconSet {
    &icons::UNICODE_TEXT
}

fn tr(app: &App, zh: &'static str, en: &'static str) -> &'static str {
    settings::t(app.lang, zh, en)
}

/* ------------------------------------------------------------------ */
/* State                                                               */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Btn {
    New,
    Layout,
    Settings,
    Search,
    SearchClear,
    Help,
    FormSave,
    FormCancel,
    SettingsSave,
    SettingsReset,
    SettingsCancel,
    DeleteCancel,
    DeleteConfirm,
    HelpClose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowAction {
    Edit,
    Delete,
    Run,
    Insert,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HitAction {
    Row(usize),
    RowAction(usize, RowAction),
    Button(Btn),
    SelectField(usize),
    SelectOption(usize),
    /// Form or settings field click; the index is stored in `usize::MAX - idx`.
    Field(usize),
    /// Click on the trailing clear glyph of a form or settings input.
    ClearField(usize),
    OpenRepo,
}

#[derive(Debug, Clone)]
struct Toast {
    message: String,
    level: ToastLevel,
    expires: Instant,
}

#[derive(Debug, Clone)]
struct FormState {
    id: Option<String>,
    name: String,
    command: String,
    tags: String,
    description: String,
    focus: usize,
    error: Option<String>,
}

const F_NAME: usize = 0;
const F_COMMAND: usize = 1;
const F_TAGS: usize = 2;
const F_DESC: usize = 3;
const FORM_FIELDS: usize = 4;

impl FormState {
    fn new() -> Self {
        Self {
            id: None,
            name: String::new(),
            command: String::new(),
            tags: String::new(),
            description: String::new(),
            focus: F_NAME,
            error: None,
        }
    }

    fn from_snippet(s: &Snippet) -> Self {
        Self {
            id: Some(s.id.clone()),
            name: s.name.clone(),
            command: s.command.clone(),
            tags: s.tags.join(", "),
            description: s.description.clone(),
            focus: F_NAME,
            error: None,
        }
    }

    fn field_at_mut(&mut self, idx: usize) -> Option<&mut String> {
        match idx {
            F_NAME => Some(&mut self.name),
            F_COMMAND => Some(&mut self.command),
            F_TAGS => Some(&mut self.tags),
            F_DESC => Some(&mut self.description),
            _ => None,
        }
    }

    fn field_mut(&mut self) -> &mut String {
        self.field_at_mut(self.focus).expect("form field")
    }

    fn validate(&self) -> Result<(String, String, String), String> {
        let name = self.name.trim().to_string();
        let command = self.command.trim_end().to_string();
        if command.trim().is_empty() {
            return Err("命令不能为空".to_string());
        }
        Ok((name, command, self.description.trim().to_string()))
    }
}

const S_LAYOUT: usize = 0;
const S_RATIO: usize = 1;
const S_OVERLAY_RATIO: usize = 2;
const S_LANGUAGE: usize = 3;
const S_CONFIRM: usize = 4;
const S_HINTS: usize = 5;
const S_BTN_SAVE: usize = 6;
const S_BTN_RESET: usize = 7;
const S_BTN_CANCEL: usize = 8;
const S_FIELDS: usize = 9;

#[derive(Debug, Clone)]
struct SettingsState {
    panel_layout: String,
    panel_ratio: String,
    overlay_ratio: String,
    language: String,
    confirm_delete: bool,
    show_key_hints: bool,
    focus: usize,
    error: Option<String>,
    reset_pending: bool,
}

#[derive(Debug, Clone)]
struct SelectState {
    field: usize,
    settings: bool,
    options: Vec<(String, String)>,
    current: usize,
    cursor: usize,
}

#[derive(Debug, Clone)]
enum Modal {
    Help { scroll: u16 },
    DeleteConfirm { focus: usize },
    Form(FormState),
    Settings(SettingsState),
}

#[derive(Debug, Clone)]
struct RowItem {
    snippet: Snippet,
}

struct App {
    paths: Paths,
    bridge: BridgeClient,
    settings: ResolvedSettings,
    lang: &'static str,
    rows: Vec<RowItem>,
    selected: usize,
    search: String,
    search_mode: bool,
    search_cursor_visible: bool,
    list_scroll: usize,
    modal: Option<Modal>,
    select: Option<SelectState>,
    toast: Option<Toast>,
    hits: Vec<(Rect, HitAction)>,
    mouse_pos: Option<(u16, u16)>,
    last_click: Option<(Instant, usize)>,
    quit: bool,
}

impl App {
    fn new(paths: Paths, bridge: BridgeClient) -> Self {
        let settings = ResolvedSettings::load(&paths);
        let lang = settings::resolved_language(&settings.effective.language);
        let mut app = Self {
            paths,
            bridge,
            settings,
            lang,
            rows: Vec::new(),
            selected: 0,
            search: String::new(),
            search_mode: false,
            search_cursor_visible: true,
            list_scroll: 0,
            modal: None,
            select: None,
            toast: None,
            hits: Vec::new(),
            mouse_pos: None,
            last_click: None,
            quit: false,
        };
        app.refresh_data(None);
        if let Err(e) = app.bridge.call("ping", serde_json::json!({})) {
            app.toast(ToastLevel::Warn, format!("bridge: {e}"));
        }
        app
    }

    fn icons(&self) -> &'static IconSet {
        icons()
    }

    fn effective(&self) -> &EffectiveSettings {
        &self.settings.effective
    }

    fn toast(&mut self, level: ToastLevel, message: impl Into<String>) {
        self.toast = Some(Toast {
            message: message.into(),
            level,
            expires: Instant::now() + Duration::from_secs(3),
        });
    }

    /* ---------------- data ---------------- */

    fn refresh_data(&mut self, keep_id: Option<&str>) {
        let file = match storage::load_snippets(&self.paths) {
            Ok(f) => f,
            Err(e) => {
                self.toast(ToastLevel::Error, format!("读取失败: {e}"));
                return;
            }
        };
        let wanted = keep_id
            .map(str::to_string)
            .or_else(|| self.selected_snippet().map(|s| s.id.clone()));
        let query = self.search.clone();
        let mut rows: Vec<RowItem> = Vec::new();
        for snippet in file.snippets {
            if !snippet.matches(&query) {
                continue;
            }
            rows.push(RowItem { snippet });
        }
        rows.sort_by(|a, b| {
            a.snippet
                .display_name()
                .to_lowercase()
                .cmp(&b.snippet.display_name().to_lowercase())
        });
        self.rows = rows;
        if let Some(id) = wanted {
            if let Some(pos) = self.rows.iter().position(|r| r.snippet.id == id) {
                self.selected = pos;
            }
        }
        if self.rows.is_empty() {
            self.selected = 0;
        } else {
            self.selected = self.selected.min(self.rows.len() - 1);
        }
    }

    fn selected_snippet(&self) -> Option<&Snippet> {
        self.rows.get(self.selected).map(|r| &r.snippet)
    }

    fn selected_snippet_cloned(&self) -> Option<Snippet> {
        self.rows.get(self.selected).map(|r| r.snippet.clone())
    }

    fn visible_row_indexes(&self) -> Vec<usize> {
        (0..self.rows.len()).collect()
    }

    fn move_selection_by(&mut self, delta: isize) {
        let visible = self.visible_row_indexes();
        if visible.is_empty() {
            return;
        }
        let pos = visible
            .iter()
            .position(|i| *i == self.selected)
            .unwrap_or(0) as isize;
        let next = (pos + delta).clamp(0, visible.len() as isize - 1) as usize;
        self.selected = visible[next];
    }

    fn move_selection(&mut self, down: bool) {
        let visible = self.visible_row_indexes();
        if visible.is_empty() {
            return;
        }
        let pos = visible.iter().position(|i| *i == self.selected);
        let next = match pos {
            Some(p) if down => (p + 1).min(visible.len() - 1),
            Some(p) => p.saturating_sub(1),
            None => 0,
        };
        self.selected = visible[next];
    }

    /* ---------------- mutations ---------------- */

    fn save_form(&mut self, form: FormState) {
        let (name, command, description) = match form.validate() {
            Ok(v) => v,
            Err(e) => {
                let mut next = form;
                next.error = Some(e);
                self.modal = Some(Modal::Form(next));
                return;
            }
        };
        let tags = parse_tags(&form.tags);
        let now = crate::model::now_iso();
        let id = form.id.clone();
        let result = storage::update_snippets(&self.paths, |file| {
            if let Some(id) = &id {
                let existing = file
                    .snippets
                    .iter_mut()
                    .find(|s| &s.id == id)
                    .ok_or_else(|| "Snippet 不存在".to_string())?;
                existing.name = name.clone();
                existing.command = command.clone();
                existing.tags = tags.clone();
                existing.description = description.clone();
                existing.updated_at = now.clone();
                Ok(existing.id.clone())
            } else {
                let s = Snippet::new(&name, &command, tags.clone(), &description);
                let id = s.id.clone();
                file.snippets.push(s);
                Ok(id)
            }
        });
        match result {
            Ok(id) => {
                self.modal = None;
                self.refresh_data(Some(&id));
                self.toast(ToastLevel::Ok, tr(self, "已保存", "Saved"));
            }
            Err(e) => {
                let mut next = form;
                next.error = Some(e);
                self.modal = Some(Modal::Form(next));
            }
        }
    }

    fn delete_selected(&mut self) {
        let Some(snippet) = self.selected_snippet_cloned() else {
            return;
        };
        let result = storage::update_snippets(&self.paths, |file| {
            file.snippets.retain(|s| s.id != snippet.id);
            Ok(())
        });
        self.modal = None;
        match result {
            Ok(()) => {
                self.refresh_data(None);
                self.toast(ToastLevel::Ok, tr(self, "已删除", "Deleted"));
            }
            Err(e) => self.toast(ToastLevel::Error, e),
        }
    }

    fn insert_selected(&mut self) {
        let Some(snippet) = self.selected_snippet_cloned() else {
            return;
        };
        let params = serde_json::json!({ "command": snippet.command });
        match self.bridge.call("insert", params) {
            Ok(_) => {
                self.quit = true;
            }
            Err(e) => {
                let msg = if e.starts_with("err.input_failed") {
                    tr(
                        self,
                        "插入失败：需要 Rex 服务器 1.1.0-preview（API rev 69）及以上版本提供 input 方法",
                        "Insert failed: requires Rex server 1.1.0-preview (API rev 69) or newer with the input method",
                    )
                    .to_string()
                } else {
                    format!("{}: {e}", tr(self, "插入失败", "Insert failed"))
                };
                self.toast(ToastLevel::Error, msg);
            }
        }
    }

    fn run_selected(&mut self) {
        let Some(snippet) = self.selected_snippet_cloned() else {
            return;
        };
        let params = serde_json::json!({ "command": snippet.command });
        match self.bridge.call("run", params) {
            Ok(_) => {
                self.quit = true;
            }
            Err(e) => {
                let msg = if e.starts_with("err.input_failed") {
                    tr(
                        self,
                        "运行失败：需要 Rex 服务器 1.1.0-preview（API rev 69）及以上版本提供 input 方法",
                        "Run failed: requires Rex server 1.1.0-preview (API rev 69) or newer with the input method",
                    )
                    .to_string()
                } else {
                    format!("{}: {e}", tr(self, "运行失败", "Run failed"))
                };
                self.toast(ToastLevel::Error, msg);
            }
        }
    }

    /// Ask the bridge to close the panel block and quit. Used for every
    /// user-initiated close so the panel block disappears immediately instead
    /// of waiting for the bridge's polling tick (same flow as rex-ssh).
    fn request_close(&mut self) {
        let _ = self.bridge.call("close_panel", serde_json::json!({}));
        self.quit = true;
    }

    fn open_form_new(&mut self) {
        self.modal = Some(Modal::Form(FormState::new()));
    }

    fn open_form_edit(&mut self) {
        if let Some(snippet) = self.selected_snippet_cloned() {
            self.modal = Some(Modal::Form(FormState::from_snippet(&snippet)));
        }
    }

    fn open_delete_confirm(&mut self) {
        if self.selected_snippet().is_none() {
            return;
        }
        if self.effective().confirm_delete {
            self.modal = Some(Modal::DeleteConfirm { focus: 0 });
        } else {
            self.delete_selected();
        }
    }

    fn settings_state_from(&self) -> SettingsState {
        let eff = self.effective();
        SettingsState {
            panel_layout: eff.panel_layout.clone(),
            panel_ratio: format!("{:.2}", eff.panel_ratio),
            overlay_ratio: format!("{:.2}", eff.overlay_ratio),
            language: eff.language.clone(),
            confirm_delete: eff.confirm_delete,
            show_key_hints: eff.show_key_hints,
            focus: S_LAYOUT,
            error: None,
            reset_pending: false,
        }
    }

    /// State after hitting Reset: defaults from `EffectiveSettings::default()`,
    /// applied to disk only when saved (same as rex-ssh).
    fn reset_settings_state(&self, focus: usize) -> SettingsState {
        let eff = EffectiveSettings::default();
        SettingsState {
            panel_layout: eff.panel_layout,
            panel_ratio: format!("{:.2}", eff.panel_ratio),
            overlay_ratio: format!("{:.2}", eff.overlay_ratio),
            language: eff.language,
            confirm_delete: eff.confirm_delete,
            show_key_hints: eff.show_key_hints,
            focus,
            error: None,
            reset_pending: true,
        }
    }

    fn open_settings(&mut self) {
        let state = self.settings_state_from();
        self.modal = Some(Modal::Settings(state));
    }

    /// Toggle between sidecar and overlay from the header button or `l` key.
    /// Saves the setting, asks the bridge to rebuild the panel, then quits.
    fn switch_layout_toggle(&mut self) {
        let old_layout = self.settings.effective.panel_layout.clone();
        let new_layout = if old_layout == "sidecar" {
            "overlay"
        } else {
            "sidecar"
        }
        .to_string();
        let mut eff = self.effective().clone();
        eff.panel_layout = new_layout.clone();
        if let Err(e) = settings::save_effective(&self.paths, &eff) {
            self.toast(
                ToastLevel::Error,
                format!(
                    "{}: {e}",
                    tr(self, "保存布局设置失败", "Failed to save layout setting")
                ),
            );
            return;
        }
        let params = serde_json::json!({
            "layout": new_layout,
            "ratio": eff.panel_ratio,
            "overlay_ratio": eff.overlay_ratio,
        });
        match self.bridge.call("switch_layout", params) {
            Ok(_) => {
                self.quit = true;
            }
            Err(e) => {
                let mut restore = self.effective().clone();
                restore.panel_layout = old_layout;
                let _ = settings::save_effective(&self.paths, &restore);
                let _ = self.refresh_settings();
                self.toast(
                    ToastLevel::Error,
                    format!(
                        "{}: {e}",
                        tr(self, "切换布局失败", "Failed to switch layout")
                    ),
                );
            }
        }
    }

    fn refresh_settings(&mut self) -> Result<(), String> {
        self.settings = ResolvedSettings::load(&self.paths);
        self.lang = settings::resolved_language(&self.settings.effective.language);
        Ok(())
    }

    fn save_settings(&mut self, state: SettingsState) {
        let panel_ratio = match state.panel_ratio.trim().parse::<f64>() {
            Ok(v) if (0.05..=0.90).contains(&v) => v,
            _ => {
                let mut next = state;
                next.error = Some("侧边栏比例需在 0.05 - 0.90 之间".to_string());
                self.modal = Some(Modal::Settings(next));
                return;
            }
        };
        let overlay_ratio = match state.overlay_ratio.trim().parse::<f64>() {
            Ok(v) if (0.05..=0.90).contains(&v) => v,
            _ => {
                let mut next = state;
                next.error = Some("悬浮窗比例需在 0.05 - 0.90 之间".to_string());
                self.modal = Some(Modal::Settings(next));
                return;
            }
        };
        let eff = EffectiveSettings {
            panel_layout: state.panel_layout.clone(),
            panel_ratio,
            overlay_ratio,
            language: state.language.clone(),
            confirm_delete: state.confirm_delete,
            show_key_hints: state.show_key_hints,
        };
        let old = self.effective().clone();
        let layout_changed = old.panel_layout != eff.panel_layout
            || (eff.panel_layout == "sidecar"
                && (old.panel_ratio - eff.panel_ratio).abs() > f64::EPSILON)
            || (eff.panel_layout == "overlay"
                && (old.overlay_ratio - eff.overlay_ratio).abs() > f64::EPSILON);
        if state.reset_pending {
            let _ = std::fs::remove_file(&self.paths.settings_file);
        }
        match settings::save_effective(&self.paths, &eff) {
            Ok(()) => {
                self.settings.effective = eff.clone();
                self.lang = settings::resolved_language(&self.settings.effective.language);
                self.modal = None;
                if layout_changed {
                    let params = serde_json::json!({
                        "layout": eff.panel_layout,
                        "ratio": eff.panel_ratio,
                        "overlay_ratio": eff.overlay_ratio,
                    });
                    match self.bridge.call("switch_layout", params) {
                        Ok(_) => {
                            self.quit = true;
                        }
                        Err(e) => {
                            let _ = settings::save_effective(&self.paths, &old);
                            self.settings.effective = old;
                            self.toast(
                                ToastLevel::Error,
                                format!(
                                    "{}: {e}",
                                    tr(self, "重建面板失败", "Panel rebuild failed")
                                ),
                            );
                            return;
                        }
                    }
                }
                self.toast(ToastLevel::Ok, tr(self, "设置已保存", "Settings saved"));
            }
            Err(e) => {
                let mut next = state;
                next.error = Some(e);
                self.modal = Some(Modal::Settings(next));
            }
        }
    }
}

/* ------------------------------------------------------------------ */
/* Keys                                                                */
/* ------------------------------------------------------------------ */

fn is_plain_char(key: &KeyEvent) -> Option<char> {
    if let KeyCode::Char(c) = key.code {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if !ctrl && !alt && !c.is_control() {
            return Some(c);
        }
    }
    None
}

fn handle_main_key(app: &mut App, key: KeyEvent) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if app.search_mode {
        match key.code {
            KeyCode::Char('c') if ctrl => app.request_close(),
            KeyCode::Char('u') if ctrl => {
                app.search.clear();
                app.refresh_data(None);
            }
            KeyCode::Esc => {
                app.search_mode = false;
                app.search.clear();
                app.refresh_data(None);
            }
            KeyCode::Enter => app.search_mode = false,
            KeyCode::Backspace => {
                app.search.pop();
                app.refresh_data(None);
            }
            KeyCode::Up => app.move_selection(false),
            KeyCode::Down => app.move_selection(true),
            _ => {
                if let Some(c) = is_plain_char(&key) {
                    app.search.push(c);
                    app.refresh_data(None);
                }
            }
        }
        return;
    }
    match key.code {
        KeyCode::Char('c') if ctrl => app.request_close(),
        KeyCode::Char('r') if ctrl => app.run_selected(),
        KeyCode::Char('s') if ctrl => app.open_settings(),
        KeyCode::Char('s') => app.open_settings(),
        KeyCode::Char('l') => app.switch_layout_toggle(),
        KeyCode::Char('q') => app.request_close(),
        KeyCode::Esc => {
            if app.search.is_empty() {
                app.request_close();
            } else {
                app.search.clear();
                app.refresh_data(None);
            }
        }
        KeyCode::Char('?') => app.modal = Some(Modal::Help { scroll: 0 }),
        KeyCode::Up | KeyCode::Char('k') => app.move_selection(false),
        KeyCode::Down | KeyCode::Char('j') => app.move_selection(true),
        KeyCode::PageUp => app.move_selection_by(-10),
        KeyCode::PageDown => app.move_selection_by(10),
        KeyCode::Home | KeyCode::Char('g') => {
            if let Some(first) = app.visible_row_indexes().first() {
                app.selected = *first;
            }
        }
        KeyCode::End | KeyCode::Char('G') => {
            if let Some(last) = app.visible_row_indexes().last() {
                app.selected = *last;
            }
        }
        KeyCode::Char('/') => {
            app.search_mode = true;
            app.search_cursor_visible = true;
        }
        KeyCode::Char('n') => app.open_form_new(),
        KeyCode::Char('e') => app.open_form_edit(),
        KeyCode::Char('d') => app.open_delete_confirm(),
        KeyCode::Enter => app.insert_selected(),
        _ => {}
    }
}

fn settings_select_options(
    state: &SettingsState,
    field: usize,
    lang: &str,
) -> Option<(Vec<(String, String)>, usize)> {
    match field {
        S_LAYOUT => {
            let options = vec![
                (
                    "sidecar".to_string(),
                    crate::settings::t(lang, "侧边栏", "sidecar").to_string(),
                ),
                (
                    "overlay".to_string(),
                    crate::settings::t(lang, "浮层", "overlay").to_string(),
                ),
            ];
            let current = options
                .iter()
                .position(|(v, _)| v == &state.panel_layout)
                .unwrap_or(0);
            Some((options, current))
        }
        S_LANGUAGE => {
            let options = vec![
                (
                    "auto".to_string(),
                    crate::settings::t(lang, "自动", "Auto").to_string(),
                ),
                (
                    "zh-CN".to_string(),
                    crate::settings::t(lang, "简体中文", "Chinese (Simplified)").to_string(),
                ),
                (
                    "en-US".to_string(),
                    crate::settings::t(lang, "英文", "English").to_string(),
                ),
            ];
            let current = options
                .iter()
                .position(|(v, _)| v == &state.language)
                .unwrap_or(0);
            Some((options, current))
        }
        S_CONFIRM => {
            let options = vec![
                (
                    "off".to_string(),
                    crate::settings::t(lang, "关", "Off").to_string(),
                ),
                (
                    "on".to_string(),
                    crate::settings::t(lang, "开", "On").to_string(),
                ),
            ];
            let current = if state.confirm_delete { 1 } else { 0 };
            Some((options, current))
        }
        S_HINTS => {
            let options = vec![
                (
                    "off".to_string(),
                    crate::settings::t(lang, "关", "Off").to_string(),
                ),
                (
                    "on".to_string(),
                    crate::settings::t(lang, "开", "On").to_string(),
                ),
            ];
            let current = if state.show_key_hints { 1 } else { 0 };
            Some((options, current))
        }
        _ => None,
    }
}

fn settings_select_value_label(state: &SettingsState, field: usize, lang: &str) -> Option<String> {
    let (options, current) = settings_select_options(state, field, lang)?;
    options.get(current).map(|(_, label)| label.clone())
}

fn settings_apply_select(state: &mut SettingsState, field: usize, value: &str) {
    match field {
        S_LAYOUT => {
            state.panel_layout = value.to_string();
            settings_fix_focus(state);
        }
        S_LANGUAGE => state.language = value.to_string(),
        S_CONFIRM => state.confirm_delete = value == "on",
        S_HINTS => state.show_key_hints = value == "on",
        _ => {}
    }
}

fn open_select_field(app: &mut App, modal: Modal, field: usize) -> Option<Modal> {
    match modal {
        Modal::Settings(state) => {
            let (options, current) = match settings_select_options(&state, field, app.lang) {
                Some(v) => v,
                None => return Some(Modal::Settings(state)),
            };
            app.select = Some(SelectState {
                field,
                settings: true,
                options,
                current,
                cursor: current,
            });
            Some(Modal::Settings(state))
        }
        other => Some(other),
    }
}

fn apply_select_choice(app: &mut App, modal: Modal, option_idx: usize) -> Option<Modal> {
    let Some(sel) = app.select.take() else {
        return Some(modal);
    };
    let Some((value, _)) = sel.options.get(option_idx).cloned() else {
        return Some(modal);
    };
    if sel.settings {
        if let Modal::Settings(mut state) = modal {
            settings_apply_select(&mut state, sel.field, &value);
            return Some(Modal::Settings(state));
        }
        Some(modal)
    } else {
        Some(modal)
    }
}

fn handle_form_key(app: &mut App, mut form: FormState, key: KeyEvent) -> Option<Modal> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Char('s') if ctrl => {
            app.save_form(form);
            return app.modal.clone();
        }
        KeyCode::Char('c') if ctrl => {
            app.request_close();
            return Some(Modal::Form(form));
        }
        KeyCode::Esc => return None,
        KeyCode::Tab | KeyCode::Down => form.focus = (form.focus + 1) % FORM_FIELDS,
        KeyCode::BackTab | KeyCode::Up => {
            form.focus = (form.focus + FORM_FIELDS - 1) % FORM_FIELDS;
        }
        KeyCode::Enter => {
            if form.focus == F_COMMAND {
                form.field_mut().push('\n');
            } else if form.focus + 1 == FORM_FIELDS {
                app.save_form(form);
                return app.modal.clone();
            } else {
                form.focus += 1;
            }
        }
        KeyCode::Backspace => {
            form.field_mut().pop();
            form.error = None;
        }
        _ => {
            if let Some(c) = is_plain_char(&key) {
                form.field_mut().push(c);
                form.error = None;
            }
        }
    }
    Some(Modal::Form(form))
}

fn handle_settings_key(app: &mut App, mut state: SettingsState, key: KeyEvent) -> Option<Modal> {
    if app.select.is_some() {
        match key.code {
            KeyCode::Esc => app.select = None,
            KeyCode::Up | KeyCode::Char('k') => {
                if let Some(sel) = app.select.as_mut() {
                    sel.cursor = sel.cursor.saturating_sub(1);
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if let Some(sel) = app.select.as_mut() {
                    sel.cursor = (sel.cursor + 1).min(sel.options.len().saturating_sub(1));
                }
            }
            KeyCode::Enter => {
                if let Some(sel) = app.select.take() {
                    if let Some((value, _)) = sel.options.get(sel.cursor) {
                        settings_apply_select(&mut state, sel.field, value);
                        state.focus = sel.field;
                    }
                }
            }
            _ => {}
        }
        return Some(Modal::Settings(state));
    }
    match key.code {
        KeyCode::Char('s') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.save_settings(state);
            return app.modal.clone();
        }
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.request_close();
            return Some(Modal::Settings(state));
        }
        KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            let next = app.reset_settings_state(state.focus);
            return Some(Modal::Settings(next));
        }
        KeyCode::Esc => return None,
        KeyCode::Tab | KeyCode::Down => {
            settings_move_focus(&mut state, 1);
            return Some(Modal::Settings(state));
        }
        KeyCode::BackTab | KeyCode::Up => {
            settings_move_focus(&mut state, -1);
            return Some(Modal::Settings(state));
        }
        KeyCode::Left | KeyCode::Right => {
            settings_toggle_focus(&mut state);
            return Some(Modal::Settings(state));
        }
        KeyCode::Char(' ') => {
            if state.focus != S_RATIO && state.focus != S_OVERLAY_RATIO {
                app.select = open_settings_select(&state, state.focus, app.lang);
            }
            return Some(Modal::Settings(state));
        }
        KeyCode::Enter => {
            return match state.focus {
                S_BTN_SAVE => {
                    app.save_settings(state);
                    app.modal.clone()
                }
                S_BTN_RESET => {
                    let next = app.reset_settings_state(state.focus);
                    Some(Modal::Settings(next))
                }
                S_BTN_CANCEL => None,
                S_LAYOUT | S_LANGUAGE | S_CONFIRM | S_HINTS => {
                    app.select = open_settings_select(&state, state.focus, app.lang);
                    Some(Modal::Settings(state))
                }
                _ => {
                    settings_move_focus(&mut state, 1);
                    Some(Modal::Settings(state))
                }
            };
        }
        KeyCode::Char(c) if state.focus == S_RATIO || state.focus == S_OVERLAY_RATIO => {
            if c.is_ascii_digit() || c == '.' {
                if let Some(t) = settings_text_mut(&mut state) {
                    t.push(c);
                }
            }
            return Some(Modal::Settings(state));
        }
        KeyCode::Backspace => {
            if let Some(t) = settings_text_mut(&mut state) {
                t.pop();
            }
            return Some(Modal::Settings(state));
        }
        _ => {}
    }
    Some(Modal::Settings(state))
}

fn settings_text_mut(state: &mut SettingsState) -> Option<&mut String> {
    match state.focus {
        S_RATIO => Some(&mut state.panel_ratio),
        S_OVERLAY_RATIO => Some(&mut state.overlay_ratio),
        _ => None,
    }
}

fn open_settings_select(state: &SettingsState, field: usize, lang: &str) -> Option<SelectState> {
    let (options, current) = settings_select_options(state, field, lang)?;
    Some(SelectState {
        field,
        settings: true,
        options,
        current,
        cursor: current,
    })
}

fn handle_modal_key(app: &mut App, modal: Modal, key: KeyEvent) -> Option<Modal> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match modal {
        Modal::Help { scroll } => match key.code {
            KeyCode::Char('c') if ctrl => {
                app.request_close();
                Some(Modal::Help { scroll })
            }
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') => None,
            KeyCode::Down | KeyCode::Char('j') => Some(Modal::Help {
                scroll: scroll.saturating_add(1),
            }),
            KeyCode::Up | KeyCode::Char('k') => Some(Modal::Help {
                scroll: scroll.saturating_sub(1),
            }),
            KeyCode::PageDown => Some(Modal::Help {
                scroll: scroll.saturating_add(HELP_WHEEL_STEP),
            }),
            KeyCode::PageUp => Some(Modal::Help {
                scroll: scroll.saturating_sub(HELP_WHEEL_STEP),
            }),
            _ => Some(Modal::Help { scroll }),
        },
        Modal::DeleteConfirm { focus } => match key.code {
            KeyCode::Char('c') if ctrl => {
                app.request_close();
                Some(Modal::DeleteConfirm { focus })
            }
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => None,
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                app.delete_selected();
                app.modal.clone()
            }
            KeyCode::Tab
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Char('h')
            | KeyCode::Char('l') => Some(Modal::DeleteConfirm { focus: 1 - focus }),
            KeyCode::Enter | KeyCode::Char(' ') => {
                if focus == 1 {
                    app.delete_selected();
                    app.modal.clone()
                } else {
                    None
                }
            }
            _ => Some(Modal::DeleteConfirm { focus }),
        },
        Modal::Form(form) => handle_form_key(app, form, key),
        Modal::Settings(state) => handle_settings_key(app, state, key),
    }
}

/* ------------------------------------------------------------------ */
/* Mouse                                                               */
/* ------------------------------------------------------------------ */

fn hit_at(app: &App, col: u16, row: u16) -> Option<HitAction> {
    for (rect, action) in &app.hits {
        if col >= rect.x
            && col < rect.x.saturating_add(rect.width)
            && row >= rect.y
            && row < rect.y.saturating_add(rect.height)
        {
            return Some(action.clone());
        }
    }
    None
}

fn handle_row_action(app: &mut App, idx: usize, action: RowAction) {
    app.selected = idx;
    app.search_mode = false;
    app.last_click = None;
    match action {
        RowAction::Edit => app.open_form_edit(),
        RowAction::Delete => app.open_delete_confirm(),
        RowAction::Run => app.run_selected(),
        RowAction::Insert => app.insert_selected(),
    }
}

fn handle_modal_button(app: &mut App, modal: Modal, btn: Btn) -> Option<Modal> {
    match (modal, btn) {
        (Modal::DeleteConfirm { .. }, Btn::DeleteCancel) => None,
        (Modal::DeleteConfirm { .. }, Btn::DeleteConfirm) => {
            app.delete_selected();
            app.modal.clone()
        }
        (Modal::Help { .. }, Btn::HelpClose) => None,
        (Modal::Form(form), Btn::FormSave) => {
            app.save_form(form);
            app.modal.clone()
        }
        (Modal::Form(_), Btn::FormCancel) => None,
        (Modal::Settings(state), Btn::SettingsSave) => {
            app.save_settings(state);
            app.modal.clone()
        }
        (Modal::Settings(_), Btn::SettingsCancel) => None,
        (Modal::Settings(state), Btn::SettingsReset) => {
            let next = app.reset_settings_state(state.focus);
            Some(Modal::Settings(next))
        }
        (modal, _) => Some(modal),
    }
}

fn handle_mouse(app: &mut App, kind: MouseEventKind, col: u16, row: u16) {
    app.mouse_pos = Some((col, row));
    match kind {
        MouseEventKind::Moved => {}
        MouseEventKind::ScrollDown => match app.modal.as_ref() {
            None => app.move_selection(true),
            Some(Modal::Help { scroll }) => {
                app.modal = Some(Modal::Help {
                    scroll: scroll.saturating_add(HELP_WHEEL_STEP),
                });
            }
            Some(_) => {}
        },
        MouseEventKind::ScrollUp => match app.modal.as_ref() {
            None => app.move_selection(false),
            Some(Modal::Help { scroll }) => {
                app.modal = Some(Modal::Help {
                    scroll: scroll.saturating_sub(HELP_WHEEL_STEP),
                });
            }
            Some(_) => {}
        },
        MouseEventKind::Down(MouseButton::Left) => {
            let hit = hit_at(app, col, row);
            if app.modal.is_none() && app.search_mode {
                let inside_search = matches!(hit, Some(HitAction::Button(Btn::Search)));
                if !inside_search {
                    app.search_mode = false;
                }
            }
            let Some(hit) = hit else {
                if app.select.is_some() {
                    app.select = None;
                }
                return;
            };
            if let Some(modal) = app.modal.clone() {
                if app.select.is_some() {
                    app.modal = match hit {
                        HitAction::SelectOption(i) => apply_select_choice(app, modal, i),
                        HitAction::SelectField(field) => open_select_field(app, modal, field),
                        _ => {
                            app.select = None;
                            Some(modal)
                        }
                    };
                    return;
                }
                app.modal = match hit {
                    HitAction::SelectField(field) => open_select_field(app, modal, field),
                    HitAction::SelectOption(_) => Some(modal),
                    HitAction::Button(btn) => handle_modal_button(app, modal, btn),
                    HitAction::OpenRepo => {
                        open_repo_url();
                        None
                    }
                    HitAction::Field(encoded) => {
                        let idx = usize::MAX - encoded;
                        match modal {
                            Modal::Form(mut form) => {
                                if idx < FORM_FIELDS {
                                    form.focus = idx;
                                }
                                Some(Modal::Form(form))
                            }
                            Modal::Settings(mut state) => {
                                if idx < S_FIELDS {
                                    state.focus = idx;
                                    app.select = open_settings_select(&state, idx, app.lang);
                                }
                                Some(Modal::Settings(state))
                            }
                            other => Some(other),
                        }
                    }
                    HitAction::ClearField(idx) => match modal {
                        Modal::Form(mut form) => {
                            if idx < FORM_FIELDS {
                                form.focus = idx;
                                if let Some(field) = form.field_at_mut(idx) {
                                    field.clear();
                                }
                                form.error = None;
                            }
                            Some(Modal::Form(form))
                        }
                        Modal::Settings(mut state) => {
                            state.focus = idx;
                            if let Some(field) = settings_text_mut(&mut state) {
                                field.clear();
                            }
                            state.error = None;
                            Some(Modal::Settings(state))
                        }
                        other => Some(other),
                    },
                    _ => Some(modal),
                };
                return;
            }
            match hit {
                HitAction::Row(idx) => {
                    let double = matches!(
                        app.last_click,
                        Some((t, s)) if s == idx && t.elapsed() < Duration::from_millis(400)
                    );
                    app.selected = idx;
                    app.last_click = Some((Instant::now(), idx));
                    if double {
                        app.last_click = None;
                        app.insert_selected();
                    }
                }
                HitAction::RowAction(idx, action) => handle_row_action(app, idx, action),
                HitAction::SelectField(_)
                | HitAction::SelectOption(_)
                | HitAction::Field(_)
                | HitAction::ClearField(_)
                | HitAction::OpenRepo => {}
                HitAction::Button(btn) => match btn {
                    Btn::New => app.open_form_new(),
                    Btn::Layout => app.switch_layout_toggle(),
                    Btn::Settings => app.open_settings(),
                    Btn::Help => app.modal = Some(Modal::Help { scroll: 0 }),
                    Btn::Search => {
                        app.search_mode = true;
                        app.search_cursor_visible = true;
                    }
                    Btn::SearchClear => {
                        app.search.clear();
                        app.refresh_data(None);
                    }
                    _ => {}
                },
            }
        }
        _ => {}
    }
}

/* ------------------------------------------------------------------ */
/* Text helpers                                                        */
/* ------------------------------------------------------------------ */

fn truncate_width(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut width = 0usize;
    let target = max.saturating_sub(1);
    for ch in s.chars() {
        let w = UnicodeWidthStr::width(ch.to_string().as_str());
        if width + w > target {
            break;
        }
        out.push(ch);
        width += w;
    }
    out.push('…');
    out
}

/// Keep the tail of `s` visible within `max` columns, prefixing `…` when cut.
fn tail_truncate(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(s) <= max {
        return s.to_string();
    }
    let target = max.saturating_sub(1);
    let mut tail: Vec<char> = Vec::new();
    let mut width = 0usize;
    for ch in s.chars().rev() {
        let w = UnicodeWidthStr::width(ch.to_string().as_str());
        if width + w > target {
            break;
        }
        tail.push(ch);
        width += w;
    }
    tail.reverse();
    let mut out = String::from("…");
    out.extend(tail);
    out
}

fn pad_display(s: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let mut out = truncate_width(s, width);
    let used = UnicodeWidthStr::width(out.as_str());
    out.push_str(&" ".repeat(width.saturating_sub(used)));
    out
}

fn wrap_width(text: &str, width: usize) -> Vec<String> {
    if width == 0 {
        return vec![String::new()];
    }
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut cur_w = 0usize;
    let mut last_space: Option<usize> = None;
    for ch in text.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if cur_w + cw > width && !current.is_empty() {
            if let Some(pos) = last_space {
                let rest = current[pos..].trim_start().to_string();
                current.truncate(pos);
                lines.push(current.trim_end().to_string());
                current = rest;
                cur_w = UnicodeWidthStr::width(current.as_str());
                last_space = None;
            } else {
                lines.push(std::mem::take(&mut current));
                cur_w = 0;
                last_space = None;
            }
        }
        current.push(ch);
        cur_w += cw;
        if ch == ' ' {
            last_space = Some(current.len());
        }
    }
    if !current.trim_end().is_empty() || lines.is_empty() {
        lines.push(current.trim_end().to_string());
    }
    lines
}

/// Wrap a multi-line text: each source line is wrapped independently so
/// embedded newlines (e.g. multi-line commands) are preserved.
fn wrap_command(text: &str, width: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.split('\n') {
        out.extend(wrap_width(line, width));
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn wrapped_text(message: &str, width: usize) -> Text<'static> {
    let lines: Vec<Line<'static>> = message
        .lines()
        .flat_map(|line| {
            wrap_width(line, width)
                .into_iter()
                .map(|part| Line::from(Span::styled(part, theme::text())))
                .collect::<Vec<_>>()
        })
        .collect();
    Text::from(lines)
}

/// Wrap help text to `width` while keeping each line's leading indentation on
/// continuation lines so key/description columns stay aligned.
fn wrap_help_lines(raw: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out: Vec<String> = Vec::new();
    for line in raw.lines() {
        let indent_len = line.chars().take_while(|c| *c == ' ').count();
        let body = line.trim_start_matches(' ');
        if body.is_empty() {
            out.push(String::new());
            continue;
        }
        let indent = " ".repeat(indent_len.min(width.saturating_sub(1)));
        let avail = width
            .saturating_sub(UnicodeWidthStr::width(indent.as_str()))
            .max(1);
        for part in wrap_width(body, avail) {
            out.push(format!("{indent}{part}"));
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn wrapped_line_count(text: &str, width: usize) -> u16 {
    text.lines()
        .map(|line| wrap_width(line, width).len() as u16)
        .sum::<u16>()
        .max(1)
}

fn spans_width(spans: &[Span]) -> usize {
    spans
        .iter()
        .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
        .sum()
}

fn rect_hovered(app: &App, rect: Rect) -> bool {
    app.mouse_pos.is_some_and(|(c, r)| {
        c >= rect.x
            && c < rect.x.saturating_add(rect.width)
            && r >= rect.y
            && r < rect.y.saturating_add(rect.height)
    })
}

fn centered_rect_rows(percent_x: u16, rows: u16, r: Rect) -> Rect {
    let width = ((r.width as u32 * percent_x as u32) / 100)
        .max(20)
        .min(r.width as u32) as u16;
    let height = rows.max(3).min(r.height);
    Rect::new(
        r.x + r.width.saturating_sub(width) / 2,
        r.y + r.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

fn modal_block(title: &str, area: Rect) -> (Block<'static>, Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme::border())
        .title(Span::styled(format!(" {title} "), theme::title()))
        .title_alignment(Alignment::Center);
    let inner = block.inner(area);
    let pad_x: u16 = if inner.width > 2 { 1 } else { 0 };
    let inner = Rect::new(
        inner.x + pad_x,
        inner.y,
        inner.width.saturating_sub(pad_x * 2),
        inner.height,
    );
    (block, inner)
}

fn section_line(title: &str, _width: usize) -> Line<'static> {
    Line::from(Span::styled(title.to_string(), theme::muted()))
}

fn semantic_button_style(focused: bool, disabled: bool) -> Style {
    if disabled {
        return theme::muted().add_modifier(Modifier::UNDERLINED);
    }
    let base = theme::accent().add_modifier(Modifier::UNDERLINED);
    if focused {
        base.add_modifier(Modifier::BOLD)
    } else {
        base
    }
}

fn draw_button(
    f: &mut Frame,
    app: &mut App,
    x: u16,
    y: u16,
    max_x: u16,
    label: &str,
    btn: Btn,
    focused: bool,
    disabled: bool,
) -> u16 {
    if x >= max_x {
        return x;
    }
    let label_w = UnicodeWidthStr::width(label) as u16;
    let max_w = max_x.saturating_sub(x);
    let w = label_w.min(max_w);
    if w == 0 {
        return x;
    }
    let rect = Rect::new(x, y, w, 1);
    let shown = if w >= label_w {
        label.to_string()
    } else {
        truncate_width(label, w as usize)
    };
    let hovered = rect_hovered(app, rect);
    let style = if hovered && !disabled {
        semantic_button_style(focused, disabled).add_modifier(Modifier::BOLD)
    } else {
        semantic_button_style(focused, disabled)
    };
    f.render_widget(Paragraph::new(Line::from(Span::styled(shown, style))), rect);
    if !disabled {
        app.hits.push((rect, HitAction::Button(btn)));
    }
    x + w + 1
}

fn buttons_row_width(buttons: &[(Btn, String, bool, bool)]) -> u16 {
    let mut total: u16 = 0;
    for (i, (_, label, _, _)) in buttons.iter().enumerate() {
        if i > 0 {
            total = total.saturating_add(1);
        }
        total = total.saturating_add(UnicodeWidthStr::width(label.as_str()) as u16);
    }
    total
}

fn button_rows_needed(width: u16, buttons: &[(Btn, String, bool, bool)]) -> u16 {
    let mut rows: u16 = 1;
    let mut x: u16 = 0;
    for (_, label, _, _) in buttons {
        let need_w = UnicodeWidthStr::width(label.as_str()) as u16;
        if x > 0 && x + need_w > width {
            rows += 1;
            x = 0;
        }
        x = x.saturating_add(need_w + 1);
    }
    rows
}

fn button_row_groups(width: u16, buttons: &[(Btn, String, bool, bool)]) -> Vec<(usize, usize)> {
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut start = 0usize;
    let mut x: u16 = 0;
    for (i, (_, label, _, _)) in buttons.iter().enumerate() {
        let need_w = UnicodeWidthStr::width(label.as_str()) as u16;
        if i > start && x + need_w > width {
            groups.push((start, i));
            start = i;
            x = 0;
        }
        x = x.saturating_add(need_w + 1);
    }
    if start < buttons.len() {
        groups.push((start, buttons.len()));
    }
    groups
}

fn last_button_row_width(width: u16, buttons: &[(Btn, String, bool, bool)]) -> u16 {
    let groups = button_row_groups(width, buttons);
    match groups.last() {
        Some((a, b)) => buttons_row_width(&buttons[*a..*b]),
        None => 0,
    }
}

/// Key-hint line in the bottom-left of a modal. Buttons are always
/// right-aligned (every wrapped row too), so the left of the button row is
/// free; draw the muted hint there when at least 12 columns remain.
fn draw_modal_key_hint(f: &mut Frame, app: &App, inner: Rect, y: u16, row_w: u16, text: &str) {
    if !app.effective().show_key_hints {
        return;
    }
    let free = inner.width.saturating_sub(row_w).saturating_sub(1);
    if free < 12 {
        return;
    }
    let shown = truncate_width(text, free as usize);
    f.render_widget(
        Paragraph::new(shown).style(theme::muted()),
        Rect::new(inner.x, y, free, 1),
    );
}

fn draw_button_flow(
    f: &mut Frame,
    app: &mut App,
    inner: Rect,
    y_start: u16,
    y_limit: u16,
    buttons: &[(Btn, String, bool, bool)],
) {
    let groups = button_row_groups(inner.width, buttons);
    for (row_idx, (a, b)) in groups.iter().enumerate() {
        let y = y_start + row_idx as u16;
        if y >= y_limit {
            break;
        }
        let row = &buttons[*a..*b];
        let row_w = buttons_row_width(row);
        let mut x = inner.x + inner.width.saturating_sub(row_w);
        for (btn, label, focused, disabled) in row {
            let next_x = draw_button(
                f,
                app,
                x,
                y,
                inner.x + inner.width,
                label,
                *btn,
                *focused,
                *disabled,
            );
            x = next_x;
        }
    }
}

/* ------------------------------------------------------------------ */
/* Drawing: main screen                                                */
/* ------------------------------------------------------------------ */

const MODAL_WIDTH_PERCENT: u16 = 66;
const HEADER_LABEL_MIN_WIDTH: u16 = 72;
const HEADER_CONTROL_MIN_WIDTH: u16 = 18;
const HELP_WHEEL_STEP: u16 = 3;
const ROW_TAG_MAX_WIDTH: usize = 14;
const ROW_NAME_MIN_WIDTH: usize = 12;

fn draw_search_control(
    f: &mut Frame,
    app: &mut App,
    x: u16,
    y: u16,
    max_x: u16,
    show_label: bool,
) -> u16 {
    if x >= max_x {
        return x;
    }
    let width = max_x - x;
    let icon = icons().get(Icon::Search);
    if app.search_mode {
        if width < 8 {
            let text = format!(" {icon} ");
            let w = (UnicodeWidthStr::width(text.as_str()) as u16).min(width);
            let rect = Rect::new(x, y, w, 1);
            f.render_widget(Paragraph::new(text).style(theme::accent()), rect);
            app.hits.push((rect, HitAction::Button(Btn::Search)));
            return x + w;
        }
        let right_border_x = x + width - 1;
        let inner_x = x + 1;
        let inner_right = right_border_x;
        let clear_w = if inner_right.saturating_sub(inner_x) >= 9 {
            3
        } else {
            0
        };
        let clear_x = inner_right.saturating_sub(clear_w);
        f.render_widget(
            Paragraph::new("[").style(theme::border()),
            Rect::new(x, y, 1, 1),
        );
        f.render_widget(
            Paragraph::new("]").style(theme::border()),
            Rect::new(right_border_x, y, 1, 1),
        );
        let prefix = format!(" {icon} ");
        let prefix_w = (UnicodeWidthStr::width(prefix.as_str()) as u16)
            .min(inner_right.saturating_sub(inner_x));
        f.render_widget(
            Paragraph::new(prefix).style(theme::accent()),
            Rect::new(inner_x, y, prefix_w, 1),
        );
        app.hits.push((
            Rect::new(x, y, clear_x.saturating_sub(x), 1),
            HitAction::Button(Btn::Search),
        ));
        if clear_w > 0 {
            let clear_rect = Rect::new(clear_x, y, clear_w, 1);
            f.render_widget(
                Paragraph::new(format!(" {} ", icons().get(Icon::Close))).style(theme::secondary()),
                clear_rect,
            );
            app.hits
                .push((clear_rect, HitAction::Button(Btn::SearchClear)));
        }
        let text_x = inner_x + prefix_w;
        let text_max = clear_x.saturating_sub(text_x) as usize;
        if text_max > 0 {
            let cursor = if app.search_cursor_visible {
                icons().get(Icon::Cursor)
            } else {
                " "
            };
            if app.search.is_empty() {
                let placeholder = tr(app, "搜索名称、命令、标签…", "Search name, command, tags…");
                let shown = truncate_width(placeholder, text_max.saturating_sub(1));
                let mut spans = vec![Span::styled(cursor, theme::accent())];
                if !shown.is_empty() {
                    spans.push(Span::styled(shown, theme::muted()));
                }
                f.render_widget(
                    Paragraph::new(Line::from(spans)),
                    Rect::new(text_x, y, text_max as u16, 1),
                );
            } else {
                let query_max = text_max.saturating_sub(1);
                let query = truncate_width(&app.search, query_max);
                let query_w = (UnicodeWidthStr::width(query.as_str()) as u16).min(query_max as u16);
                let mut spans = vec![Span::styled(query, theme::text())];
                if query_w < text_max as u16 {
                    let style = if app.search_cursor_visible {
                        theme::accent()
                    } else {
                        theme::text()
                    };
                    spans.push(Span::styled(cursor, style));
                }
                f.render_widget(
                    Paragraph::new(Line::from(spans)),
                    Rect::new(text_x, y, text_max as u16, 1),
                );
            }
        }
        return max_x;
    }
    if app.search.is_empty() {
        let text = if show_label {
            format!("{icon} {}  ", tr(app, "搜索", "Search"))
        } else {
            format!("{icon}  ")
        };
        let w = (UnicodeWidthStr::width(text.as_str()) as u16).min(max_x.saturating_sub(x));
        let rect = Rect::new(x, y, w, 1);
        let hovered = rect_hovered(app, rect);
        f.render_widget(
            Paragraph::new(truncate_width(&text, w as usize)).style(if hovered {
                theme::accent()
            } else {
                theme::secondary()
            }),
            rect,
        );
        app.hits.push((rect, HitAction::Button(Btn::Search)));
        return x + w;
    }
    let clear_w = 3u16.min(max_x - x);
    let text_max = max_x.saturating_sub(x + clear_w);
    let chip = format!("{icon} {} ", app.search);
    let shown = truncate_width(&chip, text_max as usize);
    let w = (UnicodeWidthStr::width(shown.as_str()) as u16).min(text_max);
    if w > 0 {
        let rect = Rect::new(x, y, w, 1);
        f.render_widget(Paragraph::new(shown).style(theme::active_filter()), rect);
        app.hits.push((rect, HitAction::Button(Btn::Search)));
    }
    let cx = x + w;
    if clear_w > 0 {
        let rect = Rect::new(cx, y, clear_w, 1);
        f.render_widget(
            Paragraph::new(format!(" {} ", icons().get(Icon::Close))).style(theme::secondary()),
            rect,
        );
        app.hits.push((rect, HitAction::Button(Btn::SearchClear)));
    }
    cx + clear_w
}

fn draw_main(f: &mut Frame, app: &mut App, area: Rect) {
    app.hits.clear();
    if area.width == 0 || area.height == 0 {
        return;
    }
    let inner = area;
    let top_h: u16 = 1;
    let toast_active = app
        .toast
        .as_ref()
        .is_some_and(|toast| Instant::now() < toast.expires);
    let bottom_h = (2 + u16::from(toast_active)).min(inner.height.saturating_sub(top_h));

    let layout = app.settings.effective.panel_layout.clone();
    let is_sidecar = layout == "sidecar";
    let layout_icon = if is_sidecar {
        Icon::Layout
    } else {
        Icon::LayoutOverlay
    };
    // ---- Header row ----
    if top_h > 0 {
        let y = inner.y;
        let show_labels = !app.search_mode && inner.width >= HEADER_LABEL_MIN_WIDTH;
        let right = inner.x + inner.width;
        let mut x = inner.x.saturating_add(1);

        if app.search_mode {
            if inner.width >= HEADER_CONTROL_MIN_WIDTH {
                draw_search_control(f, app, x, y, right, show_labels);
            }
        } else {
            // New
            if inner.width >= HEADER_CONTROL_MIN_WIDTH {
                let text = if show_labels {
                    format!("{} {}  ", icons().get(Icon::New), tr(app, "新建", "New"))
                } else {
                    format!("{}  ", icons().get(Icon::New))
                };
                let w = (UnicodeWidthStr::width(text.as_str()) as u16).min(right - x);
                let rect = Rect::new(x, y, w, 1);
                let hovered = rect_hovered(app, rect);
                f.render_widget(
                    Paragraph::new(truncate_width(&text, w as usize)).style(if hovered {
                        theme::accent()
                    } else {
                        theme::text()
                    }),
                    rect,
                );
                app.hits.push((rect, HitAction::Button(Btn::New)));
                x += w;
            }
            // Layout (sidecar / overlay), like rex-ssh.
            let layout_text = if show_labels {
                format!(
                    "{} {}  ",
                    icons().get(layout_icon),
                    tr(app, "布局", "Layout")
                )
            } else {
                format!("{}  ", icons().get(layout_icon))
            };
            let layout_w = (UnicodeWidthStr::width(layout_text.as_str()) as u16).min(right - x);
            if inner.width >= HEADER_CONTROL_MIN_WIDTH && layout_w > 0 {
                let rect = Rect::new(x, y, layout_w, 1);
                let hovered = rect_hovered(app, rect);
                f.render_widget(
                    Paragraph::new(truncate_width(&layout_text, layout_w as usize)).style(
                        if hovered {
                            theme::accent()
                        } else {
                            theme::secondary()
                        },
                    ),
                    rect,
                );
                app.hits.push((rect, HitAction::Button(Btn::Layout)));
                x += layout_w;
            }
            // Settings
            let settings_text = if show_labels {
                format!(
                    "{} {}  ",
                    icons().get(Icon::Settings),
                    tr(app, "设置", "Settings")
                )
            } else {
                format!("{}  ", icons().get(Icon::Settings))
            };
            let settings_w = (UnicodeWidthStr::width(settings_text.as_str()) as u16).min(right - x);
            if inner.width >= HEADER_CONTROL_MIN_WIDTH && settings_w > 0 {
                let rect = Rect::new(x, y, settings_w, 1);
                let hovered = rect_hovered(app, rect);
                f.render_widget(
                    Paragraph::new(truncate_width(&settings_text, settings_w as usize)).style(
                        if hovered {
                            theme::accent()
                        } else {
                            theme::secondary()
                        },
                    ),
                    rect,
                );
                app.hits.push((rect, HitAction::Button(Btn::Settings)));
                x += settings_w;
            }
            // Search control fills the remaining middle, like rex-ssh.
            let cx = draw_search_control(f, app, x, y, right, show_labels);
            // Title on the far right of the search area when there is room.
            let used_right = cx;
            let title = format!("Snippets · {}", app.rows.len());
            let title_w = UnicodeWidthStr::width(title.as_str()) as u16;
            if used_right + 2 + title_w <= right {
                f.render_widget(
                    Paragraph::new(title).style(theme::muted()),
                    Rect::new(right.saturating_sub(title_w), y, title_w, 1),
                );
            }
        }
    }

    // ---- Content ----
    let content_top = inner.y + top_h;
    let bottom_y = inner.y + inner.height - bottom_h;
    if bottom_y > content_top {
        let raw = Rect::new(inner.x, content_top, inner.width, bottom_y - content_top);
        let pad_x: u16 = 2;
        let pad_top: u16 = 1;
        let content = if raw.width > pad_x * 2 && raw.height > pad_top + 1 {
            Rect::new(
                raw.x + pad_x,
                raw.y + pad_top,
                raw.width - pad_x * 2,
                raw.height - pad_top,
            )
        } else {
            raw
        };
        if is_sidecar || inner.width < 64 {
            let scrollbar_x = inner.x + inner.width.saturating_sub(1);
            draw_list(f, app, content, inner.width, Some(scrollbar_x));
        } else {
            let detail_w = ((content.width as u32 * 40 / 100) as u16)
                .clamp(30, 38)
                .min(content.width.saturating_sub(24));
            let list_w = content.width.saturating_sub(detail_w + 1);
            let chunks = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Length(list_w),
                    Constraint::Length(1),
                    Constraint::Length(detail_w),
                ])
                .split(content);
            let list_rect = Rect::new(
                chunks[0].x,
                chunks[0].y,
                chunks[0].width.saturating_sub(2),
                chunks[0].height,
            );
            let scrollbar_x = chunks[0].x + chunks[0].width.saturating_sub(1);
            draw_list(f, app, list_rect, inner.width, Some(scrollbar_x));
            let sep = Block::default()
                .borders(Borders::LEFT)
                .border_style(theme::border());
            f.render_widget(sep, chunks[1]);
            draw_detail(f, app, chunks[2]);
        }
    }

    // ---- Toast + bottom bar ----
    let bottom_bar_y = inner.y + inner.height - 1;
    let mut extra_y = bottom_y;
    if toast_active && extra_y < bottom_bar_y {
        draw_toast(f, app, Rect::new(inner.x, extra_y, inner.width, 1));
        extra_y = extra_y.saturating_add(1);
    }
    let _ = extra_y;
    draw_bottom_bar(f, app, Rect::new(inner.x, bottom_bar_y, inner.width, 1));
}

fn draw_toast(f: &mut Frame, app: &App, inner: Rect) {
    let Some(toast) = &app.toast else { return };
    if Instant::now() >= toast.expires || inner.height == 0 {
        return;
    }
    let msg = truncate_width(&format!(" {} ", toast.message), inner.width as usize);
    f.render_widget(
        Paragraph::new(msg).style(theme::toast(toast.level)),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
}

fn hovered_header_hint(app: &App) -> Option<&'static str> {
    let (col, row) = app.mouse_pos?;
    match hit_at(app, col, row)? {
        HitAction::Button(btn) => Some(match btn {
            Btn::New => tr(app, "新建 Snippet", "New snippet"),
            Btn::Layout => tr(app, "切换布局 (l)", "Switch layout (l)"),
            Btn::Settings => tr(app, "设置", "Settings"),
            Btn::Search => tr(app, "搜索", "Search"),
            Btn::SearchClear => tr(app, "清除搜索", "Clear search"),
            Btn::Help => tr(app, "关于", "About"),
            _ => return None,
        }),
        _ => None,
    }
}

fn draw_bottom_bar(f: &mut Frame, app: &mut App, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let help_text = format!(" {} ", icons().get(Icon::Help));
    let help_w = (UnicodeWidthStr::width(help_text.as_str()) as u16).min(area.width);
    let mut hint_w = area.width;
    if help_w > 0 {
        let help_x = area.x + area.width - help_w;
        let rect = Rect::new(help_x, area.y, help_w, 1);
        f.render_widget(Paragraph::new(help_text).style(theme::accent()), rect);
        app.hits.push((rect, HitAction::Button(Btn::Help)));
        hint_w = hint_w.saturating_sub(help_w + 1);
    }
    if hint_w == 0 || !app.effective().show_key_hints {
        return;
    }
    let base = tr(
        app,
        "↑↓ 选择 · Enter 插入 · Ctrl+R 运行 · / 搜索 · n 新建 · d 删除 · s 设置 · l 布局",
        "↑↓ select · Enter insert · Ctrl+R run · / search · n new · d delete · s settings · l layout",
    );
    let hint = hovered_header_hint(app).unwrap_or(base);
    f.render_widget(
        Paragraph::new(truncate_width(hint, hint_w as usize)).style(theme::muted()),
        Rect::new(area.x, area.y, hint_w, 1),
    );
}

/* ------------------------------------------------------------------ */
/* Drawing: list and detail                                            */
/* ------------------------------------------------------------------ */

fn row_line(
    app: &App,
    row: &RowItem,
    selected: bool,
    hovered: bool,
    width: usize,
    panel_width: u16,
) -> (Line<'static>, Vec<(usize, usize, RowAction)>) {
    let icons = app.icons();
    let order = [
        RowAction::Insert,
        RowAction::Run,
        RowAction::Edit,
        RowAction::Delete,
    ];
    let full = |a: RowAction| -> String {
        match a {
            RowAction::Insert => {
                format!("{} {}", icons.get(Icon::Insert), tr(app, "插入", "Insert"))
            }
            RowAction::Run => format!("{} {}", icons.get(Icon::Run), tr(app, "运行", "Run")),
            RowAction::Edit => format!("{} {}", icons.get(Icon::Edit), tr(app, "编辑", "Edit")),
            RowAction::Delete => {
                format!("{} {}", icons.get(Icon::Delete), tr(app, "删除", "Delete"))
            }
        }
    };
    let compact = |a: RowAction| -> String {
        match a {
            RowAction::Insert => icons.get(Icon::Insert).to_string(),
            RowAction::Run => icons.get(Icon::Run).to_string(),
            RowAction::Edit => icons.get(Icon::Edit).to_string(),
            RowAction::Delete => icons.get(Icon::Delete).to_string(),
        }
    };
    let want_actions = selected || hovered;
    let full_labels: Vec<String> = order.iter().map(|a| format!(" {} ", full(*a))).collect();
    let compact_labels: Vec<String> = order.iter().map(|a| format!(" {} ", compact(*a))).collect();
    let full_w: usize = full_labels
        .iter()
        .map(|s| UnicodeWidthStr::width(s.as_str()))
        .sum();
    let compact_w: usize = compact_labels
        .iter()
        .map(|s| UnicodeWidthStr::width(s.as_str()))
        .sum();
    // Keep a usable name column: only show action labels when they leave at
    // least ROW_NAME_MIN_WIDTH for the snippet name (plus the 2-cell marker).
    let (labels, actions_w, show_actions) = if !want_actions {
        (Vec::new(), 0usize, false)
    } else if panel_width >= HEADER_LABEL_MIN_WIDTH && width >= full_w + 2 + ROW_NAME_MIN_WIDTH {
        (full_labels, full_w, true)
    } else if panel_width >= HEADER_CONTROL_MIN_WIDTH && width >= compact_w + 2 + ROW_NAME_MIN_WIDTH
    {
        (compact_labels, compact_w, true)
    } else {
        (Vec::new(), 0usize, false)
    };

    let mut spans: Vec<Span> = Vec::new();
    let mut hits: Vec<(usize, usize, RowAction)> = Vec::new();
    let mut used = 0usize;

    let sel_icon = if selected {
        icons.get(Icon::Selected)
    } else {
        " "
    };
    spans.push(Span::styled(
        format!("{sel_icon} "),
        if selected {
            theme::accent()
        } else {
            theme::muted()
        },
    ));
    used += 2;

    let left_w = width.saturating_sub(actions_w);
    let left_avail = left_w.saturating_sub(used).max(1);
    let name_style = if selected {
        theme::selected()
    } else if hovered {
        theme::hovered()
    } else {
        theme::text()
    };
    let display_name = row.snippet.display_name();
    let name_full_w = UnicodeWidthStr::width(display_name.as_str());
    if name_full_w <= left_avail {
        spans.push(Span::styled(display_name.clone(), name_style));
        used += name_full_w;
        // Tags follow the name as muted `#tag` labels, same as rex-ssh.
        for tag in &row.snippet.tags {
            let inner = truncate_width(tag, ROW_TAG_MAX_WIDTH);
            let label_w = UnicodeWidthStr::width(inner.as_str()) + 1;
            let remaining = left_w.saturating_sub(used);
            if remaining < 1 + label_w {
                break;
            }
            spans.push(Span::styled(" ", theme::muted()));
            spans.push(Span::styled("#", theme::muted()));
            spans.push(Span::styled(inner, theme::muted()));
            used += 1 + label_w;
        }
    } else {
        let name = truncate_width(&display_name, left_avail);
        let w = UnicodeWidthStr::width(name.as_str());
        spans.push(Span::styled(name, name_style));
        used += w;
    }
    if left_w > used {
        spans.push(Span::raw(" ".repeat(left_w - used)));
        used = left_w;
    }

    if show_actions {
        for (label, action) in labels.iter().zip(order.iter()) {
            let w = UnicodeWidthStr::width(label.as_str());
            hits.push((used, w, *action));
            spans.push(Span::styled(label.clone(), theme::accent()));
            used += w;
        }
    }
    (Line::from(spans), hits)
}

fn draw_list(f: &mut Frame, app: &mut App, area: Rect, panel_width: u16, scrollbar_x: Option<u16>) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    if app.rows.is_empty() {
        let msg = if app.search.is_empty() {
            tr(app, "还没有 Snippet。", "No snippets yet.").to_string()
        } else {
            tr(app, "没有匹配的 Snippet。", "No matching snippets.").to_string()
        };
        f.render_widget(
            Paragraph::new(truncate_width(&msg, area.width as usize)).style(theme::secondary()),
            area,
        );
        return;
    }
    let height = area.height as usize;
    if app.selected >= app.list_scroll + height {
        app.list_scroll = app.selected + 1 - height;
    }
    if app.selected < app.list_scroll {
        app.list_scroll = app.selected;
    }
    if app.list_scroll + height > app.rows.len() {
        app.list_scroll = app.rows.len().saturating_sub(height);
    }
    let show_scrollbar = app.rows.len() > height;
    let list_width = area.width;
    for i in 0..height {
        let idx = app.list_scroll + i;
        let Some(row) = app.rows.get(idx) else { break };
        let rect = Rect::new(area.x, area.y + i as u16, list_width, 1);
        let selected = idx == app.selected;
        let hovered = rect_hovered(app, rect);
        let (line, actions) = row_line(
            app,
            row,
            selected,
            hovered,
            rect.width as usize,
            panel_width,
        );
        f.render_widget(Paragraph::new(Text::from(vec![line])), rect);
        for (offset, len, action) in actions {
            let ax = rect.x.saturating_add(offset as u16);
            let aw = (len as u16).min(rect.x.saturating_add(rect.width).saturating_sub(ax));
            if aw > 0 {
                app.hits.push((
                    Rect::new(ax, rect.y, aw, 1),
                    HitAction::RowAction(idx, action),
                ));
            }
        }
        app.hits.push((rect, HitAction::Row(idx)));
    }
    if show_scrollbar {
        let x = scrollbar_x.unwrap_or(area.x + area.width.saturating_sub(1));
        let max_scroll = app.rows.len().saturating_sub(height);
        let mut state = ScrollbarState::new(max_scroll + 1)
            .position(app.list_scroll)
            .viewport_content_length(height);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(Some("↑"))
            .end_symbol(Some("↓"))
            .track_symbol(Some("│"))
            .thumb_symbol("█")
            .style(theme::muted())
            .thumb_style(theme::accent());
        f.render_stateful_widget(scrollbar, Rect::new(x, area.y, 1, area.height), &mut state);
    }
}

fn detail_lines(app: &App, snippet: &Snippet, width: usize) -> Vec<Line<'static>> {
    let icons = app.icons();
    let mut rows: Vec<(&'static str, &'static str, String, bool)> = Vec::new();
    let tags_text = if snippet.tags.is_empty() {
        "—".to_string()
    } else {
        snippet
            .tags
            .iter()
            .map(|tag| format!("#{tag}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    rows.push(("标签", "Tags", tags_text, snippet.tags.is_empty()));
    if !snippet.updated_at.is_empty() {
        rows.push((
            "更新",
            "Updated",
            snippet.updated_at.chars().take(10).collect::<String>(),
            false,
        ));
    }
    rows.push(("命令", "Command", snippet.command.clone(), false));
    if !snippet.description.is_empty() {
        rows.push(("备注", "Notes", snippet.description.clone(), true));
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        truncate_width(&snippet.display_name(), width.saturating_sub(1)),
        theme::title(),
    )));
    if width > 0 {
        lines.push(Line::from(Span::styled(
            icons.get(Icon::Separator).repeat(width),
            theme::border(),
        )));
    }
    lines.push(Line::from(""));

    let label_w = rows
        .iter()
        .map(|(zh, en, _, _)| UnicodeWidthStr::width(tr(app, zh, en)) as usize)
        .max()
        .unwrap_or(4);
    let value_w = width.saturating_sub(label_w + 2).max(4);
    for (zh, en, value, muted) in rows {
        let label = tr(app, zh, en);
        let pad = label_w.saturating_sub(UnicodeWidthStr::width(label) as usize);
        let value_style = if muted { theme::muted() } else { theme::text() };
        let parts = wrap_command(&value, value_w);
        for (idx, part) in parts.iter().enumerate() {
            if idx == 0 {
                lines.push(Line::from(vec![
                    Span::styled(format!("{label}{}  ", " ".repeat(pad)), theme::muted()),
                    Span::styled(part.clone(), value_style),
                ]));
            } else {
                lines.push(Line::from(Span::styled(
                    format!("{}{}", " ".repeat(label_w + 2), part),
                    value_style,
                )));
            }
        }
    }
    lines
}

fn draw_detail(f: &mut Frame, app: &mut App, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let inner = if area.width > 4 {
        Rect::new(area.x + 2, area.y, area.width - 4, area.height)
    } else {
        area
    };
    let Some(snippet) = app.selected_snippet_cloned() else {
        f.render_widget(
            Paragraph::new(tr(app, "未选择 Snippet", "No snippet selected").to_string())
                .style(theme::muted()),
            inner,
        );
        return;
    };
    let lines = detail_lines(app, &snippet, inner.width as usize);
    f.render_widget(
        Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false }),
        inner,
    );
}

/* ------------------------------------------------------------------ */
/* Drawing: modals                                                     */
/* ------------------------------------------------------------------ */

/// Spans for an input box: `[ text▏ × ]`. The cursor cell is reserved while
/// focused so the closing bracket stays put while the cursor blinks. Long
/// values keep their tail visible behind a leading ellipsis, and a non-empty
/// value gets a trailing clear glyph. Returns the spans plus the column offset
/// of that glyph relative to the box start.
fn input_spans(
    value: &str,
    max_w: usize,
    focused: bool,
    cursor_visible: bool,
) -> (Vec<Span<'static>>, Option<usize>) {
    let reserve_cursor = focused && max_w > 4;
    let clear_w = if focused && !value.is_empty() && max_w >= 10 {
        2
    } else {
        0
    };
    let text_max = max_w.saturating_sub(4 + usize::from(reserve_cursor) + clear_w);
    let shown = tail_truncate(value, text_max);
    let shown_w = UnicodeWidthStr::width(shown.as_str());
    let mut spans = vec![Span::styled("[ ", theme::border())];
    spans.push(Span::styled(shown, theme::text()));
    if reserve_cursor {
        let cursor = if cursor_visible {
            icons().get(Icon::Cursor)
        } else {
            " "
        };
        spans.push(Span::styled(cursor, theme::accent()));
    }
    let clear_offset = if clear_w > 0 {
        let off = 2 + shown_w + usize::from(reserve_cursor) + 1;
        spans.push(Span::styled(
            format!(" {}", icons().get(Icon::Close)),
            theme::secondary(),
        ));
        Some(off)
    } else {
        None
    };
    spans.push(Span::styled(" ]", theme::border()));
    (spans, clear_offset)
}

fn draw_select_box(
    f: &mut Frame,
    app: &mut App,
    x: u16,
    y: u16,
    max_x: u16,
    label: &str,
    field: usize,
    open: bool,
) -> Rect {
    let text = format!("[ {label} {} ]", icons().get(Icon::Expand));
    let w = (UnicodeWidthStr::width(text.as_str()) as u16).min(max_x.saturating_sub(x));
    let rect = Rect::new(x, y, w, 1);
    let hovered = rect_hovered(app, rect);
    let style = if open {
        theme::form_focus()
    } else if hovered {
        theme::accent()
    } else {
        theme::text()
    };
    f.render_widget(
        Paragraph::new(truncate_width(&text, w as usize)).style(style),
        rect,
    );
    app.hits.push((rect, HitAction::SelectField(field)));
    rect
}

fn draw_select_dropdown(f: &mut Frame, app: &mut App, anchor: Rect, sel: &SelectState) {
    let rows = sel.options.len() as u16;
    if rows == 0 {
        return;
    }
    let width = sel
        .options
        .iter()
        .map(|(_, label)| UnicodeWidthStr::width(label.as_str()))
        .max()
        .unwrap_or(8)
        .max(10)
        .min(40) as u16
        + 4;
    let mut y = anchor.y + 1;
    let screen = f.area();
    if y + rows + 2 > screen.y + screen.height {
        y = anchor.y.saturating_sub(rows + 2);
    }
    let area = Rect::new(
        anchor.x.min(screen.x + screen.width.saturating_sub(width)),
        y,
        width.min(screen.width),
        rows + 2,
    );
    f.render_widget(Clear, area);
    let (block, inner) = modal_block(tr(app, "选择", "Select"), area);
    f.render_widget(block, area);
    for (i, (_, label)) in sel.options.iter().enumerate() {
        if i as u16 >= inner.height {
            break;
        }
        let rect = Rect::new(inner.x, inner.y + i as u16, inner.width, 1);
        let hovered = rect_hovered(app, rect);
        let active = i == sel.current;
        let style = if i == sel.cursor {
            theme::form_focus()
        } else if active {
            theme::selected()
        } else if hovered {
            theme::hovered()
        } else {
            theme::text()
        };
        f.render_widget(
            Paragraph::new(truncate_width(label, inner.width as usize)).style(style),
            rect,
        );
        // Option rows are drawn on top of everything else, so their hit targets
        // must take priority over underlying fields/buttons.
        app.hits.insert(0, (rect, HitAction::SelectOption(i)));
    }
}

fn draw_modal(f: &mut Frame, app: &mut App, full_area: Rect) {
    // Modal hits replace the main screen's hits so only modal controls react.
    app.hits.clear();
    let modal = app.modal.clone();
    match modal {
        None => {}
        Some(Modal::Help { scroll }) => draw_help_modal(f, app, full_area, scroll),
        Some(Modal::DeleteConfirm { focus }) => draw_delete_modal(f, app, full_area, focus),
        Some(Modal::Form(form)) => draw_form_modal(f, app, full_area, &form),
        Some(Modal::Settings(state)) => draw_settings_modal(f, app, full_area, &state),
    }
}

const REPO_URL: &str = "https://github.com/hellolib/rex-snippets";

fn open_repo_url() {
    let _ = crate::platform::current().urls().open(REPO_URL);
}

fn about_panel_block(title: String) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme::border())
        .title(format!(" {title} "))
}

fn draw_help_modal(f: &mut Frame, app: &mut App, full_area: Rect, scroll: u16) {
    let area = centered_rect_rows(
        MODAL_WIDTH_PERCENT,
        (full_area.height.saturating_sub(4)).max(12),
        full_area,
    );
    f.render_widget(Clear, area);
    let (block, inner) = modal_block(tr(app, "关于", "About"), area);
    f.render_widget(block, area);
    if inner.height < 7 || inner.width < 20 {
        app.hits
            .push((full_area, HitAction::Button(Btn::HelpClose)));
        return;
    }
    let content_h = inner.height.saturating_sub(2);
    let sw_h = if content_h >= 10 { 4 } else { 3 }.min(content_h);
    let help_h = content_h.saturating_sub(sw_h);
    let sw_area = Rect::new(inner.x, inner.y, inner.width, sw_h);
    let help_area = Rect::new(inner.x, inner.y + sw_h, inner.width, help_h);

    // Software information panel: version + repository link.
    let sw_block = about_panel_block(tr(app, "软件信息", "Software").to_string());
    let sw_inner = sw_block.inner(sw_area);
    f.render_widget(sw_block, sw_area);
    if sw_inner.height >= 1 && sw_inner.width > 0 {
        let ver_label = format!("{}:", tr(app, "版本号", "Version"));
        let repo_label = format!("{}:", tr(app, "仓库地址", "Repository"));
        let label_w = UnicodeWidthStr::width(ver_label.as_str())
            .max(UnicodeWidthStr::width(repo_label.as_str()));
        let version = format!("v{}", env!("CARGO_PKG_VERSION"));
        let ver_line = Line::from(vec![
            Span::styled(
                format!(
                    "{}{}  ",
                    ver_label,
                    " ".repeat(label_w.saturating_sub(UnicodeWidthStr::width(ver_label.as_str())))
                ),
                theme::muted(),
            ),
            Span::styled(version, theme::text()),
        ]);
        f.render_widget(
            Paragraph::new(ver_line),
            Rect::new(sw_inner.x, sw_inner.y, sw_inner.width, 1),
        );
        if sw_inner.height >= 2 {
            let row_y = sw_inner.y + 1;
            let label_text = format!(
                "{}{}  ",
                repo_label,
                " ".repeat(label_w.saturating_sub(UnicodeWidthStr::width(repo_label.as_str())))
            );
            let shown_label = truncate_width(&label_text, sw_inner.width as usize);
            let label_cells = UnicodeWidthStr::width(shown_label.as_str()) as u16;
            f.render_widget(
                Paragraph::new(Span::styled(shown_label, theme::muted())),
                Rect::new(sw_inner.x, row_y, label_cells.min(sw_inner.width), 1),
            );
            let link = "GitHub".to_string();
            let avail = sw_inner.width.saturating_sub(label_cells) as usize;
            let shown_link = truncate_width(&link, avail);
            let link_w = UnicodeWidthStr::width(shown_link.as_str()) as u16;
            if link_w > 0 {
                let rect = Rect::new(sw_inner.x + label_cells, row_y, link_w, 1);
                let hovered = rect_hovered(app, rect);
                let mut style = theme::accent().add_modifier(Modifier::UNDERLINED);
                if hovered {
                    style = style.add_modifier(Modifier::BOLD);
                }
                f.render_widget(Paragraph::new(Span::styled(shown_link, style)), rect);
                app.hits.push((rect, HitAction::OpenRepo));
            }
        }
    }

    // Usage help panel (scrollable).
    let help_block = about_panel_block(tr(app, "使用帮助", "Help").to_string());
    let help_inner = help_block.inner(help_area);
    f.render_widget(help_block, help_area);
    let mut max_scroll = 0u16;
    if help_inner.height > 0 && help_inner.width > 0 {
        let msg_h = help_inner.height as usize;
        let raw = tr(
            app,
            "列表\n  ↑↓ / j k        选择（鼠标点击、滚轮也可）\n  双击条目         插入到输入框\n  Enter / 插入     把命令写入聚焦终端（不回车）\n  Ctrl+R / 运行    写入并回车执行\n  /                搜索（Esc 清空）\n  n / +            新建 Snippet\n  e / ✎            编辑选中的 Snippet\n  d / ×            删除选中的 Snippet（二次确认）\n  s / ⚙            设置\n  l / 布局         切换侧边栏 / 浮层布局\n  ? / i            本帮助\n  q / Esc / ✕      关闭面板\n\n编辑表单\n  Tab / ↑↓ / 点击  切换字段\n  Enter            下一字段（命令字段换行）\n  Ctrl+S / 保存    保存\n  Esc / 取消       取消\n\n设置\n  Tab / ↑↓         切换字段\n  Enter / 空格     打开下拉选项\n  ← / →            开关项切换\n  Ctrl+S / 保存    保存设置\n  Ctrl+R / 重置    恢复默认值\n  Esc / 取消       关闭",
            "List\n  ↑↓ / j k        select (mouse click and wheel work too)\n  double click    insert at prompt\n  Enter / Insert  type the command into the focused terminal\n  Ctrl+R / Run    type it and press Enter\n  /               search (Esc clears)\n  n / +           new snippet\n  e / ✎           edit the selected snippet\n  d / ×           delete it (with confirmation)\n  s / ⚙           settings\n  l / layout      switch sidecar / overlay layout\n  ? / i           this help\n  q / Esc / ✕     close the panel\n\nForm\n  Tab / ↑↓ / click  move between fields\n  Enter             next field (newline in the command)\n  Ctrl+S / Save     save\n  Esc / Cancel      cancel\n\nSettings\n  Tab / ↑↓          move between fields\n  Enter / space     open the dropdown\n  ← / →             flip a toggle\n  Ctrl+S / Save     save settings\n  Ctrl+R / Reset    restore defaults\n  Esc / Cancel      close",
        );
        let all_lines = wrap_help_lines(raw, help_inner.width as usize);
        let total = all_lines.len();
        max_scroll = total.saturating_sub(msg_h) as u16;
        let start = scroll.min(max_scroll) as usize;
        let text: Vec<Line> = all_lines
            .into_iter()
            .skip(start)
            .take(msg_h)
            .map(|l| Line::from(Span::styled(l, theme::text())))
            .collect();
        f.render_widget(
            Paragraph::new(Text::from(text)),
            Rect::new(
                help_inner.x,
                help_inner.y,
                help_inner.width,
                help_inner.height,
            ),
        );
    }

    let y = inner.y + inner.height.saturating_sub(1);
    let close_w = UnicodeWidthStr::width(tr(app, "关闭", "Close")) as u16;
    let mut occupied_from = inner.x;
    if app.effective().show_key_hints {
        let hint = if max_scroll > 0 {
            format!(
                "↑/↓ {} / {} · {}",
                scroll.min(max_scroll) + 1,
                max_scroll + 1,
                tr(app, "Esc 关闭", "Esc close")
            )
        } else {
            tr(app, "Esc 关闭", "Esc close").to_string()
        };
        let avail = inner.width.saturating_sub(close_w + 2);
        if avail >= 12 {
            f.render_widget(
                Paragraph::new(truncate_width(&hint, avail as usize)).style(theme::muted()),
                Rect::new(inner.x, y, avail, 1),
            );
            occupied_from = inner.x + avail + 1;
        }
    } else if max_scroll > 0 {
        let hint = format!("↑/↓ {} / {}", scroll.min(max_scroll) + 1, max_scroll + 1);
        let w = UnicodeWidthStr::width(hint.as_str()) as u16;
        if w > 0 && w < inner.width {
            f.render_widget(
                Paragraph::new(truncate_width(&hint, w as usize)).style(theme::muted()),
                Rect::new(inner.x, y, w, 1),
            );
            occupied_from = inner.x + w + 1;
        }
    }
    let close_x = (inner.x + inner.width).saturating_sub(close_w);
    if close_x > occupied_from || max_scroll == 0 {
        draw_button_flow(
            f,
            app,
            inner,
            y,
            inner.y + inner.height,
            &[(
                Btn::HelpClose,
                tr(app, "关闭", "Close").to_string(),
                true,
                false,
            )],
        );
    }
    // Clicking anywhere dismisses the About dialog (except the repo link hit above).
    app.hits
        .push((full_area, HitAction::Button(Btn::HelpClose)));
}

fn draw_delete_modal(f: &mut Frame, app: &mut App, full_area: Rect, focus: usize) {
    let name = app
        .selected_snippet()
        .map(|s| s.display_name())
        .unwrap_or_default();
    let shown_name = truncate_width(&name, 40);
    let message = if app.lang == "zh-CN" {
        format!("删除「{shown_name}」？")
    } else {
        format!("Delete \"{shown_name}\"?")
    };
    let rows = wrapped_line_count(&message, 50) + 4;
    let area = centered_rect_rows(MODAL_WIDTH_PERCENT, rows, full_area);
    f.render_widget(Clear, area);
    let (block, inner) = modal_block(tr(app, "删除确认", "Delete"), area);
    f.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let buttons = [
        (
            Btn::DeleteCancel,
            tr(app, "取消", "Cancel").to_string(),
            focus == 0,
            false,
        ),
        (
            Btn::DeleteConfirm,
            tr(app, "删除", "Delete").to_string(),
            focus == 1,
            false,
        ),
    ];
    let del_btn_rows = button_rows_needed(inner.width, &buttons);
    let msg_h = inner.height.saturating_sub(del_btn_rows + 1);
    if msg_h > 0 {
        f.render_widget(
            Paragraph::new(wrapped_text(&message, inner.width as usize)),
            Rect::new(inner.x, inner.y, inner.width, msg_h),
        );
    }
    let y = inner.y + inner.height.saturating_sub(del_btn_rows);
    draw_button_flow(f, app, inner, y, inner.y + inner.height, &buttons);
    draw_modal_key_hint(
        f,
        app,
        inner,
        y,
        buttons_row_width(&buttons),
        tr(app, "y/Enter 确认 · n/Esc 取消", "y/Enter confirm · n/Esc cancel"),
    );
}

fn draw_form_modal(f: &mut Frame, app: &mut App, full_area: Rect, form: &FormState) {
    let buttons = [
        (
            Btn::FormCancel,
            tr(app, "取消", "Cancel").to_string(),
            false,
            false,
        ),
        (
            Btn::FormSave,
            tr(app, "保存", "Save").to_string(),
            true,
            false,
        ),
    ];
    // Inline error keeps one blank row above (separating it from the fields)
    // and one below (separating it from the buttons).
    let status_h = if form.error.is_some() { 2 } else { 0 };
    let name_label = tr(app, "名称", "Name");
    let cmd_label = tr(app, "命令", "Command");
    let tags_label = tr(app, "标签", "Tags");
    let desc_label = tr(app, "备注", "Notes");
    let label_w = [name_label, cmd_label, desc_label, tags_label]
        .iter()
        .map(|s| UnicodeWidthStr::width(*s))
        .max()
        .unwrap_or(4);
    // Marker (2 cells) + label column + two spaces, so every input lines up.
    let input_x = 2 + label_w + 2;

    // Size the modal to its content: name row, command box (top border sharing
    // the row with the label + wrapped command lines + bottom border), notes
    // row, tags row, plus the status line and buttons.
    let est_modal_w = ((full_area.width as u32 * MODAL_WIDTH_PERCENT as u32) / 100)
        .max(20)
        .min(full_area.width as u32) as u16;
    let est_inner_w = (est_modal_w as usize).saturating_sub(4);
    let est_box_w = est_inner_w.saturating_sub(input_x).max(6);
    let est_text_w = est_box_w.saturating_sub(5).max(4);
    let est_cmd_lines = wrap_command(&form.command, est_text_w).len().max(1) as u16;
    let content_lines = 5 + est_cmd_lines;
    let btn_rows_est = button_rows_needed(est_inner_w as u16, &buttons);
    let rows = content_lines + status_h + btn_rows_est + 3;
    let area = centered_rect_rows(MODAL_WIDTH_PERCENT, rows, full_area);
    f.render_widget(Clear, area);
    let title = if form.id.is_some() {
        tr(app, "编辑 Snippet", "Edit snippet")
    } else {
        tr(app, "新建 Snippet", "New snippet")
    };
    let (block, inner) = modal_block(title, area);
    f.render_widget(block, area);
    if inner.height < 3 || inner.width < 24 {
        return;
    }
    let btn_rows = button_rows_needed(inner.width, &buttons);
    let field_rows = inner.height.saturating_sub(btn_rows + status_h + 1).max(1);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut field_y: Vec<(usize, u16)> = Vec::new();
    let icons = icons();
    let label = |name: &str, focused: bool, required: bool| -> Vec<Span<'static>> {
        let mut spans = vec![Span::styled(
            if focused {
                format!("{} ", icons.get(Icon::Selected))
            } else {
                "  ".to_string()
            },
            theme::active_filter(),
        )];
        spans.push(Span::styled(
            pad_display(name, label_w),
            if required {
                theme::accent()
            } else {
                theme::secondary()
            },
        ));
        spans
    };
    let width = inner.width as usize;
    let mut clear_hits: Vec<(usize, u16, usize)> = Vec::new();
    let cursor_visible = app.search_cursor_visible;
    let mut push_field = |lines: &mut Vec<Line<'static>>,
                          field_y: &mut Vec<(usize, u16)>,
                          clear_hits: &mut Vec<(usize, u16, usize)>,
                          idx: usize,
                          name: &str,
                          value: &str,
                          focused: bool,
                          required: bool,
                          hint: Option<&str>| {
        let row = lines.len() as u16;
        let mut spans = label(name, focused, required);
        spans.push(Span::styled("  ", theme::text()));
        let hint_w = hint.map(|h| UnicodeWidthStr::width(h) + 2).unwrap_or(0);
        let avail = width.saturating_sub(input_x + hint_w).max(4);
        let (box_spans, clear_off) = input_spans(value, avail, focused, cursor_visible);
        if let Some(off) = clear_off {
            clear_hits.push((idx, row, input_x + off));
        }
        spans.extend(box_spans);
        if let Some(h) = hint {
            let used = input_x + spans_width(&spans);
            let target = width.saturating_sub(UnicodeWidthStr::width(h) + 2);
            if target > used {
                spans.push(Span::styled(" ".repeat(target - used), theme::text()));
            }
            spans.push(Span::styled(h.to_string(), theme::muted()));
        }
        field_y.push((idx, row));
        lines.push(Line::from(spans));
    };

    push_field(
        &mut lines,
        &mut field_y,
        &mut clear_hits,
        F_NAME,
        name_label,
        &form.name,
        form.focus == F_NAME,
        false,
        None,
    );

    // Command: rounded multiline box starts on the second row (its top border
    // has no label); the label sits one row lower, beside the first content
    // line, indented the same as the other inputs.
    let cmd_focused = form.focus == F_COMMAND;
    let box_w = width.saturating_sub(input_x).max(6);
    let inner_text_w = box_w.saturating_sub(4).max(4);
    let reserve_cursor = usize::from(cmd_focused);
    let cmd_clear = cmd_focused && !form.command.is_empty() && inner_text_w >= 12;
    let cmd_avail = inner_text_w
        .saturating_sub(reserve_cursor + usize::from(cmd_clear) * 2)
        .max(1);
    let cmd_wrapped = wrap_command(&form.command, cmd_avail);
    let cmd_line_count = cmd_wrapped.len();
    let mut cmd_rows: Vec<u16> = Vec::new();
    let indent = " ".repeat(input_x);
    cmd_rows.push(lines.len() as u16);
    lines.push(Line::from(Span::styled(
        format!("{indent}╭{}╮", "─".repeat(box_w.saturating_sub(2))),
        theme::border(),
    )));
    for (i, part) in cmd_wrapped.iter().enumerate() {
        let mut spans: Vec<Span<'static>> = Vec::new();
        if i == 0 {
            field_y.push((F_COMMAND, lines.len() as u16));
            spans.extend(label(cmd_label, cmd_focused, true));
            spans.push(Span::styled("  ", theme::text()));
        } else {
            spans.push(Span::styled(indent.clone(), theme::text()));
        }
        spans.push(Span::styled("│ ", theme::border()));
        let shown = truncate_width(part, cmd_avail);
        let mut used = UnicodeWidthStr::width(shown.as_str());
        spans.push(Span::styled(shown, theme::text()));
        if cmd_focused && i + 1 == cmd_line_count {
            spans.push(Span::styled(
                icons.get(Icon::Cursor).to_string(),
                theme::accent(),
            ));
            used += 1;
        }
        if cmd_clear && i + 1 == cmd_line_count {
            // The clear glyph sits at the right edge of the box, not glued to
            // the end of the command text.
            let pad = inner_text_w.saturating_sub(used + 2);
            if pad > 0 {
                spans.push(Span::styled(" ".repeat(pad), theme::text()));
                used += pad;
            }
            clear_hits.push((
                F_COMMAND,
                lines.len() as u16,
                input_x + 2 + inner_text_w - 2,
            ));
            spans.push(Span::styled(
                format!(" {}", icons.get(Icon::Close)),
                theme::secondary(),
            ));
            used += 2;
        }
        if used < inner_text_w {
            spans.push(Span::styled(" ".repeat(inner_text_w - used), theme::text()));
        }
        spans.push(Span::styled(" │".to_string(), theme::border()));
        cmd_rows.push(lines.len() as u16);
        lines.push(Line::from(spans));
    }
    cmd_rows.push(lines.len() as u16);
    lines.push(Line::from(Span::styled(
        format!("{indent}╰{}╯", "─".repeat(box_w.saturating_sub(2))),
        theme::border(),
    )));

    let tags_hint = if inner.width >= 44 {
        Some(tr(app, "(用 ; 或 , 分隔)", "(use ; or ,)"))
    } else {
        None
    };
    push_field(
        &mut lines,
        &mut field_y,
        &mut clear_hits,
        F_TAGS,
        tags_label,
        &form.tags,
        form.focus == F_TAGS,
        false,
        tags_hint,
    );
    push_field(
        &mut lines,
        &mut field_y,
        &mut clear_hits,
        F_DESC,
        desc_label,
        &form.description,
        form.focus == F_DESC,
        false,
        None,
    );

    let shown = lines
        .into_iter()
        .take(field_rows as usize)
        .collect::<Vec<_>>();
    f.render_widget(
        Paragraph::new(Text::from(shown)),
        Rect::new(inner.x, inner.y, inner.width, field_rows),
    );
    for (idx, row, off) in &clear_hits {
        if *row < field_rows && *off + 1 < inner.width as usize {
            app.hits.push((
                Rect::new(inner.x + *off as u16, inner.y + *row, 2, 1),
                HitAction::ClearField(*idx),
            ));
        }
    }
    for (idx, row) in &field_y {
        if *row < field_rows {
            app.hits.push((
                Rect::new(inner.x, inner.y + *row, inner.width, 1),
                HitAction::Field(usize::MAX - *idx),
            ));
        }
    }
    for row in &cmd_rows {
        if *row < field_rows {
            app.hits.push((
                Rect::new(inner.x, inner.y + *row, inner.width, 1),
                HitAction::Field(usize::MAX - F_COMMAND),
            ));
        }
    }
    let btn_y = inner.y + inner.height.saturating_sub(btn_rows);
    if let Some(error) = &form.error {
        let y = btn_y.saturating_sub(2).max(inner.y);
        f.render_widget(
            Paragraph::new(truncate_width(error, inner.width as usize)).style(theme::error()),
            Rect::new(inner.x, y, inner.width, 1),
        );
    }
    draw_button_flow(f, app, inner, btn_y, inner.y + inner.height, &buttons);
    draw_modal_key_hint(
        f,
        app,
        inner,
        btn_y + btn_rows.saturating_sub(1),
        last_button_row_width(inner.width, &buttons),
        tr(app, "Ctrl+S 保存 · Esc 取消", "Ctrl+S save · Esc cancel"),
    );
}

fn settings_visible_items(state: &SettingsState) -> Vec<usize> {
    let ratio_field = if state.panel_layout == "sidecar" {
        S_RATIO
    } else {
        S_OVERLAY_RATIO
    };
    vec![
        S_LAYOUT,
        ratio_field,
        S_LANGUAGE,
        S_CONFIRM,
        S_HINTS,
        S_BTN_SAVE,
        S_BTN_RESET,
        S_BTN_CANCEL,
    ]
}

fn settings_fix_focus(state: &mut SettingsState) {
    let items = settings_visible_items(state);
    if !items.contains(&state.focus) {
        state.focus = items
            .iter()
            .copied()
            .find(|idx| *idx >= state.focus)
            .unwrap_or(items[0]);
    }
}

fn settings_move_focus(state: &mut SettingsState, delta: isize) {
    let items = settings_visible_items(state);
    let n = items.len() as isize;
    let next = match items.iter().position(|idx| *idx == state.focus) {
        Some(pos) => (pos as isize + delta).rem_euclid(n) as usize,
        None if delta > 0 => items
            .iter()
            .position(|idx| *idx >= state.focus)
            .unwrap_or(0),
        None => items
            .iter()
            .rposition(|idx| *idx <= state.focus)
            .unwrap_or(items.len() - 1),
    };
    state.focus = items[next];
}

fn settings_toggle_focus(state: &mut SettingsState) {
    match state.focus {
        S_LAYOUT => {
            state.panel_layout = if state.panel_layout == "sidecar" {
                "overlay"
            } else {
                "sidecar"
            }
            .to_string();
            settings_fix_focus(state);
        }
        S_LANGUAGE => {
            state.language = match state.language.as_str() {
                "auto" => "zh-CN",
                "zh-CN" => "en-US",
                _ => "auto",
            }
            .to_string();
        }
        S_CONFIRM => state.confirm_delete = !state.confirm_delete,
        S_HINTS => state.show_key_hints = !state.show_key_hints,
        _ => {}
    }
}

fn draw_settings_modal(f: &mut Frame, app: &mut App, full_area: Rect, state: &SettingsState) {
    let on_off = |b: bool| {
        if b {
            tr(app, "开", "On")
        } else {
            tr(app, "关", "Off")
        }
    };
    let mut fields: Vec<(usize, String, String)> = vec![(
        S_LAYOUT,
        tr(app, "面板布局", "Panel layout").to_string(),
        settings_select_value_label(state, S_LAYOUT, app.lang).unwrap_or_default(),
    )];
    if state.panel_layout == "sidecar" {
        fields.push((
            S_RATIO,
            tr(app, "侧边栏比例（0.05–0.90）", "Sidecar ratio (0.05–0.90)").to_string(),
            state.panel_ratio.clone(),
        ));
    } else {
        fields.push((
            S_OVERLAY_RATIO,
            tr(app, "悬浮窗比例（0.05–0.90）", "Overlay ratio (0.05–0.90)").to_string(),
            state.overlay_ratio.clone(),
        ));
    }
    fields.push((
        S_LANGUAGE,
        tr(app, "语言", "Language").to_string(),
        settings_select_value_label(state, S_LANGUAGE, app.lang).unwrap_or_default(),
    ));
    fields.push((
        S_CONFIRM,
        tr(app, "删除前确认", "Confirm deletes").to_string(),
        on_off(state.confirm_delete).to_string(),
    ));
    fields.push((
        S_HINTS,
        tr(app, "显示快捷键提示", "Show key hints").to_string(),
        on_off(state.show_key_hints).to_string(),
    ));

    let buttons = [
        (
            Btn::SettingsCancel,
            tr(app, "取消", "Cancel").to_string(),
            state.focus == S_BTN_CANCEL,
            false,
        ),
        (
            Btn::SettingsReset,
            tr(app, "重置", "Reset").to_string(),
            state.focus == S_BTN_RESET,
            false,
        ),
        (
            Btn::SettingsSave,
            tr(app, "保存", "Save").to_string(),
            state.focus == S_BTN_SAVE,
            false,
        ),
    ];
    let width = ((full_area.width as u32 * MODAL_WIDTH_PERCENT as u32) / 100)
        .max(20)
        .min(full_area.width as u32) as u16;
    let inner_w_est = width.saturating_sub(4);
    let btn_rows = button_rows_needed(inner_w_est, &buttons);
    let open_extra = app
        .select
        .as_ref()
        .map(|sel| sel.options.len() as u16 + 2)
        .unwrap_or(0);
    let status_h = if state.error.is_some() { 2 } else { 0 };
    let desired_rows = fields.len() as u16 + 2 + 3 + btn_rows + open_extra + status_h;
    let area = centered_rect_rows(MODAL_WIDTH_PERCENT, desired_rows, full_area);
    f.render_widget(Clear, area);
    let (block, inner) = modal_block(tr(app, "设置", "Settings"), area);
    f.render_widget(block, area);
    if inner.height < 5 || inner.width < 20 {
        return;
    }
    let longest_name = fields
        .iter()
        .map(|(_, name, _)| UnicodeWidthStr::width(name.as_str()))
        .max()
        .unwrap_or(12);
    let name_w = longest_name
        .min(26)
        .min((inner.width as usize).saturating_sub(4).max(4));
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut field_rows: Vec<(usize, u16)> = Vec::new();
    let mut select_rows: Vec<(usize, u16, String)> = Vec::new();
    let mut settings_clear_hits: Vec<(usize, u16, usize)> = Vec::new();
    let icons = icons();
    for (idx, display_name, shown) in fields {
        if idx == S_LAYOUT {
            lines.push(section_line(
                tr(app, "外观", "Appearance"),
                inner.width as usize,
            ));
        }
        if idx == S_CONFIRM {
            lines.push(section_line(
                tr(app, "行为", "Behavior"),
                inner.width as usize,
            ));
        }
        let focused = state.focus == idx;
        let value_w = (inner.width as usize).saturating_sub(3 + name_w).max(4);
        let mut spans = vec![
            Span::styled(
                if focused {
                    format!("{} ", icons.get(Icon::Selected))
                } else {
                    "  ".to_string()
                },
                theme::active_filter(),
            ),
            Span::styled(
                format!("{} ", pad_display(&display_name, name_w)),
                theme::secondary(),
            ),
        ];
        field_rows.push((idx, lines.len() as u16));
        let is_select =
            idx == S_LAYOUT || idx == S_LANGUAGE || idx == S_CONFIRM || idx == S_HINTS;
        if is_select {
            spans.push(Span::styled(" ".repeat(value_w), theme::text()));
            select_rows.push((idx, lines.len() as u16, shown));
        } else {
            let (box_spans, clear_off) =
                input_spans(&shown, value_w, focused, app.search_cursor_visible);
            if let Some(off) = clear_off {
                settings_clear_hits.push((idx, lines.len() as u16, 3 + name_w + off));
            }
            let used = spans_width(&box_spans);
            spans.extend(box_spans);
            if used < value_w {
                spans.push(Span::styled(" ".repeat(value_w - used), theme::text()));
            }
        }
        lines.push(Line::from(spans));
        // Reserve rows for the open dropdown directly under its field so
        // options never overlap neighboring fields.
        if let Some(sel) = app.select.as_ref() {
            if sel.field == idx {
                for _ in 0..sel.options.len() + 2 {
                    lines.push(Line::from(""));
                }
            }
        }
    }
    let fields_h = inner.height.saturating_sub(btn_rows + 1);
    f.render_widget(
        Paragraph::new(Text::from(lines)),
        Rect::new(inner.x, inner.y, inner.width, fields_h),
    );
    let mut open_select_rect: Option<Rect> = None;
    for (idx, line_no, label) in &select_rows {
        if *line_no >= fields_h {
            continue;
        }
        let y = inner.y + *line_no;
        let open = app
            .select
            .as_ref()
            .map(|sel| sel.field == *idx)
            .unwrap_or(false);
        let rect = draw_select_box(
            f,
            app,
            inner.x + name_w as u16 + 3,
            y,
            inner.x + inner.width,
            label,
            *idx,
            open,
        );
        if open {
            open_select_rect = Some(rect);
        }
    }
    for (idx, row, off) in &settings_clear_hits {
        if *row < fields_h && *off + 1 < inner.width as usize {
            app.hits.push((
                Rect::new(inner.x + *off as u16, inner.y + *row, 2, 1),
                HitAction::ClearField(*idx),
            ));
        }
    }
    for (idx, row) in &field_rows {
        if *row < fields_h {
            app.hits.push((
                Rect::new(inner.x, inner.y + *row, inner.width, 1),
                HitAction::Field(usize::MAX - *idx),
            ));
        }
    }
    let btn_y = inner.y + inner.height.saturating_sub(btn_rows);
    if let Some(err) = &state.error {
        let y = btn_y.saturating_sub(2).max(inner.y);
        f.render_widget(
            Paragraph::new(truncate_width(err, inner.width as usize)).style(theme::error()),
            Rect::new(inner.x, y, inner.width, 1),
        );
    }
    draw_button_flow(f, app, inner, btn_y, inner.y + inner.height, &buttons);
    draw_modal_key_hint(
        f,
        app,
        inner,
        btn_y + btn_rows.saturating_sub(1),
        last_button_row_width(inner.width, &buttons),
        tr(app, "Ctrl+S 保存 · Ctrl+R 重置 · Esc 取消", "Ctrl+S save · Ctrl+R reset · Esc cancel"),
    );
    if let (Some(sel), Some(anchor)) = (app.select.clone(), open_select_rect) {
        draw_select_dropdown(f, app, anchor, &sel);
    }
}

/* ------------------------------------------------------------------ */
/* Terminal lifecycle                                                  */
/* ------------------------------------------------------------------ */

struct TermGuard {
    active: bool,
}

impl TermGuard {
    fn enter() -> Result<Self, String> {
        enable_raw_mode().map_err(|e| format!("raw mode failed: {e}"))?;
        let mut guard = Self { active: true };
        let mut out = io::stdout();
        if let Err(e) = execute!(out, EnterAlternateScreen, EnableMouseCapture) {
            guard.restore();
            return Err(format!("alternate screen failed: {e}"));
        }
        Ok(guard)
    }

    fn restore(&mut self) {
        if self.active {
            self.active = false;
            let mut out = io::stdout();
            let _ = execute!(out, DisableMouseCapture, LeaveAlternateScreen, Show);
            let _ = disable_raw_mode();
        }
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

fn install_signal_handlers() {
    crate::platform::current()
        .signals()
        .install_shutdown_handlers();
}

fn shutdown_requested() -> bool {
    crate::platform::current().signals().shutdown_requested()
}

/// Restore the terminal without relying on `TermGuard` (panic path).
fn restore_terminal_best_effort() {
    let mut out = io::stdout();
    let _ = execute!(out, DisableMouseCapture, LeaveAlternateScreen, Show);
    let _ = disable_raw_mode();
}

/// True when a modal text field is focused and should show a blinking cursor.
fn modal_input_focused(app: &App) -> bool {
    match app.modal.as_ref() {
        Some(Modal::Form(_)) => true,
        Some(Modal::Settings(state)) => state.focus == S_RATIO || state.focus == S_OVERLAY_RATIO,
        _ => false,
    }
}

pub fn run_panel(socket: &str) -> i32 {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!("rex-snippets panel: stdin and stdout must be terminals");
        return 2;
    }
    install_signal_handlers();
    let paths = Paths::from_env();
    let mut bridge = BridgeClient::new(socket);
    let _ = bridge.call("ping", serde_json::json!({}));
    let mut app = App::new(paths, bridge);

    let mut guard = match TermGuard::enter() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal_best_effort();
        prev_hook(info);
    }));
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = match Terminal::new(backend) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("terminal init failed: {e}");
            guard.restore();
            return 1;
        }
    };
    let _ = terminal.hide_cursor();

    let mut last_cursor_tick = Instant::now();
    let mut was_cursor_busy = false;
    let res = loop {
        if shutdown_requested() || app.quit {
            break Ok(());
        }
        // Blink the cursor in the search field and in modal text fields.
        let cursor_busy = app.search_mode || modal_input_focused(&app);
        if cursor_busy && !was_cursor_busy {
            app.search_cursor_visible = true;
            last_cursor_tick = Instant::now();
        } else if cursor_busy && last_cursor_tick.elapsed() >= Duration::from_millis(500) {
            app.search_cursor_visible = !app.search_cursor_visible;
            last_cursor_tick = Instant::now();
        } else if !cursor_busy {
            app.search_cursor_visible = true;
        }
        was_cursor_busy = cursor_busy;
        if let Some(toast) = &app.toast {
            if Instant::now() >= toast.expires {
                app.toast = None;
            }
        }
        if let Err(e) = terminal.draw(|f| {
            let area = f.area();
            draw_main(f, &mut app, area);
            if app.modal.is_some() {
                draw_modal(f, &mut app, area);
            }
        }) {
            break Err(format!("draw failed: {e}"));
        }
        if app.quit {
            break Ok(());
        }
        match event::poll(Duration::from_millis(80)) {
            Ok(true) => match event::read() {
                Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => {
                    if let Some(modal) = app.modal.take() {
                        app.modal = handle_modal_key(&mut app, modal, key);
                    } else {
                        handle_main_key(&mut app, key);
                    }
                }
                Ok(Event::Mouse(mouse)) => {
                    handle_mouse(&mut app, mouse.kind, mouse.column, mouse.row);
                }
                Ok(Event::Resize(_, _)) => {}
                Ok(_) => {}
                Err(e) => break Err(format!("event read failed: {e}")),
            },
            Ok(false) => {}
            Err(e) => break Err(format!("event poll failed: {e}")),
        }
    };
    drop(terminal);
    guard.restore();
    match res {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> App {
        let dir = tempfile::tempdir().unwrap();
        let vars = vec![
            (
                "HOME".to_string(),
                dir.path().to_string_lossy().into_owned(),
            ),
            (
                "REX_SNIPPETS_DATA_DIR".to_string(),
                dir.path().join("data").to_string_lossy().into_owned(),
            ),
        ];
        let paths = Paths::resolve(&vars);
        App::new(paths, BridgeClient::new("/tmp/none.sock"))
    }

    fn render_text(app: &mut App, width: u16, height: u16) -> String {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| {
                let area = f.area();
                draw_main(f, app, area);
                if app.modal.is_some() {
                    draw_modal(f, app, area);
                }
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..height {
            let mut x = 0u16;
            while x < width {
                let sym = buf.cell((x, y)).map(|c| c.symbol()).unwrap_or(" ");
                out.push_str(sym);
                let span = UnicodeWidthStr::width(sym).max(1) as u16;
                x = x.saturating_add(span);
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn form_validate_requires_name_and_command() {
        let mut form = FormState::new();
        assert!(form.validate().is_err());
        form.name = " Demo ".into();
        assert!(form.validate().is_err());
        form.command = "git status\n".into();
        let (name, cmd, _) = form.validate().unwrap();
        assert_eq!(name, "Demo");
        assert_eq!(cmd, "git status");
    }

    #[test]
    fn hit_at_finds_first_matching_rect() {
        let mut app = test_app();
        app.hits
            .push((Rect::new(0, 0, 3, 1), HitAction::Button(Btn::New)));
        app.hits.push((Rect::new(0, 5, 10, 2), HitAction::Row(7)));
        assert!(matches!(
            hit_at(&app, 1, 0),
            Some(HitAction::Button(Btn::New))
        ));
        assert!(matches!(hit_at(&app, 5, 6), Some(HitAction::Row(7))));
        assert!(hit_at(&app, 50, 50).is_none());
    }

    fn inner_blank(line: &str) -> bool {
        line.trim()
            .trim_matches(|c| c == '│' || c == '╭' || c == '╮' || c == '╰' || c == '╯')
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .is_empty()
    }

    #[test]
    fn inline_error_keeps_one_blank_row_above_and_below() {
        let mut app = test_app();
        let mut form = FormState::new();
        form.error = Some("命令不能为空".into());
        app.modal = Some(Modal::Form(form));
        let text = render_text(&mut app, 80, 24);
        let lines: Vec<&str> = text.lines().collect();
        let err_idx = lines
            .iter()
            .position(|l| l.contains("命令不能为空"))
            .expect("error line");
        assert!(inner_blank(lines[err_idx - 1]), "blank above error:\n{text}");
        assert!(inner_blank(lines[err_idx + 1]), "blank below error:\n{text}");

        let mut app = test_app();
        app.open_settings();
        if let Some(Modal::Settings(st)) = &mut app.modal {
            st.error = Some("bad ratio".into());
        }
        let text = render_text(&mut app, 80, 24);
        let lines: Vec<&str> = text.lines().collect();
        let err_idx = lines
            .iter()
            .position(|l| l.contains("bad ratio"))
            .expect("settings error line");
        assert!(inner_blank(lines[err_idx - 1]), "blank above error:\n{text}");
        assert!(inner_blank(lines[err_idx + 1]), "blank below error:\n{text}");
    }

    #[test]
    fn truncate_and_pad_respect_display_width() {
        assert_eq!(truncate_width("abcdef", 4), "abc…");
        assert_eq!(pad_display("ab", 4), "ab  ");
        assert_eq!(tail_truncate("abcdef", 4), "…def");
        assert_eq!(tail_truncate("abc", 4), "abc");
    }

    #[test]
    fn input_box_shows_tail_and_clear_glyph() {
        // Focused: tail kept behind an ellipsis and a trailing clear glyph.
        let (spans, clear) = input_spans("0123456789abcdef", 12, true, true);
        let text: String = spans.iter().map(|s| s.content.to_string()).collect();
        assert!(text.starts_with("[ …"), "tail kept: {text}");
        assert!(text.contains("cdef"), "tail kept: {text}");
        assert!(text.ends_with("× ]"), "clear glyph: {text}");
        assert!(clear.is_some());
        // Unfocused: no clear glyph.
        let (spans, clear) = input_spans("0123456789abcdef", 12, false, true);
        let text: String = spans.iter().map(|s| s.content.to_string()).collect();
        assert!(!text.contains('×'), "no clear when unfocused: {text}");
        assert!(clear.is_none());
        // Empty focused: no clear glyph either.
        let (spans, clear) = input_spans("", 12, true, true);
        let text: String = spans.iter().map(|s| s.content.to_string()).collect();
        assert!(!text.contains('×'), "empty field has no clear: {text}");
        assert!(clear.is_none());
    }

    #[test]
    fn clicking_clear_glyph_empties_the_field() {
        let mut app = test_app();
        let mut form = FormState::new();
        form.name = "demo".into();
        form.tags = "keep".into();
        form.focus = F_NAME;
        app.modal = Some(Modal::Form(form));
        let _ = render_text(&mut app, 80, 24);
        let hit = app
            .hits
            .iter()
            .find(|(_, action)| matches!(action, HitAction::ClearField(F_NAME)))
            .cloned()
            .expect("clear hit for name");
        handle_mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            hit.0.x,
            hit.0.y,
        );
        match &app.modal {
            Some(Modal::Form(f)) => {
                assert!(f.name.is_empty());
                assert_eq!(f.tags, "keep");
                assert_eq!(f.focus, F_NAME);
            }
            _ => panic!("form missing"),
        }
    }

    #[test]
    fn settings_reset_fills_defaults_and_marks_pending() {
        let app = test_app();
        let state = app.reset_settings_state(S_LAYOUT);
        assert_eq!(state.panel_layout, "overlay");
        assert_eq!(state.panel_ratio, "0.30");
        assert_eq!(state.overlay_ratio, "0.70");
        assert_eq!(state.language, "auto");
        assert!(state.confirm_delete);
        assert!(state.show_key_hints);
        assert!(state.reset_pending);
    }

    #[test]
    fn settings_ratio_field_follows_layout() {
        let mut state = test_app().settings_state_from();
        assert!(settings_visible_items(&state).contains(&S_OVERLAY_RATIO));
        assert!(!settings_visible_items(&state).contains(&S_RATIO));
        state.panel_layout = "sidecar".into();
        assert!(settings_visible_items(&state).contains(&S_RATIO));
        assert!(!settings_visible_items(&state).contains(&S_OVERLAY_RATIO));
        // Toggling layout with ←/→ fixes focus onto a visible field.
        state.focus = S_LAYOUT;
        state.panel_layout = "overlay".into();
        settings_toggle_focus(&mut state);
        assert_eq!(state.panel_layout, "sidecar");
        assert!(settings_visible_items(&state).contains(&state.focus));
        // Focus on the overlay ratio field is redirected to a visible field.
        state.focus = S_OVERLAY_RATIO;
        settings_fix_focus(&mut state);
        assert!(settings_visible_items(&state).contains(&state.focus));
    }

    #[test]
    fn header_layout_button_and_sidecar_layout() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let mut app = test_app();
        let mut terminal = Terminal::new(TestBackend::new(110, 30)).unwrap();
        terminal.draw(|f| draw_main(f, &mut app, f.area())).unwrap();
        assert!(
            app.hits
                .iter()
                .any(|(_, h)| matches!(h, HitAction::Button(Btn::Layout))),
            "header should expose a layout button"
        );
        app.settings.effective.panel_layout = "sidecar".into();
        terminal.draw(|f| draw_main(f, &mut app, f.area())).unwrap();
        // Sidecar layout draws a single list column, no detail pane hits.
        assert!(app
            .hits
            .iter()
            .any(|(_, h)| matches!(h, HitAction::Row(_))
                || matches!(h, HitAction::Button(Btn::Layout))));
    }

    #[test]
    fn select_dropdown_options_take_hit_priority() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let mut app = test_app();
        app.open_settings();
        if let Some(Modal::Settings(st)) = app.modal.as_mut() {
            st.focus = S_LANGUAGE;
        }
        app.select = Some(SelectState {
            field: S_LANGUAGE,
            settings: true,
            options: vec![
                ("auto".to_string(), "自动".to_string()),
                ("zh-CN".to_string(), "简体中文".to_string()),
            ],
            current: 0,
            cursor: 0,
        });
        let mut terminal = Terminal::new(TestBackend::new(110, 30)).unwrap();
        terminal
            .draw(|f| {
                let area = f.area();
                draw_main(f, &mut app, area);
                draw_modal(f, &mut app, area);
            })
            .unwrap();
        assert!(matches!(
            app.hits.first(),
            Some((_, HitAction::SelectOption(_)))
        ));
    }

    #[test]
    fn selected_row_shows_actions_without_hover() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let mut app = test_app();
        let dir = tempfile::tempdir().unwrap();
        let vars = vec![
            (
                "HOME".to_string(),
                dir.path().to_string_lossy().into_owned(),
            ),
            (
                "REX_SNIPPETS_DATA_DIR".to_string(),
                dir.path().join("data").to_string_lossy().into_owned(),
            ),
        ];
        app.paths = Paths::resolve(&vars);
        storage::update_snippets(&app.paths, |f| {
            f.snippets.push(Snippet::new("A", "echo a", vec![], ""));
            Ok(())
        })
        .unwrap();
        app.refresh_data(None);
        let mut terminal = Terminal::new(TestBackend::new(110, 30)).unwrap();
        terminal.draw(|f| draw_main(f, &mut app, f.area())).unwrap();
        assert!(
            app.hits
                .iter()
                .any(|(_, h)| matches!(h, HitAction::RowAction(0, _))),
            "selected row should expose row actions"
        );
    }

    #[test]
    fn modal_input_focused_only_for_text_fields() {
        let mut app = test_app();
        assert!(!modal_input_focused(&app));
        app.modal = Some(Modal::Form(FormState::new()));
        assert!(modal_input_focused(&app));
        let mut st = app.settings_state_from();
        st.focus = S_LANGUAGE;
        app.modal = Some(Modal::Settings(st.clone()));
        assert!(!modal_input_focused(&app));
        st.focus = S_OVERLAY_RATIO;
        app.modal = Some(Modal::Settings(st));
        assert!(modal_input_focused(&app));
        let mut st2 = app.settings_state_from();
        st2.focus = S_RATIO;
        app.modal = Some(Modal::Settings(st2));
        assert!(modal_input_focused(&app));
    }

    #[test]
    fn reset_button_restores_defaults_and_save_writes_them() {
        use std::io::{BufRead, BufReader, Write};
        let dir = tempfile::tempdir().unwrap();
        let vars = vec![
            (
                "HOME".to_string(),
                dir.path().to_string_lossy().into_owned(),
            ),
            (
                "REX_SNIPPETS_DATA_DIR".to_string(),
                dir.path().join("data").to_string_lossy().into_owned(),
            ),
        ];
        let paths = Paths::resolve(&vars);
        storage::save_settings(
            &paths,
            &crate::model::SettingsFile {
                panel_layout: Some("overlay".into()),
                panel_ratio: Some(0.30),
                overlay_ratio: Some(0.5),
                language: Some("en-US".into()),
                confirm_delete: Some(false),
                show_key_hints: Some(true),
            },
        )
        .unwrap();
        // Fake bridge so save_settings can rebuild the panel (switch_layout).
        let sock = dir.path().join("bridge.sock");
        let listener = crate::platform::current()
            .ipc()
            .bind_listener(&sock)
            .unwrap();
        std::thread::spawn(move || loop {
            let Ok(stream) = listener.accept_stream() else {
                break;
            };
            let Ok(cloned) = stream.clone_stream() else {
                continue;
            };
            let mut stream = stream;
            std::thread::spawn(move || {
                let mut reader = BufReader::new(cloned);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    let id = serde_json::from_str::<serde_json::Value>(line.trim())
                        .ok()
                        .and_then(|v| v.get("id").cloned())
                        .unwrap_or(serde_json::Value::Null);
                    let resp = serde_json::json!({"id": id, "ok": true, "result": {}});
                    if stream.write_all(format!("{resp}\n").as_bytes()).is_err() {
                        break;
                    }
                    let _ = stream.flush();
                    line.clear();
                }
            });
        });
        let mut app = App::new(paths.clone(), BridgeClient::new(&sock.to_string_lossy()));
        assert!((app.effective().overlay_ratio - 0.5).abs() < 1e-9);
        let state = app.settings_state_from();
        let reset = handle_modal_button(&mut app, Modal::Settings(state), Btn::SettingsReset);
        let Some(Modal::Settings(reset_state)) = reset else {
            panic!("expected settings modal after reset");
        };
        assert_eq!(reset_state.overlay_ratio, "0.70");
        assert_eq!(reset_state.language, "auto");
        assert!(reset_state.confirm_delete);
        assert!(reset_state.reset_pending);
        app.modal = Some(Modal::Settings(reset_state.clone()));
        app.save_settings(reset_state);
        let saved = storage::load_settings(&paths).unwrap();
        assert_eq!(saved.overlay_ratio, Some(0.70));
        assert_eq!(saved.language.as_deref(), Some("auto"));
        assert_eq!(saved.confirm_delete, Some(true));
    }

    #[test]
    fn settings_ctrl_r_resets_pending_defaults() {
        let mut app = test_app();
        app.open_settings();
        let mut state = match app.modal.clone().unwrap() {
            Modal::Settings(s) => s,
            _ => unreachable!(),
        };
        state.overlay_ratio = "0.90".into();
        state.language = "en-US".into();
        state.confirm_delete = false;
        let key = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);
        app.modal = handle_settings_key(&mut app, state, key);
        match app.modal.clone().unwrap() {
            Modal::Settings(s) => {
                assert_eq!(s.overlay_ratio, "0.70");
                assert_eq!(s.language, "auto");
                assert!(s.confirm_delete);
                assert!(s.reset_pending);
            }
            _ => panic!("expected settings modal"),
        }
    }

    #[test]
    fn settings_dropdown_does_not_overlap_fields() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let mut app = test_app();
        app.open_settings();
        if let Some(Modal::Settings(st)) = app.modal.as_mut() {
            st.focus = S_LAYOUT;
        }
        app.select = Some(SelectState {
            field: S_LAYOUT,
            settings: true,
            options: vec![
                ("sidecar".to_string(), "侧边栏".to_string()),
                ("overlay".to_string(), "浮层".to_string()),
            ],
            current: 1,
            cursor: 1,
        });
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|f| {
                let area = f.area();
                draw_main(f, &mut app, area);
                draw_modal(f, &mut app, area);
            })
            .unwrap();
        let options: Vec<Rect> = app
            .hits
            .iter()
            .filter_map(|(rect, hit)| matches!(hit, HitAction::SelectOption(_)).then_some(*rect))
            .collect();
        assert_eq!(options.len(), 2, "dropdown options should be clickable");
        for opt in &options {
            for (rect, hit) in &app.hits {
                if matches!(hit, HitAction::SelectOption(_)) {
                    continue;
                }
                let overlaps = opt.x < rect.x + rect.width
                    && rect.x < opt.x + opt.width
                    && opt.y < rect.y + rect.height
                    && rect.y < opt.y + opt.height;
                assert!(!overlaps, "option overlaps {hit:?}");
            }
        }
    }

    #[test]
    fn delete_confirm_uses_english_punctuation() {
        let mut app = test_app();
        app.lang = "en-US";
        app.modal = Some(Modal::DeleteConfirm { focus: 0 });
        let text = render_text(&mut app, 100, 30);
        assert!(text.contains("Delete \""), "text: {text}");
        assert!(!text.contains('「'), "text: {text}");
    }

    #[test]
    fn help_lines_wrap_with_hanging_indent() {
        let wrapped = wrap_help_lines(
            "  key      a very long help description that wraps across lines",
            20,
        );
        assert!(wrapped.len() > 1, "wrapped: {wrapped:?}");
        for line in &wrapped {
            assert!(
                UnicodeWidthStr::width(line.as_str()) <= 20,
                "too wide: {line}"
            );
            assert!(line.starts_with("  "), "indent lost: {line}");
        }
    }

    #[test]
    fn row_keeps_name_readable_in_default_overlay() {
        let mut app = test_app();
        let dir = tempfile::tempdir().unwrap();
        let vars = vec![
            (
                "HOME".to_string(),
                dir.path().to_string_lossy().into_owned(),
            ),
            (
                "REX_SNIPPETS_DATA_DIR".to_string(),
                dir.path().join("data").to_string_lossy().into_owned(),
            ),
        ];
        app.paths = Paths::resolve(&vars);
        storage::update_snippets(&app.paths, |f| {
            f.snippets.push(Snippet::new(
                "my-snippet",
                "echo hi",
                vec!["demo".into(), "test".into()],
                "",
            ));
            Ok(())
        })
        .unwrap();
        app.refresh_data(None);
        let text = render_text(&mut app, 80, 24);
        assert!(text.contains("my-snippet"), "name truncated: {text}");
        assert!(!text.contains("my-snipp…"), "name truncated: {text}");
    }

    #[test]
    fn form_tags_hint_is_responsive() {
        let mut app = test_app();
        app.modal = Some(Modal::Form(FormState::new()));
        let wide = render_text(&mut app, 80, 30);
        assert!(wide.contains("(用 ; 或 , 分隔)"), "wide: {wide}");
        let narrow = render_text(&mut app, 50, 30);
        assert!(!narrow.contains("(用 ; 或 , 分隔)"), "narrow: {narrow}");
    }

    #[test]
    fn enter_in_command_field_inserts_newline() {
        let mut app = test_app();
        let mut form = FormState::new();
        form.focus = F_COMMAND;
        form.command = "echo one".into();
        let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        app.modal = Some(Modal::Form(form));
        let form = match app.modal.take() {
            Some(Modal::Form(f)) => f,
            _ => unreachable!(),
        };
        app.modal = handle_form_key(&mut app, form, key);
        match &app.modal {
            Some(Modal::Form(f)) => {
                assert_eq!(f.command, "echo one\n");
                assert_eq!(f.focus, F_COMMAND);
            }
            _ => panic!("expected form modal"),
        }
    }
    #[test]
    fn show_key_hints_toggle_hides_bottom_hint_and_hover() {
        let mut app = test_app();
        let text = render_text(&mut app, 100, 30);
        let prefix = "↑↓ 选择";
        assert!(text.contains(prefix), "text: {text}");
        app.open_settings();
        let mut state = match app.modal.clone().unwrap() {
            Modal::Settings(s) => s,
            _ => unreachable!(),
        };
        state.focus = S_HINTS;
        app.modal = handle_settings_key(&mut app, state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        if let Some(Modal::Settings(st)) = &mut app.modal {
            st.show_key_hints = false;
        }
        app.modal = None;
        app.settings.effective.show_key_hints = false;
        let text = render_text(&mut app, 100, 30);
        assert!(!text.contains(prefix), "text: {text}");
        assert!(
            app.hits
                .iter()
                .any(|(_, hit)| matches!(hit, HitAction::Button(Btn::Help))),
            "help icon should stay"
        );
    }

    #[test]
    fn modals_keep_a_blank_row_above_buttons() {
        for (name, modal) in [
            ("delete", Modal::DeleteConfirm { focus: 0 }),
            ("form", Modal::Form(FormState::new())),
        ] {
            let mut app = test_app();
            app.modal = Some(modal);
            let text = render_text(&mut app, 100, 34);
            let lines: Vec<&str> = text.lines().collect();
            let btn_idx = lines
                .iter()
                .rposition(|l| (l.contains("取消") && l.contains("保存")) || l.contains("取消 删除"))
                .unwrap_or_else(|| panic!("{name}: button row missing\n{text}"));
            let gap = lines[btn_idx - 1];
            let inner: String = gap
                .trim()
                .trim_matches(|c| c == '│' || c == '╭' || c == '╮')
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            assert!(inner.is_empty(), "{name}: row above buttons must be blank:\n{text}");
        }
        let mut app = test_app();
        app.open_settings();
        let text = render_text(&mut app, 100, 34);
        let lines: Vec<&str> = text.lines().collect();
        let btn_idx = lines
            .iter()
            .rposition(|l| l.contains("取消") && l.contains("保存"))
            .expect("settings button row");
        let gap: String = lines[btn_idx - 1]
            .trim()
            .trim_matches(|c| c == '│' || c == '╭' || c == '╮')
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(gap.is_empty(), "settings: row above buttons must be blank:\n{text}");
    }

    #[test]
    fn modal_buttons_sit_right_aligned_with_hint_left() {
        let mut app = test_app();
        app.modal = Some(Modal::DeleteConfirm { focus: 0 });
        let text = render_text(&mut app, 100, 30);
        let lines: Vec<&str> = text.lines().collect();
        let btn_line = lines
            .iter()
            .rposition(|l| l.contains("取消") || l.contains("Cancel"))
            .expect("button row");
        let row = lines[btn_line];
        assert!(row.contains("y/Enter 确认"), "row: {row}");
        let hint_x = row.find("y/Enter").unwrap();
        let cancel_x = row.find(if row.contains("取消") { "取消" } else { "Cancel" }).unwrap();
        assert!(hint_x < cancel_x, "hint must sit left of buttons: {row}");
        assert!(!text.contains("无法恢复"), "text: {text}");
    }

}
