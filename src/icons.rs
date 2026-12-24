//! Semantic terminal glyphs used by the panel UI, mirroring rex-ssh's icon set.
//!
//! Icons are text-only and never depend on emoji fonts, Nerd Font glyphs, or
//! operating-system branches.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Selected,
    Snippet,
    SnippetActive,
    Edit,
    Copy,
    Delete,
    Close,
    New,
    Help,
    Layout,
    LayoutOverlay,
    Settings,
    Search,
    Expand,
    Collapse,
    CollapsedRight,
    Success,
    Failure,
    Progress,
    Separator,
    Cursor,
    Run,
    Insert,
    Tag,
    Clock,
}

pub struct IconSet {
    pub selected: &'static str,
    pub snippet: &'static str,
    pub snippet_active: &'static str,
    pub edit: &'static str,
    pub copy: &'static str,
    pub delete: &'static str,
    pub close: &'static str,
    pub new: &'static str,
    pub help: &'static str,
    pub layout: &'static str,
    pub layout_overlay: &'static str,
    pub settings: &'static str,
    pub search: &'static str,
    pub expand: &'static str,
    pub collapse: &'static str,
    pub collapsed_right: &'static str,
    pub success: &'static str,
    pub failure: &'static str,
    pub progress: &'static str,
    pub separator: &'static str,
    pub cursor: &'static str,
    pub run: &'static str,
    pub insert: &'static str,
    pub tag: &'static str,
    pub clock: &'static str,
}

impl IconSet {
    pub fn get(&self, icon: Icon) -> &'static str {
        match icon {
            Icon::Selected => self.selected,
            Icon::Snippet => self.snippet,
            Icon::SnippetActive => self.snippet_active,
            Icon::Edit => self.edit,
            Icon::Copy => self.copy,
            Icon::Delete => self.delete,
            Icon::Close => self.close,
            Icon::New => self.new,
            Icon::Help => self.help,
            Icon::Layout => self.layout,
            Icon::LayoutOverlay => self.layout_overlay,
            Icon::Settings => self.settings,
            Icon::Search => self.search,
            Icon::Expand => self.expand,
            Icon::Collapse => self.collapse,
            Icon::CollapsedRight => self.collapsed_right,
            Icon::Success => self.success,
            Icon::Failure => self.failure,
            Icon::Progress => self.progress,
            Icon::Separator => self.separator,
            Icon::Cursor => self.cursor,
            Icon::Run => self.run,
            Icon::Insert => self.insert,
            Icon::Tag => self.tag,
            Icon::Clock => self.clock,
        }
    }
}

pub static UNICODE_TEXT: IconSet = IconSet {
    selected: "›",
    snippet: "○",
    snippet_active: "●",
    edit: "✎",
    copy: "⎘",
    delete: "×",
    close: "×",
    new: "+",
    help: "i",
    layout: "⊞",
    layout_overlay: "⊡",
    settings: "⚙",
    search: "⌕",
    expand: "▾",
    collapse: "▴",
    collapsed_right: "▸",
    success: "✓",
    failure: "✗",
    progress: "●",
    separator: "─",
    cursor: "▏",
    run: "▶",
    insert: "↵",
    tag: "#",
    clock: "◷",
};

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn every_icon_is_single_cell() {
        let set = &UNICODE_TEXT;
        for icon in [
            Icon::Selected,
            Icon::Snippet,
            Icon::Edit,
            Icon::Delete,
            Icon::Close,
            Icon::New,
            Icon::Help,
            Icon::Layout,
            Icon::Settings,
            Icon::Search,
            Icon::Expand,
            Icon::CollapsedRight,
            Icon::Separator,
            Icon::Cursor,
            Icon::Run,
            Icon::Insert,
            Icon::Tag,
        ] {
            let s = set.get(icon);
            assert_eq!(UnicodeWidthStr::width(s), 1, "icon {s:?} is not one cell");
        }
    }
}
