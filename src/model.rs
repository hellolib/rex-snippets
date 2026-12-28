use serde::{Deserialize, Serialize};

pub const DATA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Snippet {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnippetsFile {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub snippets: Vec<Snippet>,
}

impl Default for SnippetsFile {
    fn default() -> Self {
        Self {
            version: DATA_VERSION,
            snippets: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SettingsFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_layout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_delete: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_key_hints: Option<bool>,
}

impl Snippet {
    pub fn new(name: &str, command: &str, tags: Vec<String>, description: &str) -> Self {
        let now = now_iso();
        Self {
            id: format!("snip_{}", uuid::Uuid::new_v4().simple()),
            name: name.to_string(),
            command: command.to_string(),
            tags,
            description: description.to_string(),
            created_at: now.clone(),
            updated_at: now,
        }
    }

    /// Display name: the name when set, else the command's first non-empty line.
    pub fn display_name(&self) -> String {
        let n = self.name.trim();
        if !n.is_empty() {
            return n.to_string();
        }
        let first = self
            .command
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("");
        if first.is_empty() {
            "—".to_string()
        } else {
            first.to_string()
        }
    }

    /// Search match against name, command, tags and description.
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        let hay = format!(
            "{} {} {} {}",
            self.name,
            self.command,
            self.tags.join(" "),
            self.description
        )
        .to_lowercase();
        q.split_whitespace().all(|word| hay.contains(word))
    }
}

pub fn parse_tags(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split([',', ';', '；', '，', '\n']) {
        let t = part.trim();
        if !t.is_empty() && !out.iter().any(|x| x == t) {
            out.push(t.to_string());
        }
    }
    out
}

pub fn now_iso() -> String {
    use time::format_description::well_known::Rfc3339;
    time::OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_falls_back_to_first_command_line() {
        let mut s = Snippet::new("", "git status\ngit diff", vec![], "");
        assert_eq!(s.display_name(), "git status");
        s.name = "  名字  ".into();
        assert_eq!(s.display_name(), "名字");
        let empty = Snippet::new("", "", vec![], "");
        assert_eq!(empty.display_name(), "—");
    }

    #[test]
    fn matches_name_command_tags() {
        let s = Snippet::new(
            "隐藏 WIP 改动",
            "git stash push -u",
            vec!["wip".into()],
            "暂存当前改动",
        );
        assert!(s.matches("git"));
        assert!(s.matches("stash wip"));
        assert!(s.matches("隐藏"));
        assert!(!s.matches("docker"));
        assert!(s.matches("  "));
    }

    #[test]
    fn parse_tags_trims_dedups() {
        assert_eq!(
            parse_tags(" git , wip,git,, "),
            vec!["git".to_string(), "wip".to_string()]
        );
        assert_eq!(
            parse_tags("git; wip；git，demo\nextra"),
            vec![
                "git".to_string(),
                "wip".to_string(),
                "demo".to_string(),
                "extra".to_string()
            ]
        );
        assert!(parse_tags("").is_empty());
    }
}
