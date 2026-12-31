// The launcher updates itself at start, like Steam (docs/superpowers/specs/
// 2026-12-09-launcher-updates-design.md), and when the player looks for an update by hand.
pub mod flow;
pub mod gate;
mod tauri_adapter;

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, State};

use crate::error::{AppError, AppResult};
use crate::play::{LaunchReservation, LaunchSlot};
use crate::state::AppState;
use gate::{Gate, Phase};
use tauri_adapter::{FileAttempts, TauriChecker, TauriPending, TauriUi};

pub const DEV_BUILD: &str = "Im Entwicklungs-Build sucht der Launcher keine Updates.";
pub const UPDATE_SERVER_DOWN: &str = "Der Update-Server ist gerade nicht erreichbar. Versuch es später noch einmal.";
pub const UPDATE_GAME_RUNNING: &str = "Beende zuerst das laufende Spiel, dann kann sich der Launcher aktualisieren.";
pub const UPDATE_DOWNLOADING: &str = "Warte, bis der Download fertig ist, dann kann sich der Launcher aktualisieren.";
pub const NO_UPDATE: &str = "GameNest Studio ist schon aktuell.";
pub const UPDATE_RUNNING: &str = "Das Update läuft schon.";

/// What a search by hand found.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheck {
    pub current: String,
    pub available: Option<String>,
}

/// Runs once at start: checks, installs an update or opens the gate for the main window.
/// Debug builds (`pnpm tauri dev`) never look for updates: they would install the real launcher.
pub async fn run(app: AppHandle, gate: Arc<Gate>) {
    let now = now();
    let outcome = flow::run_startup(
        !cfg!(debug_assertions),
        &TauriChecker(app.clone()),
        &TauriUi(app.clone()),
        &gate,
        &FileAttempts::new(&app),
        now,
    )
    .await;
    eprintln!("launcher update: {outcome:?}");
}

/// Seconds since 1970, for the installer attempts.
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The search of the start, asked for by the player. `DEV_BUILD` or `UPDATE_SERVER_DOWN`.
async fn search(app: &AppHandle) -> AppResult<Option<TauriPending>> {
    flow::check_now(!cfg!(debug_assertions), &TauriChecker(app.clone())).await.map_err(|error| {
        if error == DEV_BUILD {
            return AppError::new(DEV_BUILD);
        }
        eprintln!("launcher update check: {error}");
        AppError::new(UPDATE_SERVER_DOWN)
    })
}

/// A running game or download stops an update.
fn refuse_while_busy(state: &AppState) -> AppResult<()> {
    let game_running = state.running.lock().unwrap().is_some();
    let downloads = state.jobs.lock().unwrap().len();
    flow::update_blocker(game_running, downloads).map_or(Ok(()), |reason| Err(AppError::new(reason)))
}

/// One update by hand at a time, claimed at the click: the gate only says `Updating` after the
/// search and the wait for the sync.
fn claim_install<'a>(slot: &'a LaunchSlot, gate: &Gate) -> AppResult<LaunchReservation<'a>> {
    slot.try_reserve()
        .filter(|_| gate.phase() != Phase::Updating)
        .ok_or_else(|| AppError::new(UPDATE_RUNNING))
}

/// What the player reads when an update by hand did not happen. The launcher's own reasons are
/// German; what the updater plugin says stays as it is.
fn update_failure(reason: &str) -> String {
    let reason = match reason {
        "timeout" => return UPDATE_SERVER_DOWN.into(),
        UPDATE_RUNNING => return UPDATE_RUNNING.into(),
        "stalled" => "Der Download kam nicht weiter.",
        other => other,
    };
    format!("Das Update hat nicht geklappt: {reason}")
}

#[tauri::command]
pub fn launcher_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command]
pub async fn check_launcher_update(app: AppHandle) -> AppResult<UpdateCheck> {
    let available = search(&app).await?.map(|pending| flow::PendingUpdate::version(&pending));
    Ok(UpdateCheck { current: launcher_version(app), available })
}

/// "Jetzt installieren". On success the installer ends the launcher and starts the new one.
#[tauri::command]
pub async fn install_launcher_update(
    app: AppHandle,
    state: State<'_, AppState>,
    gate: State<'_, Arc<Gate>>,
) -> AppResult<()> {
    let _only_one = claim_install(&state.update, &gate)?;
    refuse_while_busy(&state)?;
    let pending = search(&app).await?.ok_or_else(|| AppError::new(NO_UPDATE))?;
    // A running sync ends first and none starts while the update runs.
    let _hold = state.account.hold_sync().await;
    // Asked again after the waiting: a game or a download may have started meanwhile. Holding the
    // launch slot also covers a game that is just starting, and lets none start until we are done.
    refuse_while_busy(&state)?;
    let _no_start = state.launch.try_reserve().ok_or_else(|| AppError::new(UPDATE_GAME_RUNNING))?;
    flow::install_now(&pending, &TauriUi(app.clone()), &gate, &FileAttempts::new(&app), now())
        .await
        .map_err(|error| AppError::new(update_failure(&error)))
}

/// The main window's page waits for this before it builds anything (src/main.ts).
#[tauri::command]
pub async fn wait_for_startup(gate: State<'_, Arc<Gate>>) -> Result<(), String> {
    gate.wait_open().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_install_click_is_refused_at_once() {
        let (slot, gate) = (LaunchSlot::default(), Gate::new());
        gate.set(Phase::Open);
        // The first click is still searching: the gate is open, the slot is taken.
        let first = claim_install(&slot, &gate).ok().unwrap();
        assert_eq!(claim_install(&slot, &gate).err().unwrap().0, "Das Update läuft schon.");
        // It failed: the next click may try.
        drop(first);
        assert!(claim_install(&slot, &gate).is_ok());
        // The update of the start is running.
        gate.set(Phase::Updating);
        assert_eq!(claim_install(&slot, &gate).err().unwrap().0, "Das Update läuft schon.");
    }

    #[test]
    fn update_failures_are_told_in_german() {
        assert_eq!(update_failure("stalled"), "Das Update hat nicht geklappt: Der Download kam nicht weiter.");
        assert_eq!(update_failure("timeout"), UPDATE_SERVER_DOWN);
        assert_eq!(update_failure(UPDATE_RUNNING), "Das Update läuft schon.");
        assert_eq!(update_failure("signature mismatch"), "Das Update hat nicht geklappt: signature mismatch");
    }

    #[test]
    fn updater_config_matches_the_design() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        let updater = &conf["plugins"]["updater"];
        assert_eq!(
            updater["endpoints"],
            serde_json::json!(["https://downloads.gamenest.cc/launcher/latest.json"])
        );
        assert_eq!(updater["windows"]["installMode"], "passive");
        // base64 of "untrusted comment: minisign public key": never the private key.
        assert!(updater["pubkey"]
            .as_str()
            .unwrap()
            .starts_with("dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBr"));
        assert_eq!(conf["bundle"]["createUpdaterArtifacts"], true);
        assert_eq!(conf["bundle"]["windows"]["nsis"]["installMode"], "currentUser");
    }

    /// The version in latest.json must be the one in the signature's trusted comment: otherwise
    /// the server could announce "9.9.9" with an old signed installer and force it on everyone.
    #[test]
    fn updater_requires_the_signed_version() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        assert_eq!(conf["plugins"]["updater"]["requireSignedVersion"], true);
    }
}
