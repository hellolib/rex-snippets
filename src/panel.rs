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
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/* ------------------------------------------------------------------ */
/* Bridge client                                                       */
/* ------------------------------------------------------------------ */

struct BridgeClient {
    socket: PathBuf,
    reader: Option<BufReader<UnixStream>>,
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
            match UnixStream::connect(&self.socket) {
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

    fn call(&mut self, method: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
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
                    return Ok(parsed.get("result").cloned().unwrap_or(serde_json::Value::Null));
                }
                let err = parsed
                    .get("error")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "bridge request failed".to_string());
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
    MessageOk,
    RowInsert,
    RowRun,
    RowEdit,
    RowDelete,
    HelpClose,
    SettingsHelp,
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
    dirty: bool,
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
            dirty: false,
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
            dirty: false,
        }
    }

    fn field_mut(&mut self) -> &mut String {
        match self.focus {
            F_NAME => &mut self.name,
            F_COMMAND => &mut self.command,
            F_TAGS => &mut self.tags,
            _ => &mut self.description,
        }
    }

    fn validate(&self) -> Result<(String, String, String), String> {
        let name = self.name.trim().to_string();
        let command = self.command.trim_end().to_string();
        if name.is_empty() {
            return Err("名称不能为空".to_string());
        }
        if command.trim().is_empty() {
            return Err("命令不能为空".to_string());
        }
        Ok((name, command, self.description.trim().to_string()))
    }
}

const S_OVERLAY_RATIO: usize = 0;
const S_LANGUAGE: usize = 1;
const S_CONFIRM: usize = 2;
const S_BTN_SAVE: usize = 3;
const S_BTN_RESET: usize = 4;
const S_BTN_CANCEL: usize = 5;
const S_FIELDS: usize = 6;

#[derive(Debug, Clone)]
struct SettingsState {
    overlay_ratio: String,
    language: String,
    confirm_delete: bool,
    focus: usize,
    error: Option<String>,
    show_help: bool,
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
#[allow(dead_code)]
enum Modal {
    Help {
        scroll: u16,
    },
    Message {
        title: String,
        message: String,
    },
    Error {
        title: String,
        message: String,
        back: Option<Box<Modal>>,
    },
    DeleteConfirm {
        focus: usize,
    },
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
            a.snippet.name.to_lowercase().cmp(&b.snippet.name.to_lowercase())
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

    fn bump_uses(&mut self, id: &str) {
        let id = id.to_string();
        let _ = storage::update_snippets(&self.paths, |file| {
            if let Some(s) = file.snippets.iter_mut().find(|s| s.id == id) {
                s.uses = s.uses.saturating_add(1);
            }
            Ok(())
        });
    }

    fn insert_selected(&mut self) {
        let Some(snippet) = self.selected_snippet_cloned() else {
            return;
        };
        let params = serde_json::json!({ "command": snippet.command });
        match self.bridge.call("insert", params) {
            Ok(_) => {
                self.bump_uses(&snippet.id);
                self.quit = true;
            }
            Err(e) => self.toast(
                ToastLevel::Error,
                format!("{}: {e}", tr(self, "插入失败", "Insert failed")),
            ),
        }
    }

    fn run_selected(&mut self) {
        let Some(snippet) = self.selected_snippet_cloned() else {
            return;
        };
        let params = serde_json::json!({ "command": snippet.command });
        match self.bridge.call("run", params) {
            Ok(_) => {
                self.bump_uses(&snippet.id);
                self.quit = true;
            }
            Err(e) => self.toast(
                ToastLevel::Error,
                format!("{}: {e}", tr(self, "运行失败", "Run failed")),
            ),
        }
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
            overlay_ratio: format!("{:.2}", eff.overlay_ratio),
            language: eff.language.clone(),
            confirm_delete: eff.confirm_delete,
            focus: S_OVERLAY_RATIO,
            error: None,
            show_help: false,
        }
    }

    fn open_settings(&mut self) {
        let state = self.settings_state_from();
        self.modal = Some(Modal::Settings(state));
    }

