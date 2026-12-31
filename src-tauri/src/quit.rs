//! Closing the launcher: at once when nothing runs, otherwise the window asks first.
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;

/// What quitting would cut short.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QuitRequest {
    pub game: Option<String>,
    pub downloading: bool,
}

pub const QUIT_REQUESTED_EVENT: &str = "quit-requested";

pub fn close_blocker(running_game: Option<String>, downloads_running: usize) -> Option<QuitRequest> {
    let downloading = downloads_running > 0;
    (running_game.is_some() || downloading).then_some(QuitRequest { game: running_game, downloading })
}

pub fn on_close_requested(window: &tauri::Window, api: &tauri::CloseRequestApi) {
    if window.label() != "main" {
        return;
    }
    let Some(state) = window.try_state::<AppState>() else {
        return;
    };
    let game_id = state.running.lock().unwrap().as_ref().map(|running| running.game_id.clone());
    let downloads = state.jobs.lock().unwrap().len();
    if let Some(request) = close_blocker(game_id.map(|id| state.name_of(&id)), downloads) {
        api.prevent_close();
        // The launcher is usually minimized while a game runs; the question has to be seen.
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        let _ = window.emit_to("main", QUIT_REQUESTED_EVENT, request);
    }
}

#[tauri::command]
pub fn quit_launcher(app: AppHandle) {
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_running_closes_at_once() {
        assert_eq!(close_blocker(None, 0), None);
    }

    #[test]
    fn a_running_game_asks_first() {
        assert_eq!(
            close_blocker(Some("Twisty Turvy".into()), 0),
            Some(QuitRequest { game: Some("Twisty Turvy".into()), downloading: false })
        );
        assert_eq!(close_blocker(None, 2), Some(QuitRequest { game: None, downloading: true }));
    }
}
