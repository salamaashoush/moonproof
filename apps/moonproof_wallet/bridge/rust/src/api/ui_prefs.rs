//! UI preferences persisted at `<data_dir>/ui-prefs.json`.
//!
//! Non-secret state that controls how the wallet renders + when it
//! auto-locks. Lives on disk so the choice survives across app
//! launches, kept separate from the keystore (no key material here).

use std::path::PathBuf;

use flutter_rust_bridge::frb;

const FILENAME: &str = "ui-prefs.json";

/// Theme mode: `"system"` | `"light"` | `"dark"`. Flat string so frb
/// codegens without freezed.
const THEME_SYSTEM: &str = "system";

/// Auto-lock timeout choices (in minutes). `0` means "never" — the
/// wallet stays unlocked until the user explicitly locks it. The
/// other values match the Settings picker.
fn default_auto_lock_minutes() -> i32 {
    5
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UiPrefs {
    /// Theme mode: `"system"` | `"light"` | `"dark"`.
    #[serde(default = "default_theme_mode")]
    pub theme_mode: String,
    /// Idle timeout in minutes before the wallet auto-locks. `0`
    /// disables auto-lock entirely.
    #[serde(default = "default_auto_lock_minutes")]
    pub auto_lock_minutes: i32,
    /// Whether biometric unlock is enabled. Mobile-only; desktop UIs
    /// hide the toggle but still respect a `true` value if migrated.
    #[serde(default)]
    pub biometric_unlock: bool,
    /// Name of the keystore the user last unlocked. Persists across
    /// process restarts so the lock screen comes back up if the OS
    /// kills the app while it was unlocked. Cleared on
    /// `switchWallet` / forget-wallet.
    #[serde(default)]
    pub active_wallet_name: Option<String>,
    /// Name of the network the user last picked — matches one of
    /// the built-in presets (`localdev`, `localdev-emulator`,
    /// `preview`, `preprod`) or a custom network the user added.
    /// Resolved at boot against `list_network_presets` + custom
    /// store. `None` falls through to the default localdev preset.
    #[serde(default)]
    pub selected_network_name: Option<String>,
}

fn default_theme_mode() -> String {
    THEME_SYSTEM.to_owned()
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            theme_mode: default_theme_mode(),
            auto_lock_minutes: default_auto_lock_minutes(),
            biometric_unlock: false,
            active_wallet_name: None,
            selected_network_name: None,
        }
    }
}

#[frb]
pub fn read_ui_prefs(data_dir: Option<String>) -> anyhow::Result<UiPrefs> {
    let path = prefs_path(data_dir)?;
    if !path.exists() {
        return Ok(UiPrefs::default());
    }
    let bytes =
        std::fs::read(&path).map_err(|e| anyhow::anyhow!("read {}: {e}", path.display()))?;
    let prefs: UiPrefs = serde_json::from_slice(&bytes).unwrap_or_default();
    Ok(prefs)
}

#[frb]
pub fn write_ui_prefs(prefs: UiPrefs, data_dir: Option<String>) -> anyhow::Result<()> {
    let path = prefs_path(data_dir)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| anyhow::anyhow!("create_dir_all {}: {e}", parent.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(&prefs)
        .map_err(|e| anyhow::anyhow!("serialize ui prefs: {e}"))?;
    std::fs::write(&path, &bytes).map_err(|e| anyhow::anyhow!("write {}: {e}", path.display()))?;
    Ok(())
}

fn prefs_path(data_dir: Option<String>) -> anyhow::Result<PathBuf> {
    let base = crate::api::data_dir::resolve(data_dir)
        .ok_or_else(|| anyhow::anyhow!("could not resolve a default config dir"))?;
    Ok(base.join(FILENAME))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_safe() {
        let p = UiPrefs::default();
        assert_eq!(p.theme_mode, "system");
        assert_eq!(p.auto_lock_minutes, 5);
        assert!(!p.biometric_unlock);
    }

    #[test]
    fn round_trips_through_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_string_lossy().into_owned();
        let initial = read_ui_prefs(Some(dir.clone())).unwrap();
        assert_eq!(initial.theme_mode, "system");
        let next = UiPrefs {
            theme_mode: "dark".into(),
            auto_lock_minutes: 15,
            biometric_unlock: true,
            active_wallet_name: Some("test".into()),
            selected_network_name: Some("preview".into()),
        };
        write_ui_prefs(next.clone(), Some(dir.clone())).unwrap();
        let read = read_ui_prefs(Some(dir)).unwrap();
        assert_eq!(read.theme_mode, "dark");
        assert_eq!(read.auto_lock_minutes, 15);
        assert!(read.biometric_unlock);
        assert_eq!(read.active_wallet_name.as_deref(), Some("test"));
        assert_eq!(read.selected_network_name.as_deref(), Some("preview"));
    }

    #[test]
    fn corrupt_file_falls_back_to_default() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(FILENAME);
        std::fs::write(&path, b"not json").unwrap();
        let dir = tmp.path().to_string_lossy().into_owned();
        let prefs = read_ui_prefs(Some(dir)).unwrap();
        assert_eq!(prefs.theme_mode, "system");
    }
}
