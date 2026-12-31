use std::collections::HashMap;
use std::sync::atomic::AtomicU8;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::account::api::Api;
use crate::account::auth::Auth;
use crate::account::secret::KeyringStore;
use crate::account::service::AccountService;
use crate::catalog::{CatalogCache, Kind, Program};
use crate::error::AppResult;
use crate::play::{LaunchSlot, RunningGame};
use crate::settings::Settings;
use crate::storage::{load_json, save_json, Paths};

/// The library from before accounts. Imported once at the first sign-in, then put aside.
pub const LIBRARY_FILE: &str = "library.json";
pub const INSTALLS_FILE: &str = "installs.json";
pub const CATALOG_FILE: &str = "catalog-cache.json";

/// A game in the player's account as the window shows it: the server's copy plus what has not
/// reached the server yet.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LibraryEntry {
    pub game_id: String,
    pub added_at: String,
    pub playtime_minutes: f64,
    pub last_played_at: Option<String>,
    #[serde(default)]
    pub unlocked: std::collections::BTreeMap<String, String>,
}

/// What is installed on this PC.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Installation {
    pub game_id: String,
    pub version: String,
    pub installed_at: String,
    #[serde(default)]
    pub kind: Kind,
    #[serde(flatten)]
    pub start: Start,
}

/// How it starts. Told apart by its fields: version 0.4.0 wrote `packFile` and `runtime`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Start {
    /// A Godot pack in the official Godot program of version `runtime`.
    #[serde(rename_all = "camelCase")]
    Godot { pack_file: String, runtime: String },
    Program(Program),
}

pub struct AppState {
    pub paths: Paths,
    pub http: reqwest::Client,
    /// For the logos of the list: https only (icons.rs).
    pub icon_http: reqwest::Client,
    pub catalog: Mutex<CatalogCache>,
    pub account: Arc<AccountService>,
    pub installs: Mutex<Vec<Installation>>,
    /// One stop flag per running install: 0 = run, 1 = pause, 2 = cancel.
    pub jobs: Mutex<HashMap<String, Arc<AtomicU8>>>,
    pub running: Mutex<Option<RunningGame>>,
    /// Taken while a game starts (until `running` is set); one start at a time.
    pub launch: LaunchSlot,
    /// Taken for an update by hand, from the click to its end (self_update).
    pub update: LaunchSlot,
    pub settings: Mutex<Settings>,
}

impl AppState {
    pub fn load(app: &AppHandle) -> AppResult<Self> {
        let paths = Paths::new(app)?;
        let http = reqwest::Client::builder()
            .user_agent(concat!("GameNestStudioLauncher/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()?;
        // Account calls get their own client (no redirects, shorter timeouts).
        // A development build without a key still starts; signing in then says why it fails.
        let account_http = Api::http_client()?;
        let api = Api::from_build(account_http.clone())
            .unwrap_or_else(|_| Api::new(account_http, env!("GAMENEST_API_URL"), ""));
        let auth = Auth::new(api, Arc::new(KeyringStore::new(app.config().identifier.clone())));
        let settings = crate::settings::load(paths.root());
        Ok(Self {
            catalog: Mutex::new(load_json(&paths.file(CATALOG_FILE))),
            account: Arc::new(AccountService::new(auth, paths.root().to_path_buf(), settings.offline_mode)),
            installs: Mutex::new(load_json(&paths.file(INSTALLS_FILE))),
            jobs: Mutex::new(HashMap::new()),
            running: Mutex::new(None),
            launch: LaunchSlot::default(),
            update: LaunchSlot::default(),
            settings: Mutex::new(settings),
            icon_http: crate::icons::client()?,
            paths,
            http,
        })
    }

    /// The name from the shop; the id when the shop no longer knows it.
    pub fn name_of(&self, id: &str) -> String {
        let catalog = self.catalog.lock().unwrap();
        let known = catalog.entries.iter().find(|entry| entry.game.id == id);
        known.map_or_else(|| id.to_string(), |entry| entry.game.name.clone())
    }

    pub fn save_installs(&self) -> AppResult<()> {
        let installs = self.installs.lock().unwrap().clone();
        save_json(&self.paths.file(INSTALLS_FILE), &installs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_from_0_4_0_still_load() {
        let installs: Vec<Installation> = serde_json::from_str(
            r#"[{"gameId":"tight-lines","version":"v0.5.0","installedAt":"2026-12-24T10:00:00Z","packFile":"tight-lines.pck","runtime":"4.7"}]"#,
        )
        .unwrap();
        assert_eq!(installs[0].kind, Kind::Game);
        assert_eq!(installs[0].start, Start::Godot { pack_file: "tight-lines.pck".into(), runtime: "4.7".into() });
    }

    #[test]
    fn a_program_survives_saving_and_loading() {
        let start = Start::Program(Program { exe: "bin/S.exe".into(), args: vec!["-w".into()], workdir: None });
        let saved = serde_json::to_value(Installation {
            game_id: "s".into(),
            version: "v1".into(),
            installed_at: "2026-12-28T10:00:00Z".into(),
            kind: Kind::Software,
            start: start.clone(),
        })
        .unwrap();
        assert_eq!(saved["exe"], "bin/S.exe", "the window reads it from the top level");
        let loaded: Installation = serde_json::from_value(saved).unwrap();
        assert_eq!(loaded.start, start);
        assert_eq!(loaded.kind, Kind::Software);
    }
}
