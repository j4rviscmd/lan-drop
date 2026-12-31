//! Persisted user settings (`config.json` in the app data dir).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::itunes::SyncTarget;

#[derive(Serialize, Deserialize, Default)]
pub struct Settings {
    /// Upload destination as chosen (absolute, not canonicalized — the app
    /// canonicalizes on use so the file stays human-readable in a editor).
    pub upload_dir: PathBuf,
    #[serde(default)]
    pub itunes_library_path: Option<PathBuf>,
    #[serde(default)]
    pub sync_target: SyncTarget,
}

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join("config.json")
}

/// Missing or corrupt file → defaults: the app must never fail to start
/// over its own settings.
pub fn load(data_dir: &Path, default_upload_dir: PathBuf) -> Settings {
    let parsed = std::fs::read_to_string(path(data_dir))
        .ok()
        .and_then(|text| match serde_json::from_str(&text) {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("lan-drop: config.json unreadable ({e}), using defaults");
                None
            }
        });
    parsed.unwrap_or(Settings {
        upload_dir: default_upload_dir,
        itunes_library_path: None,
        sync_target: SyncTarget::default(),
    })
}

pub fn save(data_dir: &Path, settings: &Settings) -> std::io::Result<()> {
    std::fs::write(
        path(data_dir),
        serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_falls_back_on_missing_or_corrupt_file() {
        let dir = std::env::temp_dir().join(format!("lan-drop-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let default = Settings {
            upload_dir: PathBuf::from("C:/default"),
            itunes_library_path: None,
            sync_target: SyncTarget::default(),
        };

        // missing file
        assert_eq!(
            load(&dir, default.upload_dir.clone()).upload_dir,
            default.upload_dir
        );
        // corrupt file
        std::fs::write(dir.join("config.json"), "{not json").unwrap();
        assert_eq!(
            load(&dir, default.upload_dir.clone()).upload_dir,
            default.upload_dir
        );
        // saved choice wins over the default
        save(&dir, &default).unwrap();
        assert_eq!(
            load(&dir, PathBuf::from("C:/other")).upload_dir,
            default.upload_dir
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn loads_old_config_without_sync_fields() {
        let dir =
            std::env::temp_dir().join(format!("lan-drop-settings-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), r#"{"upload_dir":"C:/uploads"}"#).unwrap();
        let s = load(&dir, PathBuf::from("C:/default"));
        assert_eq!(s.upload_dir, PathBuf::from("C:/uploads"));
        assert_eq!(s.itunes_library_path, None);
        assert_eq!(s.sync_target, SyncTarget::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn round_trips_sync_settings() {
        let dir =
            std::env::temp_dir().join(format!("lan-drop-settings-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let s = Settings {
            upload_dir: PathBuf::from("C:/uploads"),
            itunes_library_path: Some(PathBuf::from("Z:/Music/iTunes/iTunes Library.xml")),
            sync_target: SyncTarget {
                songs: crate::itunes::KindTarget::Selected(crate::itunes::Selection {
                    playlists: vec![crate::itunes::Pid(0xBBBBBBBBBBBBBBBB)],
                    ..Default::default()
                }),
                videos: crate::itunes::KindTarget::All,
            },
        };
        save(&dir, &s).unwrap();
        let back = load(&dir, PathBuf::from("C:/default"));
        assert_eq!(back.upload_dir, s.upload_dir);
        assert_eq!(back.itunes_library_path, s.itunes_library_path);
        assert_eq!(back.sync_target, s.sync_target);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
