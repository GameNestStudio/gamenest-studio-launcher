//! settings.json in the launcher folder, one for all accounts, and the storage facts the
//! settings page shows.
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::catalog::Kind;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::storage::{load_json, save_json};

pub const SETTINGS_FILE: &str = "settings.json";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub offline_mode: bool,
    pub minimize_on_play: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { offline_mode: false, minimize_on_play: true }
    }
}

pub fn load(root: &Path) -> Settings {
    load_json(&root.join(SETTINGS_FILE))
}

pub fn save(root: &Path, settings: &Settings) -> AppResult<()> {
    save_json(&root.join(SETTINGS_FILE), settings)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageInfo {
    pub folder: String,
    pub used_bytes: u64,
}

/// Size of all files below the folders. A missing folder counts nothing; links are not followed.
pub fn used_bytes(dirs: &[PathBuf]) -> u64 {
    dirs.iter()
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flat_map(|entries| entries.flatten())
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => used_bytes(&[entry.path()]),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |metadata| metadata.len()),
            _ => 0,
        })
        .sum()
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
pub fn set_minimize_on_play(state: State<'_, AppState>, on: bool) -> AppResult<Settings> {
    // Held while saving, so two changes cannot overwrite each other.
    let mut settings = state.settings.lock().unwrap();
    let changed = Settings { minimize_on_play: on, ..settings.clone() };
    save(state.paths.root(), &changed)?;
    *settings = changed.clone();
    Ok(changed)
}

#[tauri::command]
pub async fn storage_info(state: State<'_, AppState>) -> AppResult<StorageInfo> {
    let paths = &state.paths;
    let dirs = [paths.items(Kind::Game), paths.items(Kind::Software), paths.runtimes()];
    let folder = paths.root().to_string_lossy().into_owned();
    // Off the main thread: thousands of files take a while.
    let used_bytes = tauri::async_runtime::spawn_blocking(move || used_bytes(&dirs)).await?;
    Ok(StorageInfo { folder, used_bytes })
}

#[tauri::command]
pub fn open_games_folder(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    app.opener()
        .open_path(state.paths.root().to_string_lossy(), None::<&str>)
        .map_err(|error| AppError::new(format!("Ordner lässt sich nicht öffnen: {error}")))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const DEFAULTS: Settings = Settings { offline_mode: false, minimize_on_play: true };

    fn with_file(content: &str) -> Settings {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join(SETTINGS_FILE), content).unwrap();
        load(root.path())
    }

    #[test]
    fn missing_settings_give_the_defaults() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(load(root.path()), DEFAULTS);
    }

    #[test]
    fn broken_settings_give_the_defaults() {
        assert_eq!(with_file(r#"{"offlineMode": "ja", "#), DEFAULTS);
        assert_eq!(with_file("[1,2]"), DEFAULTS);
    }

    #[test]
    fn a_missing_field_keeps_its_default() {
        assert_eq!(with_file(r#"{"offlineMode": true}"#), Settings { offline_mode: true, minimize_on_play: true });
    }

    #[test]
    fn settings_survive_saving_and_loading() {
        let root = tempfile::tempdir().unwrap();
        let settings = Settings { offline_mode: true, minimize_on_play: false };
        save(root.path(), &settings).unwrap();
        assert_eq!(load(root.path()), settings);
    }

    #[test]
    fn used_bytes_counts_nested_files_and_skips_missing_dirs() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a");
        fs::create_dir_all(a.join("b")).unwrap();
        fs::write(a.join("x"), "123").unwrap();
        fs::write(a.join("b").join("y"), "12345").unwrap();
        assert_eq!(used_bytes(&[a, root.path().join("missing")]), 8);
    }
}
