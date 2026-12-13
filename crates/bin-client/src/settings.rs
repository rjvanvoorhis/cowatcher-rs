//! The window's remembered connection: the server and passphrase of the
//! last successful connection, in `settings.json` in the user's config
//! folder. The passphrase is stored in plain text, which is accepted
//! (architecture.md, Decisions). Only the window uses this; the terminal
//! mode has flags.

use crate::start::{DEFAULT_PASSPHRASE, DEFAULT_SERVER};
use adapter_ui_egui::SetupForm;
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

/// A remembered connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub server: String,
    /// Empty means none.
    #[serde(default)]
    pub passphrase: String,
}

impl Settings {
    /// The build-time defaults (`DEFAULT_SERVER`, `DEFAULT_PASSPHRASE`).
    #[must_use]
    pub fn defaults() -> Settings {
        Settings {
            server: DEFAULT_SERVER.to_owned(),
            passphrase: DEFAULT_PASSPHRASE.unwrap_or_default().to_owned(),
        }
    }
}

/// `settings.json` in the `cowatcher` folder of the user's config folder;
/// `None` when the platform has no config folder.
#[must_use]
pub fn default_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("cowatcher").join("settings.json"))
}

/// Reads the saved settings; `None` when the file doesn't exist.
///
/// # Errors
///
/// The file can't be read, or isn't valid settings JSON.
pub fn load(path: &Path) -> anyhow::Result<Option<Settings>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let settings =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    Ok(Some(settings))
}

/// Writes the settings, replacing any earlier file. The file is private to
/// the user (`0600`) on Unix, and is replaced by renaming a temp file.
///
/// # Errors
///
/// The folder or file can't be created or written.
pub fn save(path: &Path, settings: &Settings) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(settings).context("encoding the settings")?;
    let temp = path.with_extension("json.tmp");
    // Unix's `mode` applies only when a file is created.
    let _ = std::fs::remove_file(&temp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temp)
        .with_context(|| format!("writing {}", temp.display()))?;
    file.write_all(json.as_bytes())
        .and_then(|()| file.sync_all())
        .with_context(|| format!("writing {}", temp.display()))?;
    drop(file);
    std::fs::rename(&temp, path).with_context(|| format!("replacing {}", path.display()))
}

/// The setup form to start the window with: the saved settings, else the
/// build-time defaults.
#[must_use]
pub fn initial_form(saved: Option<Settings>) -> SetupForm {
    let Settings { server, passphrase } = saved.unwrap_or_else(Settings::defaults);
    SetupForm {
        server,
        passphrase,
        ..SetupForm::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh empty directory for one test.
    fn temp_dir(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cowatcher-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn settings(server: &str, passphrase: &str) -> Settings {
        Settings {
            server: server.into(),
            passphrase: passphrase.into(),
        }
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = temp_dir("save_then_load_round_trips");
        let path = dir.join("nested").join("settings.json");
        let saved = settings("wss://a/ws", "pw");
        save(&path, &saved).unwrap();
        assert_eq!(load(&path).unwrap(), Some(saved));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saving_again_replaces() {
        let dir = temp_dir("saving_again_replaces");
        let path = dir.join("settings.json");
        save(&path, &settings("ws://a/ws", "1")).unwrap();
        let b = settings("ws://b/ws", "2");
        save(&path, &b).unwrap();
        assert_eq!(load(&path).unwrap(), Some(b));
        assert!(!dir.join("settings.json.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_file_is_none() {
        let dir = temp_dir("a_missing_file_is_none");
        assert_eq!(load(&dir.join("settings.json")).unwrap(), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn garbage_is_an_error() {
        let dir = temp_dir("garbage_is_an_error");
        let path = dir.join("settings.json");
        std::fs::write(&path, b"not json").unwrap();
        assert!(load(&path).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_passphrase_reads_as_empty() {
        let dir = temp_dir("a_missing_passphrase_reads_as_empty");
        let path = dir.join("settings.json");
        std::fs::write(&path, br#"{"server":"ws://h/ws"}"#).unwrap();
        assert_eq!(load(&path).unwrap(), Some(settings("ws://h/ws", "")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn saved_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("saved_file_is_private");
        let path = dir.join("settings.json");
        save(&path, &settings("ws://h/ws", "pw")).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn initial_form_prefers_saved() {
        let form = initial_form(Some(settings("wss://a/ws", "pw")));
        assert_eq!(form.server, "wss://a/ws");
        assert_eq!(form.passphrase, "pw");
        assert_eq!(form.name, "");
        assert_eq!(form.file, None);
    }

    #[test]
    fn initial_form_falls_back_to_build_defaults() {
        let form = initial_form(None);
        assert_eq!(form.server, DEFAULT_SERVER);
    }
}
