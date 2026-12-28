//! Settings resolution: `setup{}` options come from the environment patch the
//! Lua plugin passes in (`REX_SNIPPETS_SETUP`), the data-dir file overrides
//! them, and the panel edits the file.
//!
//! Layout follows rex-ssh: `panel_layout` is `sidecar` or `overlay`; the
//! matching geometry setting is `panel_ratio` (sidecar) or `overlay_ratio`
//! (overlay).

use crate::model::SettingsFile;
use crate::paths::Paths;
use crate::storage;
use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SetupPatch {
    pub panel_layout: Option<String>,
    pub panel_ratio: Option<f64>,
    pub overlay_ratio: Option<f64>,
    pub language: Option<String>,
    pub confirm_delete: Option<bool>,
    pub show_key_hints: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct EffectiveSettings {
    pub panel_layout: String,
    pub panel_ratio: f64,
    pub overlay_ratio: f64,
    pub language: String,
    pub confirm_delete: bool,
    pub show_key_hints: bool,
}

impl Default for EffectiveSettings {
    fn default() -> Self {
        Self {
            panel_layout: "overlay".to_string(),
            panel_ratio: 0.30,
            overlay_ratio: 0.70,
            language: "auto".to_string(),
            confirm_delete: true,
            show_key_hints: true,
        }
    }
}

impl EffectiveSettings {
    pub fn resolve(setup: &SetupPatch, file: &SettingsFile) -> Self {
        let mut out = EffectiveSettings::default();
        if let Some(v) = &setup.panel_layout {
            out.panel_layout = normalize_layout(v);
        }
        if let Some(v) = setup.panel_ratio {
            out.panel_ratio = clamp_ratio(v, 0.30);
        }
        if let Some(v) = setup.overlay_ratio {
            out.overlay_ratio = clamp_ratio(v, 0.70);
        }
        if let Some(v) = &setup.language {
            out.language = v.clone();
        }
        if let Some(v) = setup.confirm_delete {
            out.confirm_delete = v;
        }
        if let Some(v) = setup.show_key_hints {
            out.show_key_hints = v;
        }
        // File settings win over setup{}.
        if let Some(v) = &file.panel_layout {
            out.panel_layout = normalize_layout(v);
        }
        if let Some(v) = file.panel_ratio {
            out.panel_ratio = clamp_ratio(v, 0.30);
        }
        if let Some(v) = file.overlay_ratio {
            out.overlay_ratio = clamp_ratio(v, 0.70);
        }
        if let Some(v) = &file.language {
            out.language = v.clone();
        }
        if let Some(v) = file.confirm_delete {
            out.confirm_delete = v;
        }
        if let Some(v) = file.show_key_hints {
            out.show_key_hints = v;
        }
        out
    }
}

fn normalize_layout(raw: &str) -> String {
    let v = raw.trim().to_ascii_lowercase();
    if v == "sidecar" {
        "sidecar".to_string()
    } else {
        "overlay".to_string()
    }
}

fn clamp_ratio(v: f64, default: f64) -> f64 {
    if !v.is_finite() {
        return default;
    }
    v.clamp(0.05, 0.90)
}

#[derive(Debug, Clone)]
pub struct ResolvedSettings {
    pub setup: SetupPatch,
    pub file: SettingsFile,
    pub effective: EffectiveSettings,
}

impl ResolvedSettings {
    pub fn load(paths: &Paths) -> Self {
        let setup = setup_patch_from_env();
        let file = storage::load_settings(paths).unwrap_or_default();
        let effective = EffectiveSettings::resolve(&setup, &file);
        Self {
            setup,
            file,
            effective,
        }
    }
}

pub fn setup_patch_from_env() -> SetupPatch {
    match std::env::var("REX_SNIPPETS_SETUP") {
        Ok(raw) if !raw.trim().is_empty() => {
            serde_json::from_str::<SetupPatch>(&raw).unwrap_or_default()
        }
        _ => SetupPatch::default(),
    }
}

/// Persist a full settings file from the panel's settings modal.
pub fn save_effective(paths: &Paths, eff: &EffectiveSettings) -> Result<(), String> {
    let mut file = storage::load_settings(paths).unwrap_or_default();
    file.panel_layout = Some(eff.panel_layout.clone());
    file.panel_ratio = Some(eff.panel_ratio);
    file.overlay_ratio = Some(eff.overlay_ratio);
    file.language = Some(eff.language.clone());
    file.confirm_delete = Some(eff.confirm_delete);
    file.show_key_hints = Some(eff.show_key_hints);
    storage::save_settings(paths, &file)
}

/// Language resolution for the presence of both `auto` and a `LANG` value.
pub fn resolved_language(effective: &str) -> &'static str {
    match effective {
        "zh-CN" => "zh-CN",
        "en-US" => "en-US",
        _ => {
            let lang = std::env::var("LANG")
                .or_else(|_| std::env::var("LC_ALL"))
                .unwrap_or_default()
                .to_lowercase();
            if lang.starts_with("zh") {
                "zh-CN"
            } else {
                "en-US"
            }
        }
    }
}

/// Translate a key for the active language. Only the strings the panel needs.
pub fn t(lang: &str, zh: &'static str, en: &'static str) -> &'static str {
    if lang == "zh-CN" {
        zh
    } else {
        en
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_settings_override_setup() {
        let setup = SetupPatch {
            overlay_ratio: Some(0.5),
            ..Default::default()
        };
        let file = SettingsFile {
            overlay_ratio: Some(0.8),
            ..Default::default()
        };
        let eff = EffectiveSettings::resolve(&setup, &file);
        assert!((eff.overlay_ratio - 0.8).abs() < f64::EPSILON);
    }

    #[test]
    fn ratios_are_clamped() {
        let setup = SetupPatch {
            overlay_ratio: Some(5.0),
            panel_ratio: Some(0.01),
            ..Default::default()
        };
        let eff = EffectiveSettings::resolve(&setup, &SettingsFile::default());
        assert!((eff.overlay_ratio - 0.90).abs() < f64::EPSILON);
        assert!((eff.panel_ratio - 0.05).abs() < f64::EPSILON);
    }

    #[test]
    fn layout_defaults_to_overlay_and_accepts_sidecar() {
        let eff = EffectiveSettings::resolve(&SetupPatch::default(), &SettingsFile::default());
        assert_eq!(eff.panel_layout, "overlay");
        let setup = SetupPatch {
            panel_layout: Some("sidecar".into()),
            ..Default::default()
        };
        assert_eq!(
            EffectiveSettings::resolve(&setup, &SettingsFile::default()).panel_layout,
            "sidecar"
        );
        let file = SettingsFile {
            panel_layout: Some("weird".into()),
            ..Default::default()
        };
        assert_eq!(
            EffectiveSettings::resolve(&SetupPatch::default(), &file).panel_layout,
            "overlay"
        );
    }
}
