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
    pub uses: u64,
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
    pub overlay_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_delete: Option<bool>,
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
            uses: 0,
            created_at: now.clone(),
            updated_at: now,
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
    for part in raw.split(',') {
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
        assert!(parse_tags("").is_empty());
    }
}
