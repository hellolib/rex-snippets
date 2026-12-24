use crate::platform::current;
use std::env;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Paths {
    pub home: PathBuf,
    pub rex_config_dir: PathBuf,
    pub code_dir: PathBuf,
    pub data_dir: PathBuf,
    pub snippets_file: PathBuf,
    pub settings_file: PathBuf,
    pub lock_file: PathBuf,
    pub init_lua: PathBuf,
    pub bin_path: PathBuf,
    pub runtime_dir: PathBuf,
}

fn expand_tilde(raw: &str, home: &Path) -> PathBuf {
    if raw == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home.join(rest);
    }
    if let Some(rest) = raw.strip_prefix("~\\") {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

impl Paths {
    pub fn from_env() -> Self {
        Self::resolve(&env::vars().collect::<Vec<_>>())
    }

    pub fn resolve(vars: &[(String, String)]) -> Self {
        let get = |name: &str| -> Option<String> {
            vars.iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
                .filter(|v| !v.trim().is_empty())
        };
        #[cfg(target_os = "windows")]
        let home = PathBuf::from(
            get("HOME")
                .or_else(|| get("USERPROFILE"))
                .or_else(|| match (get("HOMEDRIVE"), get("HOMEPATH")) {
                    (Some(drive), Some(path)) => Some(format!("{drive}{path}")),
                    _ => None,
                })
                .unwrap_or_else(|| "C:\\".to_string()),
        );
        #[cfg(not(target_os = "windows"))]
        let home = PathBuf::from(get("HOME").unwrap_or_else(|| "/".to_string()));

        #[cfg(target_os = "windows")]
        let xdg_config = get("XDG_CONFIG_HOME")
            .or_else(|| get("APPDATA"))
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Roaming"));
        #[cfg(target_os = "windows")]
        let xdg_data = get("XDG_DATA_HOME")
            .or_else(|| get("LOCALAPPDATA"))
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Local"));
        #[cfg(not(target_os = "windows"))]
        let xdg_config = get("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        #[cfg(not(target_os = "windows"))]
        let xdg_data = get("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));

        let rex_config_dir = if let Some(rc) = get("REX_CONFIG") {
            let p = expand_tilde(&rc, &home);
            if p.extension().and_then(|e| e.to_str()) == Some("lua") {
                p.parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| xdg_config.join("rex"))
            } else {
                p
            }
        } else {
            xdg_config.join("rex")
        };

        let code_dir = get("REX_SNIPPETS_CODE_DIR")
            .map(|v| expand_tilde(&v, &home))
            .unwrap_or_else(|| rex_config_dir.join("rex-snippets"));
        let data_dir = get("REX_SNIPPETS_DATA_DIR")
            .map(|v| expand_tilde(&v, &home))
            .unwrap_or_else(|| xdg_data.join("rex-snippets"));
        let init_lua = get("REX_SNIPPETS_INIT_LUA")
            .map(|v| expand_tilde(&v, &home))
            .unwrap_or_else(|| rex_config_dir.join("init.lua"));
        let bin_path = get("REX_SNIPPETS_BIN")
            .map(|v| expand_tilde(&v, &home))
            .unwrap_or_else(|| {
                #[cfg(target_os = "windows")]
                {
                    xdg_data
                        .join("Programs")
                        .join("rex-snippets")
                        .join("rex-snippets.exe")
                }
                #[cfg(not(target_os = "windows"))]
                {
                    home.join(".local/bin/rex-snippets")
                }
            });
        let xdg_runtime = get("XDG_RUNTIME_DIR").map(|v| expand_tilde(&v, &home));
        let runtime_dir = current().runtime_dir(xdg_runtime.as_deref(), &home);

        Self {
            home,
            rex_config_dir,
            code_dir,
            data_dir: data_dir.clone(),
            snippets_file: data_dir.join("snippets.json"),
            settings_file: data_dir.join("settings.json"),
            lock_file: data_dir.join(".lock"),
            init_lua,
            bin_path,
            runtime_dir,
        }
    }

    pub fn ensure_data_dir(&self) -> std::io::Result<()> {
        current().fs().ensure_private_dir(&self.data_dir)
    }

    pub fn expand_home(&self, raw: &str) -> PathBuf {
        expand_tilde(raw, &self.home)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn resolves_default_paths() {
        let vars = vec![
            ("HOME".to_string(), "/home/u".to_string()),
            ("XDG_DATA_HOME".to_string(), "/data".to_string()),
            ("XDG_RUNTIME_DIR".to_string(), "/run/u".to_string()),
        ];
        let p = Paths::resolve(&vars);
        assert_eq!(p.code_dir, PathBuf::from("/home/u/.config/rex/rex-snippets"));
        assert_eq!(
            p.snippets_file,
            PathBuf::from("/data/rex-snippets/snippets.json")
        );
        assert_eq!(p.runtime_dir, PathBuf::from("/run/u/rex-snippets"));
        assert_eq!(p.bin_path, PathBuf::from("/home/u/.local/bin/rex-snippets"));
    }

    #[test]
    fn env_overrides_data_dir() {
        let vars = vec![
            ("HOME".to_string(), "/home/u".to_string()),
            ("REX_SNIPPETS_DATA_DIR".to_string(), "~/snipdata".to_string()),
        ];
        let p = Paths::resolve(&vars);
        assert_eq!(p.data_dir, PathBuf::from("/home/u/snipdata"));
        assert_eq!(
            p.snippets_file,
            PathBuf::from("/home/u/snipdata/snippets.json")
        );
    }
}