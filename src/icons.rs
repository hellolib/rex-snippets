//! Semantic terminal glyphs used by the panel UI.
//!
//! Icons are text-only and never depend on emoji fonts, Nerd Font glyphs, or
//! operating-system branches.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Selected,
    Edit,
    Delete,
    Close,
    New,
    Help,
    Layout,
    LayoutOverlay,
    Settings,
    Search,
    Expand,
    Separator,
    Cursor,
    Run,
    Insert,
}

pub struct IconSet {
    pub selected: &'static str,
    pub edit: &'static str,
    pub delete: &'static str,
    pub close: &'static str,
    pub new: &'static str,
    pub help: &'static str,
    pub layout: &'static str,
    pub layout_overlay: &'static str,
    pub settings: &'static str,
    pub search: &'static str,
    pub expand: &'static str,
    pub separator: &'static str,
    pub cursor: &'static str,
    pub run: &'static str,
    pub insert: &'static str,
}

impl IconSet {
    pub fn get(&self, icon: Icon) -> &'static str {
        match icon {
            Icon::Selected => self.selected,
            Icon::Edit => self.edit,
            Icon::Delete => self.delete,
            Icon::Close => self.close,
            Icon::New => self.new,
            Icon::Help => self.help,
            Icon::Layout => self.layout,
            Icon::LayoutOverlay => self.layout_overlay,
            Icon::Settings => self.settings,
            Icon::Search => self.search,
            Icon::Expand => self.expand,
            Icon::Separator => self.separator,
            Icon::Cursor => self.cursor,
            Icon::Run => self.run,
            Icon::Insert => self.insert,
        }
    }
}

pub static UNICODE_TEXT: IconSet = IconSet {
    selected: "›",
    edit: "✎",
    delete: "×",
    close: "×",
    new: "+",
    help: "i",
    layout: "⊞",
    layout_overlay: "⊡",
    settings: "⚙",
    search: "⌕",
    expand: "▾",
    separator: "─",
    cursor: "▏",
    run: "⏵",
    insert: "↵",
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
            Icon::Edit,
            Icon::Delete,
            Icon::Close,
            Icon::New,
            Icon::Help,
            Icon::Layout,
            Icon::LayoutOverlay,
            Icon::Settings,
            Icon::Search,
            Icon::Expand,
            Icon::Separator,
            Icon::Cursor,
            Icon::Run,
            Icon::Insert,
        ] {
            let s = set.get(icon);
            assert_eq!(UnicodeWidthStr::width(s), 1, "icon {s:?} is not one cell");
        }
    }
}
