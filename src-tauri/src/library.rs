//! The player's library, from the GameNest account (see `account/`).
use tauri::State;

use crate::catalog::{CatalogEntry, Kind};
use crate::error::{AppError, AppResult};
use crate::state::{AppState, LibraryEntry};
use crate::storage::check_id;

/// Signed out: empty.
#[tauri::command]
pub fn get_library(state: State<'_, AppState>) -> Vec<LibraryEntry> {
    state.account.library()
}

/// "Holen" in the shop: the game joins the library. Free games only for now.
#[tauri::command]
pub fn claim_game(state: State<'_, AppState>, game_id: String) -> AppResult<Vec<LibraryEntry>> {
    check_id(&game_id)?;
    if !claimable(&state.catalog.lock().unwrap().entries, &game_id) {
        return Err(AppError::new("Dieses Spiel kann man noch nicht holen."));
    }
    state.account.claim(&game_id)
}

/// Games only: software in the account would show up as a game in the player's profile.
fn claimable(entries: &[CatalogEntry], id: &str) -> bool {
    entries
        .iter()
        .map(|entry| &entry.game)
        .any(|game| game.id == id && game.kind == Kind::Game && game.status == "available")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, kind: &str, status: &str) -> CatalogEntry {
        serde_json::from_value(serde_json::json!({
            "game": {"id": id, "kind": kind, "name": "X", "tagline": "", "description": "", "status": status,
                     "version": "v1", "sizeBytes": 1, "tags": [], "palette": ["#000", "#fff"],
                     "achievements": [], "releaseNotes": []},
            "asset_url": null, "pack": null,
        }))
        .unwrap()
    }

    #[test]
    fn only_available_games_join_the_library() {
        let entries =
            [entry("a", "game", "available"), entry("b", "game", "coming-soon"), entry("c", "software", "available")];
        assert!(claimable(&entries, "a"));
        assert!(!claimable(&entries, "b"));
        assert!(!claimable(&entries, "c"));
        assert!(!claimable(&entries, "d"));
    }
}