    fn save_settings(&mut self, state: SettingsState) {
        let overlay_ratio = match state.overlay_ratio.trim().parse::<f64>() {
            Ok(v) if (0.05..=0.90).contains(&v) => v,
            _ => {
                let mut next = state;
                next.error = Some("浮层比例需在 0.05 - 0.90 之间".to_string());
                self.modal = Some(Modal::Settings(next));
                return;
            }
        };
        let eff = EffectiveSettings {
            overlay_ratio,
            language: state.language.clone(),
            confirm_delete: state.confirm_delete,
        };
        let old = self.effective().clone();
        let ratio_changed = (old.overlay_ratio - eff.overlay_ratio).abs() > f64::EPSILON;
        match settings::save_effective(&self.paths, &eff) {
            Ok(()) => {
                self.settings.effective = eff.clone();
                self.lang = settings::resolved_language(&self.settings.effective.language);
                self.modal = None;
                if ratio_changed {
                    let params = serde_json::json!({ "overlay_ratio": eff.overlay_ratio });
                    match self.bridge.call("switch_layout", params) {
                        Ok(_) => {
                            self.quit = true;
                        }
                        Err(e) => {
                            let _ = settings::save_effective(&self.paths, &old);
                            self.settings.effective = old;
                            self.toast(
                                ToastLevel::Error,
                                format!("{}: {e}", tr(self, "重建面板失败", "Panel rebuild failed")),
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
            KeyCode::Char('c') if ctrl => app.quit = true,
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
        KeyCode::Char('c') if ctrl => app.quit = true,
        KeyCode::Char('r') if ctrl => app.run_selected(),
        KeyCode::Char('s') if ctrl => app.open_settings(),
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Esc => {
            if app.search.is_empty() {
                app.quit = true;
            } else {
                app.search.clear();
                app.refresh_data(None);
            }
        }
        KeyCode::Char('?') => app.modal = Some(Modal::Help { scroll: 0 }),
        KeyCode::Up | KeyCode::Char('k') => app.move_selection(false),
        KeyCode::Down | KeyCode::Char('j') => app.move_selection(true),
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
) -> Option<(Vec<(String, String)>, usize)> {
    match field {
        S_LANGUAGE => {
            let options = vec![
                ("auto".to_string(), "跟随系统 Auto".to_string()),
                ("zh-CN".to_string(), "中文".to_string()),
                ("en-US".to_string(), "English".to_string()),
            ];
            let current = options
                .iter()
                .position(|(v, _)| v == &state.language)
                .unwrap_or(0);
            Some((options, current))
        }
        S_CONFIRM => {
            let options = vec![
                ("off".to_string(), "关 Off".to_string()),
                ("on".to_string(), "开 On".to_string()),
            ];
            let current = if state.confirm_delete { 1 } else { 0 };
            Some((options, current))
        }
        _ => None,
    }
}

fn settings_select_value_label(state: &SettingsState, field: usize) -> Option<String> {
    let (options, current) = settings_select_options(state, field)?;
    options.get(current).map(|(_, label)| label.clone())
}

fn settings_apply_select(state: &mut SettingsState, field: usize, value: &str) {
    match field {
        S_LANGUAGE => state.language = value.to_string(),
        S_CONFIRM => state.confirm_delete = value == "on",
        _ => {}
    }
}

fn open_select_field(app: &mut App, modal: Modal, field: usize) -> Option<Modal> {
    match modal {
        Modal::Settings(state) => {
            let (options, current) = match settings_select_options(&state, field) {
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
            app.quit = true;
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
                form.dirty = true;
            } else if form.focus + 1 == FORM_FIELDS {
                app.save_form(form);
                return app.modal.clone();
            } else {
                form.focus += 1;
            }
        }
        KeyCode::Backspace => {
            form.field_mut().pop();
            form.dirty = true;
            form.error = None;
        }
        _ => {
            if let Some(c) = is_plain_char(&key) {
                form.field_mut().push(c);
                form.dirty = true;
                form.error = None;
            }
        }
    }
    Some(Modal::Form(form))
}

fn handle_settings_key(app: &mut App, mut state: SettingsState, key: KeyEvent) -> Option<Modal> {
    if state.show_help {
        if matches!(
            key.code,
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Char('q')
        ) {
            state.show_help = false;
        }
        return Some(Modal::Settings(state));
    }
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
            app.quit = true;
            return Some(Modal::Settings(state));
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
            if state.focus != S_OVERLAY_RATIO {
                app.select = open_settings_select(&state, state.focus);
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
                    let mut next = app.settings_state_from();
                    next.focus = state.focus;
                    Some(Modal::Settings(next))
                }
                S_BTN_CANCEL => None,
                S_LANGUAGE | S_CONFIRM => {
                    app.select = open_settings_select(&state, state.focus);
                    Some(Modal::Settings(state))
                }
                _ => {
                    settings_move_focus(&mut state, 1);
                    Some(Modal::Settings(state))
                }
            };
        }
        KeyCode::Char(c) if state.focus == S_OVERLAY_RATIO => {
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
        S_OVERLAY_RATIO => Some(&mut state.overlay_ratio),
        _ => None,
    }
}

fn open_settings_select(state: &SettingsState, field: usize) -> Option<SelectState> {
    let (options, current) = settings_select_options(state, field)?;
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
                app.quit = true;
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
        Modal::Message { .. } => {
            if ctrl && key.code == KeyCode::Char('c') {
                app.quit = true;
            }
            None
        }
        Modal::Error { back, .. } => {
            if ctrl && key.code == KeyCode::Char('c') {
                app.quit = true;
                None
            } else {
                back.map(|b| *b)
            }
        }
        Modal::DeleteConfirm { focus } => match key.code {
            KeyCode::Char('c') if ctrl => {
                app.quit = true;
                Some(Modal::DeleteConfirm { focus })
            }
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => None,
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                app.delete_selected();
                app.modal.clone()
            }
            KeyCode::Tab | KeyCode::Left | KeyCode::Right | KeyCode::Char('h') | KeyCode::Char('l') => {
                Some(Modal::DeleteConfirm { focus: 1 - focus })
            }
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
        (Modal::Message { .. }, Btn::MessageOk) => None,
        (Modal::Error { back, .. }, Btn::MessageOk) => back.map(|b| *b),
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
            let mut next = app.settings_state_from();
            next.focus = state.focus;
            Some(Modal::Settings(next))
        }
        (Modal::Settings(mut state), Btn::SettingsHelp) => {
            state.show_help = !state.show_help;
            Some(Modal::Settings(state))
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
                                    app.select = open_settings_select(&state, idx);
                                }
                                Some(Modal::Settings(state))
                            }
                            other => Some(other),
                        }
                    }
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
                HitAction::SelectField(_) | HitAction::SelectOption(_) | HitAction::Field(_) => {}
                HitAction::Button(btn) => match btn {
                    Btn::New => app.open_form_new(),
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
                    Btn::RowInsert => app.insert_selected(),
                    Btn::RowRun => app.run_selected(),
                    Btn::RowEdit => app.open_form_edit(),
                    Btn::RowDelete => app.open_delete_confirm(),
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
        c >= rect.x && c < rect.x.saturating_add(rect.width) && r >= rect.y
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
    Line::from(Span::styled(title.to_string(), theme::secondary()))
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

fn draw_button_flow(
    f: &mut Frame,
    app: &mut App,
    inner: Rect,
    y_start: u16,
    y_limit: u16,
    buttons: &[(Btn, String, bool, bool)],
) {
    let mut x = if button_rows_needed(inner.width, buttons) <= 1 {
        inner.x + inner.width.saturating_sub(buttons_row_width(buttons))
    } else {
        inner.x
    };
    let mut y = y_start;
    for (btn, label, focused, disabled) in buttons {
        if y >= y_limit {
            break;
        }
        let need_w = UnicodeWidthStr::width(label.as_str()) as u16;
        if x > inner.x && x + need_w > inner.x + inner.width {
            x = inner.x;
            y += 1;
            if y >= y_limit {
                break;
            }
        }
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
        if next_x > inner.x + inner.width && next_x == x {
            x = inner.x;
            y += 1;
            continue;
        }
        x = next_x;
    }
}

/* ------------------------------------------------------------------ */
/* Drawing: main screen                                                */
/* ------------------------------------------------------------------ */

const MODAL_WIDTH_PERCENT: u16 = 66;
const HEADER_LABEL_MIN_WIDTH: u16 = 72;
const HEADER_CONTROL_MIN_WIDTH: u16 = 18;
const HELP_WHEEL_STEP: u16 = 3;

fn draw_search_control(
    f: &mut Frame,
    app: &mut App,
    mut x: u16,
    y: u16,
    max_x: u16,
    show_label: bool,
) -> u16 {
    if x >= max_x {
        return x;
    }
    let icon = icons().get(Icon::Search);
    if !app.search_mode && app.search.is_empty() {
        let text = if show_label {
            format!("{icon} {}  ", tr(app, "搜索", "Search"))
        } else {
            format!("{icon}  ")
        };
        let w = (UnicodeWidthStr::width(text.as_str()) as u16).min(max_x - x);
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
    let clear_w = 3u16.min(max_x.saturating_sub(x));
    let text_max = max_x.saturating_sub(x + clear_w);
    if text_max == 0 {
        return x;
    }
    let needle = if app.search.is_empty() {
        tr(app, "搜索…", "Search…").to_string()
    } else {
        app.search.clone()
    };
    let chip = format!("{icon} {needle}");
    let shown = truncate_width(&chip, text_max as usize);
    let w = (UnicodeWidthStr::width(shown.as_str()) as u16).min(text_max);
    if w > 0 {
        let rect = Rect::new(x, y, w, 1);
        let style = if app.search.is_empty() {
            theme::muted()
        } else {
            theme::active_filter()
        };
        f.render_widget(Paragraph::new(shown).style(style), rect);
        app.hits.push((rect, HitAction::Button(Btn::Search)));
        x += w;
    }
    if clear_w > 0 {
        let rect = Rect::new(x, y, clear_w, 1);
        let hovered = rect_hovered(app, rect);
        f.render_widget(
            Paragraph::new(format!(" {} ", icons().get(Icon::Close))).style(if hovered {
                theme::accent()
            } else {
                theme::secondary()
            }),
            rect,
        );
        app.hits.push((rect, HitAction::Button(Btn::SearchClear)));
        x += clear_w;
    }
    x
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
    let bottom_h = (1 + u16::from(toast_active)).min(inner.height.saturating_sub(top_h));

    // ---- Header row ----
    if top_h > 0 {
        let y = inner.y;
        let show_labels = !app.search_mode && inner.width >= HEADER_LABEL_MIN_WIDTH;
        let right = inner.x + inner.width;
        let mut x = inner.x.saturating_add(1);

        // New
        if inner.width >= HEADER_CONTROL_MIN_WIDTH && !app.search_mode {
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
        // Settings
        let settings_text = if show_labels {
            format!("{} {}  ", icons().get(Icon::Settings), tr(app, "设置", "Settings"))
        } else {
            format!("{}  ", icons().get(Icon::Settings))
        };
        let settings_w = (UnicodeWidthStr::width(settings_text.as_str()) as u16).min(right - x);
        if inner.width >= HEADER_CONTROL_MIN_WIDTH && settings_w > 0 && !app.search_mode {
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

    // ---- Content ----
    let content_top = inner.y + top_h;
    let bottom_y = inner.y + inner.height - bottom_h;
    if bottom_y > content_top {
        let raw = Rect::new(
            inner.x,
            content_top,
            inner.width,
            bottom_y - content_top,
        );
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
        if inner.width < 64 {
            let scrollbar_x = inner.x + inner.width.saturating_sub(1);
            draw_list(f, app, content, inner.width, Some(scrollbar_x));
        } else {
            let detail_w = ((content.width as u32 * 48 / 100) as u16)
                .clamp(28, 42)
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
            Btn::Settings => tr(app, "设置", "Settings"),
            Btn::Search => tr(app, "搜索", "Search"),
            Btn::SearchClear => tr(app, "清除搜索", "Clear search"),
            Btn::Help => tr(app, "帮助", "Help"),
            Btn::RowInsert => tr(app, "插入到输入框", "Insert at prompt"),
            Btn::RowRun => tr(app, "立即运行", "Run now"),
            Btn::RowEdit => tr(app, "编辑", "Edit"),
            Btn::RowDelete => tr(app, "删除", "Delete"),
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
    if hint_w == 0 {
        return;
    }
    let base = tr(
        app,
        "↑↓ 选择 · Enter 插入 · Ctrl+R 运行 · / 搜索 · n 新建 · d 删除 · s 设置",
        "↑↓ select · Enter insert · Ctrl+R run · / search · n new · d delete · s settings",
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
    let mut spans: Vec<Span> = Vec::new();
    let mut actions: Vec<(usize, usize, RowAction)> = Vec::new();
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

    let has_usage = row.snippet.uses > 0;
    let usage = format!("{}", row.snippet.uses);
    let right_w = if has_usage {
        UnicodeWidthStr::width(usage.as_str()) + 1
    } else {
        0
    };
    let show_actions = hovered && panel_width >= 40;
    let action_w = if show_actions { 7 } else { 0 };
    let name_max = width
        .saturating_sub(used + right_w + action_w + 1)
        .max(4);
    let name = pad_display(&row.snippet.name, name_max);
    let name_w = UnicodeWidthStr::width(name.as_str());
    spans.push(Span::styled(
        name,
        if selected {
            theme::selected()
        } else if hovered {
            theme::hovered()
        } else {
            theme::text()
        },
    ));
    used += name_w;

    // Tags and command preview, dimmed, in the remaining space.
    let mut meta = String::new();
    if !row.snippet.tags.is_empty() {
        meta.push_str(&row.snippet.tags.join(","));
        meta.push_str("  ");
    }
    meta.push_str(&row.snippet.command.replace('\n', " ⏎ "));
    let meta_max = width.saturating_sub(used + action_w + 2);
    if meta_max > 3 {
        let shown = truncate_width(&meta, meta_max);
        let meta_w = UnicodeWidthStr::width(shown.as_str());
        spans.push(Span::styled(" ", theme::muted()));
        spans.push(Span::styled(shown, theme::muted()));
        used += 1 + meta_w;
    }

    if show_actions {
        let pad = width.saturating_sub(used + 7);
        if pad > 0 {
            spans.push(Span::styled(" ".repeat(pad), theme::text()));
            used += pad;
        }
        let insert_x = used;
        spans.push(Span::styled(
            icons.get(Icon::Insert).to_string(),
            theme::accent(),
        ));
        spans.push(Span::styled(" ", theme::muted()));
        let run_x = used + 2;
        spans.push(Span::styled(
            icons.get(Icon::Run).to_string(),
            theme::accent(),
        ));
        spans.push(Span::styled(" ", theme::muted()));
        let edit_x = used + 4;
        spans.push(Span::styled(
            icons.get(Icon::Edit).to_string(),
            theme::accent(),
        ));
        spans.push(Span::styled(" ", theme::muted()));
        let del_x = used + 6;
        spans.push(Span::styled(
            icons.get(Icon::Delete).to_string(),
            theme::accent(),
        ));
        actions.push((insert_x, 1, RowAction::Insert));
        actions.push((run_x, 1, RowAction::Run));
        actions.push((edit_x, 1, RowAction::Edit));
        actions.push((del_x, 1, RowAction::Delete));
    } else if has_usage {
        let pad = width.saturating_sub(used + right_w);
        if pad > 0 {
            spans.push(Span::styled(" ".repeat(pad), theme::text()));
        }
        spans.push(Span::styled(format!(" {usage}"), theme::muted()));
    }
    (Line::from(spans), actions)
}

fn draw_list(f: &mut Frame, app: &mut App, area: Rect, panel_width: u16, scrollbar_x: Option<u16>) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    if app.rows.is_empty() {
        let msg = if app.search.is_empty() {
            tr(
                app,
                "还没有 Snippet。按 n 或点上方的 + 新建第一条。",
                "No snippets yet. Press n or click + to add one.",
            )
            .to_string()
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
        let (line, actions) =
            row_line(app, row, selected, hovered, rect.width as usize, panel_width);
        f.render_widget(Paragraph::new(Text::from(vec![line])), rect);
        for (offset, len, action) in actions {
            let ax = rect.x.saturating_add(offset as u16);
            let aw = (len as u16)
                .min(rect.x.saturating_add(rect.width).saturating_sub(ax));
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
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(vec![
        Span::styled(format!("{} ", icons.get(Icon::SnippetActive)), theme::accent()),
        Span::styled(truncate_width(&snippet.name, width.saturating_sub(2)), theme::title()),
    ]));
    let mut meta: Vec<Span> = Vec::new();
    if !snippet.tags.is_empty() {
        meta.push(Span::styled(
            format!("{} ", icons.get(Icon::Clock)),
            theme::muted(),
        ));
        meta.push(Span::styled(snippet.tags.join(", "), theme::secondary()));
        meta.push(Span::styled("  ", theme::muted()));
    }
    meta.push(Span::styled(
        format!("{}×", snippet.uses),
        theme::muted(),
    ));
    if !meta.is_empty() {
        lines.push(Line::from(meta));
    }
    if !snippet.updated_at.is_empty() {
        lines.push(Line::from(Span::styled(
            format!("{} {}", tr(app, "更新", "Updated"), &snippet.updated_at.chars().take(10).collect::<String>()),
            theme::muted(),
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        tr(app, "命令", "Command").to_string(),
        theme::muted(),
    )));
    for part in wrap_width(&snippet.command, width.saturating_sub(2).max(4)) {
        lines.push(Line::from(Span::styled(format!("  {part}"), theme::text())));
    }
    if !snippet.description.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            tr(app, "说明", "Notes").to_string(),
            theme::muted(),
        )));
        for part in wrap_width(&snippet.description, width.saturating_sub(2).max(4)) {
            lines.push(Line::from(Span::styled(format!("  {part}"), theme::secondary())));
        }
    }
    lines
}

fn draw_detail(f: &mut Frame, app: &mut App, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let Some(snippet) = app.selected_snippet_cloned() else {
        f.render_widget(
            Paragraph::new(tr(app, "选择一条 Snippet 查看详情", "Select a snippet").to_string())
                .style(theme::muted()),
            area,
        );
        return;
    };
    let inner = if area.width > 4 {
        Rect::new(area.x + 2, area.y, area.width - 4, area.height)
    } else {
        area
    };
    let lines = detail_lines(app, &snippet, inner.width as usize);
    let action_rows = 2u16;
    let body_h = inner.height.saturating_sub(action_rows);
    if body_h > 0 {
        f.render_widget(
            Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false }),
            Rect::new(inner.x, inner.y, inner.width, body_h),
        );
    }
    if inner.height >= action_rows {
        let y = inner.y + inner.height - action_rows;
        draw_button_flow(
            f,
            app,
            inner,
            y,
            inner.y + inner.height,
            &[
                (Btn::RowInsert, tr(app, "插入", "Insert").to_string(), false, false),
                (Btn::RowRun, tr(app, "运行", "Run").to_string(), false, false),
                (Btn::RowEdit, tr(app, "编辑", "Edit").to_string(), false, false),
                (
                    Btn::RowDelete,
                    tr(app, "删除", "Delete").to_string(),
                    false,
                    false,
                ),
            ],
        );
    }
}

/* ------------------------------------------------------------------ */
/* Drawing: modals                                                     */
/* ------------------------------------------------------------------ */

fn input_spans(
    value: &str,
    max_w: usize,
    focused: bool,
    cursor_visible: bool,
) -> Vec<Span<'static>> {
    // Same shape as rex-ssh: `[ text ▏ ]`. The cursor cell is reserved while
    // focused so the closing bracket stays put while the cursor blinks.
    let reserve_cursor = focused && max_w > 4;
    let text_max = max_w.saturating_sub(4 + usize::from(reserve_cursor));
    let shown = truncate_width(value, text_max);
    let mut spans = vec![Span::styled("[ ", theme::border())];
    spans.push(Span::styled(
        shown,
        if focused {
            theme::form_focus()
        } else {
            theme::text()
        },
    ));
    if reserve_cursor {
        let cursor = if cursor_visible {
            icons().get(Icon::Cursor)
        } else {
            " "
        };
        spans.push(Span::styled(cursor, theme::accent()));
    }
    spans.push(Span::styled(" ]", theme::border()));
    spans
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
    f.render_widget(Paragraph::new(truncate_width(&text, w as usize)).style(style), rect);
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
        app.hits.push((rect, HitAction::SelectOption(i)));
    }
}

fn draw_modal(f: &mut Frame, app: &mut App, full_area: Rect) {
    // Modal hits must win over list hits; draw first, then prepend.
    let base_len = app.hits.len();
    app.hits.clear();
    let modal = app.modal.clone();
    match modal {
        None => {}
        Some(Modal::Help { scroll }) => draw_help_modal(f, app, full_area, scroll),
        Some(Modal::Message { title, message }) => {
            draw_message_modal(f, app, full_area, &title, &message)
        }
        Some(Modal::Error {
            title,
            message,
            back,
        }) => draw_error_modal(f, app, full_area, &title, &message, back),
        Some(Modal::DeleteConfirm { focus }) => draw_delete_modal(f, app, full_area, focus),
        Some(Modal::Form(form)) => draw_form_modal(f, app, full_area, &form),
        Some(Modal::Settings(state)) => draw_settings_modal(f, app, full_area, &state),
    }
    if let Some(sel) = app.select.clone() {
        if let Some(anchor) = app
            .hits
            .iter()
            .find(|(_, hit)| matches!(hit, HitAction::SelectField(f) if *f == sel.field))
            .map(|(rect, _)| *rect)
        {
            draw_select_dropdown(f, app, anchor, &sel);
        }
    }
    let modal_hits = std::mem::take(&mut app.hits);
    app.hits = modal_hits;
    let _ = base_len;
}

fn draw_help_modal(f: &mut Frame, app: &mut App, full_area: Rect, scroll: u16) {
    let rows = (full_area.height.saturating_sub(4)).max(10);
    let area = centered_rect_rows(MODAL_WIDTH_PERCENT, rows, full_area);
    f.render_widget(Clear, area);
    let (block, inner) = modal_block("Help", area);
    f.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let body_h = inner.height.saturating_sub(1);
    let body = tr(
        app,
        "列表\n  ↑↓ / j k        选择（鼠标点击、滚轮也可）\n  双击条目         插入到输入框\n  Enter / 插入     把命令写入聚焦终端（不回车）\n  Ctrl+R / 运行    写入并回车执行\n  /                搜索（Esc 清空）\n  n / +            新建 Snippet\n  e / ✎            编辑选中的 Snippet\n  d / ×            删除选中的 Snippet（二次确认）\n  s / ⚙            设置\n  ? / i            本帮助\n  q / Esc / ✕      关闭面板\n\n编辑表单\n  Tab / ↑↓ / 点击  切换字段\n  Enter            下一字段（命令字段换行）\n  Ctrl+S / 保存    保存\n  Esc / 取消       取消\n\n设置\n  Tab / ↑↓         切换字段\n  Enter / 空格     打开下拉选项\n  ← / →            开关项切换\n  Ctrl+S / 保存    保存设置\n  Ctrl+R / 重置    恢复默认值\n  Esc / 取消       关闭",
        "List\n  ↑↓ / j k        select (mouse click and wheel work too)\n  double click    insert at prompt\n  Enter / Insert  type the command into the focused terminal\n  Ctrl+R / Run    type it and press Enter\n  /               search (Esc clears)\n  n / +           new snippet\n  e / ✎           edit the selected snippet\n  d / ×           delete it (with confirmation)\n  s / ⚙           settings\n  ? / i           this help\n  q / Esc / ✕     close the panel\n\nForm\n  Tab / ↑↓ / click  move between fields\n  Enter             next field (newline in the command)\n  Ctrl+S / Save     save\n  Esc / Cancel      cancel\n\nSettings\n  Tab / ↑↓          move between fields\n  Enter / space     open the dropdown\n  ← / →             flip a toggle\n  Ctrl+S / Save     save settings\n  Ctrl+R / Reset    restore defaults\n  Esc / Cancel      close",
    )
    .to_string();
    let lines: Vec<&str> = body.lines().skip(scroll as usize).collect();
    let text: Vec<Line> = lines
        .iter()
        .take(body_h as usize)
        .map(|l| Line::from(Span::styled(l.to_string(), theme::text())))
        .collect();
    f.render_widget(
        Paragraph::new(Text::from(text)),
        Rect::new(inner.x, inner.y, inner.width, body_h),
    );
    let y = inner.y + inner.height - 1;
    draw_button_flow(
        f,
        app,
        inner,
        y,
        inner.y + inner.height,
        &[(Btn::HelpClose, tr(app, "关闭", "Close").to_string(), true, false)],
    );
    // Clicking anywhere dismisses the Help dialog.
    app.hits.push((full_area, HitAction::Button(Btn::HelpClose)));
}

fn draw_message_modal(f: &mut Frame, app: &mut App, full_area: Rect, title: &str, message: &str) {
    let text_w = ((full_area.width as u32 * MODAL_WIDTH_PERCENT as u32) / 100)
        .saturating_sub(6)
        .max(8) as usize;
    let rows = wrapped_line_count(message, text_w) + 3;
    let area = centered_rect_rows(MODAL_WIDTH_PERCENT, rows, full_area);
    f.render_widget(Clear, area);
    let (block, inner) = modal_block(title, area);
    f.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let msg_h = inner.height.saturating_sub(1);
    if msg_h > 0 {
        f.render_widget(
            Paragraph::new(wrapped_text(message, inner.width as usize)),
            Rect::new(inner.x, inner.y, inner.width, msg_h),
        );
    }
    let y = inner.y + inner.height.saturating_sub(1);
    draw_button_flow(
        f,
        app,
        inner,
        y,
        inner.y + inner.height,
        &[(Btn::MessageOk, tr(app, "好的", "OK").to_string(), true, false)],
    );
}

fn draw_error_modal(
    f: &mut Frame,
    app: &mut App,
    full_area: Rect,
    title: &str,
    message: &str,
    _back: Option<Box<Modal>>,
) {
    let text_w = ((full_area.width as u32 * MODAL_WIDTH_PERCENT as u32) / 100)
        .saturating_sub(6)
        .max(8) as usize;
    let rows = wrapped_line_count(message, text_w) + 3;
    let area = centered_rect_rows(MODAL_WIDTH_PERCENT, rows, full_area);
    f.render_widget(Clear, area);
    let (block, inner) = modal_block(title, area);
    f.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let msg_h = inner.height.saturating_sub(1);
    if msg_h > 0 {
        f.render_widget(
            Paragraph::new(wrapped_text(message, inner.width as usize)).style(theme::error()),
            Rect::new(inner.x, inner.y, inner.width, msg_h),
        );
    }
    let y = inner.y + inner.height.saturating_sub(1);
    draw_button_flow(
        f,
        app,
        inner,
        y,
        inner.y + inner.height,
        &[(Btn::MessageOk, tr(app, "好的", "OK").to_string(), true, false)],
    );
}

fn draw_delete_modal(f: &mut Frame, app: &mut App, full_area: Rect, focus: usize) {
    let name = app
        .selected_snippet()
        .map(|s| s.name.clone())
        .unwrap_or_default();
    let message = format!(
        "{}「{}」？\n\n{}",
        tr(app, "删除", "Delete"),
        truncate_width(&name, 40),
        tr(
            app,
            "删除后无法恢复。y 确认，n/Esc 取消。",
            "This cannot be undone. y confirms, n/Esc cancels."
        )
    );
    let rows = wrapped_line_count(&message, 50) + 3;
    let area = centered_rect_rows(MODAL_WIDTH_PERCENT, rows, full_area);
    f.render_widget(Clear, area);
    let (block, inner) = modal_block(tr(app, "删除确认", "Delete"), area);
    f.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let msg_h = inner.height.saturating_sub(1);
    if msg_h > 0 {
        f.render_widget(
            Paragraph::new(wrapped_text(&message, inner.width as usize)),
            Rect::new(inner.x, inner.y, inner.width, msg_h),
        );
    }
    let y = inner.y + inner.height - 1;
    draw_button_flow(
        f,
        app,
        inner,
        y,
        inner.y + inner.height,
        &[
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
        ],
    );
}

fn draw_form_modal(f: &mut Frame, app: &mut App, full_area: Rect, form: &FormState) {
    let rows = 16 + u16::from(form.error.is_some());
    let area = centered_rect_rows(MODAL_WIDTH_PERCENT, rows, full_area);
    f.render_widget(Clear, area);
    let title = if form.id.is_some() {
        tr(app, "编辑 Snippet", "Edit snippet")
    } else {
        tr(app, "新建 Snippet", "New snippet")
    };
    let (block, inner) = modal_block(title, area);
    f.render_widget(block, area);
    if inner.height < 8 || inner.width < 24 {
        return;
    }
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
    let btn_rows = button_rows_needed(inner.width, &buttons);
    let status_h = u16::from(form.error.is_some());
    let field_rows = inner.height.saturating_sub(btn_rows + status_h);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut field_y: Vec<(usize, u16)> = Vec::new();
    let icons = icons();
    let label = |name: &str, focused: bool| -> Span<'static> {
        Span::styled(
            format!(
                "{}{}",
                if focused {
                    format!("{} ", icons.get(Icon::Selected))
                } else {
                    "  ".to_string()
                },
                name
            ),
            if focused {
                theme::form_focus()
            } else {
                theme::secondary()
            },
        )
    };
    let field_line = |name: &str, value: &str, focused: bool, width: usize| -> Line<'static> {
        let mut spans = vec![label(name, focused), Span::styled("  ", theme::text())];
        let avail = width.saturating_sub(
            UnicodeWidthStr::width(name) + 4,
        );
        spans.extend(input_spans(value, avail, focused, app.search_cursor_visible));
        Line::from(spans)
    };
    let width = inner.width as usize;
    field_y.push((F_NAME, lines.len() as u16));
    lines.push(field_line(tr(app, "名称", "Name"), &form.name, form.focus == F_NAME, width));
    field_y.push((F_TAGS, lines.len() as u16));
    lines.push(field_line(tr(app, "标签", "Tags"), &form.tags, form.focus == F_TAGS, width));
    let mut cmd_spans = vec![label(tr(app, "命令", "Command"), form.focus == F_COMMAND)];
    lines.push(Line::from(cmd_spans.clone()));
    field_y.push((F_COMMAND, (lines.len() - 1) as u16));
    cmd_spans.clear();
    let cmd_avail = width.saturating_sub(4).max(4);
    for (i, part) in wrap_width(&form.command, cmd_avail).iter().enumerate() {
        let focused = form.focus == F_COMMAND;
        let mut spans = vec![Span::styled("    ", theme::text())];
        spans.push(Span::styled(
            part.clone(),
            if focused { theme::accent() } else { theme::text() },
        ));
        if focused && i + 1 == wrap_width(&form.command, cmd_avail).len() {
            spans.push(Span::styled(
                icons.get(Icon::Cursor).to_string(),
                theme::form_focus(),
            ));
        }
        lines.push(Line::from(spans));
    }
    field_y.push((F_DESC, lines.len() as u16));
    lines.push(field_line(
        tr(app, "说明", "Notes"),
        &form.description,
        form.focus == F_DESC,
        width,
    ));
    let shown = lines.into_iter().take(field_rows as usize).collect::<Vec<_>>();
    f.render_widget(
        Paragraph::new(Text::from(shown)),
        Rect::new(inner.x, inner.y, inner.width, field_rows),
    );
    for (idx, row) in &field_y {
        if *row < field_rows {
            app.hits.push((
                Rect::new(inner.x, inner.y + *row, inner.width, 1),
                HitAction::Field(usize::MAX - *idx),
            ));
        }
    }
    let btn_y = inner.y + inner.height.saturating_sub(btn_rows);
    if let Some(error) = &form.error {
        let y = btn_y.saturating_sub(1).max(inner.y);
        f.render_widget(
            Paragraph::new(truncate_width(error, inner.width as usize)).style(theme::error()),
            Rect::new(inner.x, y, inner.width, 1),
        );
    }
    draw_button_flow(f, app, inner, btn_y, inner.y + inner.height, &buttons);
}

fn settings_visible_items(_state: &SettingsState) -> Vec<usize> {
    vec![
        S_OVERLAY_RATIO,
        S_LANGUAGE,
        S_CONFIRM,
        S_BTN_SAVE,
        S_BTN_RESET,
        S_BTN_CANCEL,
    ]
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
        S_LANGUAGE => {
            state.language = match state.language.as_str() {
                "auto" => "zh-CN",
                "zh-CN" => "en-US",
                _ => "auto",
            }
            .to_string();
        }
        S_CONFIRM => state.confirm_delete = !state.confirm_delete,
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
        S_OVERLAY_RATIO,
        tr(app, "悬浮窗比例（0.05–0.90）", "Overlay ratio (0.05–0.90)").to_string(),
        state.overlay_ratio.clone(),
    )];
    fields.push((
        S_LANGUAGE,
        tr(app, "语言", "Language").to_string(),
        settings_select_value_label(state, S_LANGUAGE).unwrap_or_default(),
    ));
    fields.push((
        S_CONFIRM,
        tr(app, "删除前确认", "Confirm deletes").to_string(),
        on_off(state.confirm_delete).to_string(),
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
    let desired_rows = fields.len() as u16 + 2 + 4 + btn_rows + u16::from(state.error.is_some());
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
    let icons = icons();
    for (idx, display_name, shown) in fields {
        if idx == S_OVERLAY_RATIO {
            lines.push(section_line(tr(app, "外观", "Appearance"), inner.width as usize));
        }
        if idx == S_LANGUAGE {
            lines.push(section_line(tr(app, "行为", "Behavior"), inner.width as usize));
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
        let is_select = idx == S_LANGUAGE || idx == S_CONFIRM;
        if is_select {
            spans.push(Span::styled(" ".repeat(value_w), theme::text()));
            select_rows.push((idx, lines.len() as u16, shown));
        } else {
            let box_spans = input_spans(&shown, value_w, focused, app.search_cursor_visible);
            let used = spans_width(&box_spans);
            spans.extend(box_spans);
            if used < value_w {
                spans.push(Span::styled(" ".repeat(value_w - used), theme::text()));
            }
        }
        lines.push(Line::from(spans));
    }
    let fields_h = inner.height.saturating_sub(btn_rows + 1);
    if state.show_help {
        let help_body = tr(
            app,
            "悬浮窗比例  面板宽度/高度占窗口的比例，范围 0.05-0.90，居中显示。面板始终是悬浮窗。\n\n语言  界面语言：自动 | 简体中文 | English。\n\n删除前确认  删除 Snippet 前是否弹出确认。\n\n保存  写入 settings.json，优先于 setup 参数。\n\n重置  恢复默认设置，保存后生效。",
            "Overlay ratio  the panel's width/height share of the window, range 0.05-0.90, centered. The panel is always a floating overlay.\n\nLanguage  UI language: auto | Chinese | English.\n\nConfirm deletes  ask before deleting a snippet.\n\nSave  writes settings.json, which overrides setup{}.\n\nReset  restores defaults, applied when you save.",
        );
        let help_area = Rect::new(inner.x, inner.y, inner.width, fields_h);
        f.render_widget(
            Paragraph::new(help_body).style(theme::text()).wrap(Wrap { trim: false }),
            help_area,
        );
    } else {
        f.render_widget(
            Paragraph::new(Text::from(lines)),
            Rect::new(inner.x, inner.y, inner.width, fields_h),
        );
    }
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
        draw_select_box(
            f,
            app,
            inner.x + name_w as u16 + 3,
            y,
            inner.x + inner.width,
            label,
            *idx,
            open,
        );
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
        let y = btn_y.saturating_sub(1).max(inner.y);
        f.render_widget(
            Paragraph::new(truncate_width(err, inner.width as usize)).style(theme::error()),
            Rect::new(inner.x, y, inner.width, 1),
        );
    }
    draw_button_flow(f, app, inner, btn_y, inner.y + inner.height, &buttons);
    // Bottom-left help icon, same as rex-ssh settings modal.
    let help_text = format!(" {} ", icons.get(Icon::Help));
    let help_w = (UnicodeWidthStr::width(help_text.as_str()) as u16).min(inner.width);
    if help_w > 0 {
        let rect = Rect::new(inner.x, btn_y, help_w, 1);
        let style = if state.show_help {
            theme::form_focus()
        } else {
            theme::accent()
        };
        f.render_widget(Paragraph::new(help_text).style(style), rect);
        app.hits.push((rect, HitAction::Button(Btn::SettingsHelp)));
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

pub fn run_panel(socket: &str) -> i32 {
    if !io::stdout().is_terminal() {
        eprintln!("rex-snippets panel: stdout is not a terminal");
        return 1;
    }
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
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = match Terminal::new(backend) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("terminal init failed: {e}");
            return 1;
        }
    };
    let _ = terminal.hide_cursor();

    let mut last_cursor_tick = Instant::now();
    let res = loop {
        if !app.search_mode {
            app.search_cursor_visible = true;
        } else if last_cursor_tick.elapsed() >= Duration::from_millis(500) {
            app.search_cursor_visible = !app.search_cursor_visible;
            last_cursor_tick = Instant::now();
        }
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
            ("HOME".to_string(), dir.path().to_string_lossy().into_owned()),
            (
                "REX_SNIPPETS_DATA_DIR".to_string(),
                dir.path().join("data").to_string_lossy().into_owned(),
            ),
        ];
        let paths = Paths::resolve(&vars);
        App::new(paths, BridgeClient::new("/tmp/none.sock"))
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
        app.hits.push((Rect::new(0, 0, 3, 1), HitAction::Button(Btn::New)));
        app.hits.push((Rect::new(0, 5, 10, 2), HitAction::Row(7)));
        assert!(matches!(hit_at(&app, 1, 0), Some(HitAction::Button(Btn::New))));
        assert!(matches!(hit_at(&app, 5, 6), Some(HitAction::Row(7))));
        assert!(hit_at(&app, 50, 50).is_none());
    }

    #[test]
    fn truncate_and_pad_respect_display_width() {
        assert_eq!(truncate_width("abcdef", 4), "abc…");
        assert_eq!(pad_display("ab", 4), "ab  ");
    }

}
