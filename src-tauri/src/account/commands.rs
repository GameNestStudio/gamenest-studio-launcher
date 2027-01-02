//! Tauri commands for the account. The window never talks to the server itself.
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use super::service::{website_url, AccountStatus, KnownAccount};
use super::social::{FriendsOverview, ProfileImage, ProfileView, SearchHit};
use crate::error::{AppError, AppResult};
use crate::settings::Settings;
use crate::state::{AppState, LibraryEntry};

#[tauri::command]
pub fn account_status(state: State<'_, AppState>) -> AccountStatus {
    state.account.status()
}

/// Also adds another account. While an account is active, refused while a game runs.
#[tauri::command]
pub async fn login(state: State<'_, AppState>, email: String, password: String) -> AppResult<AccountStatus> {
    let account = state.account.clone();
    // Asked again right before the swap: a game may start while the sign-in waits.
    let game_running = || state.running.lock().unwrap().is_some();
    account.login(email.trim(), &password, game_running).await
}

/// Saved in settings.json first, so it survives a restart.
#[tauri::command]
pub fn set_offline_mode(state: State<'_, AppState>, on: bool) -> AppResult<AccountStatus> {
    // Held until the service knows too, so two changes cannot end up apart.
    let mut settings = state.settings.lock().unwrap();
    let changed = Settings { offline_mode: on, ..settings.clone() };
    crate::settings::save(state.paths.root(), &changed)?;
    *settings = changed;
    Ok(state.account.set_offline_mode(on))
}

/// `Err("UNSENT")`: playtime is still waiting to be sent; the window asks before `force`.
/// Refused while a game runs.
#[tauri::command]
pub async fn logout(state: State<'_, AppState>, force: bool) -> AppResult<()> {
    let account = state.account.clone();
    // Asked again right before the copy goes: a game may start while the logout waits.
    let game_running = || state.running.lock().unwrap().is_some();
    account.logout(force, game_running).await
}

/// The accounts remembered on this PC, the active one first.
#[tauri::command]
pub fn list_accounts(state: State<'_, AppState>) -> Vec<KnownAccount> {
    state.account.accounts()
}

/// `Err("SIGN_IN_AGAIN")`: the account's sign-in is gone; the window asks for the password.
/// Refused while a game runs.
#[tauri::command]
pub async fn switch_account(state: State<'_, AppState>, user_id: String) -> AppResult<AccountStatus> {
    let account = state.account.clone();
    // Asked again right before the swap: a game may start while the switch waits.
    let game_running = || state.running.lock().unwrap().is_some();
    account.switch_account(&user_id, game_running).await
}

/// `Err("UNSENT")`: the account still has playtime to send; the window asks before `force`.
#[tauri::command]
pub async fn forget_account(state: State<'_, AppState>, user_id: String, force: bool) -> AppResult<()> {
    let account = state.account.clone();
    account.forget_account(&user_id, force).await
}

#[tauri::command]
pub async fn sync_now(state: State<'_, AppState>) -> AppResult<Vec<LibraryEntry>> {
    let account = state.account.clone();
    account.sync_now().await
}

#[tauri::command]
pub async fn get_profile(state: State<'_, AppState>, username: String) -> AppResult<ProfileView> {
    let account = state.account.clone();
    account.get_profile(&username).await
}

#[tauri::command]
pub async fn set_profile_visibility(state: State<'_, AppState>, value: String) -> AppResult<()> {
    let account = state.account.clone();
    account.set_visibility(&value).await
}

/// `data` is the base64 of a picture the window already shrunk; answers the new version.
#[tauri::command]
pub async fn set_profile_image(state: State<'_, AppState>, kind: String, data: String) -> AppResult<i64> {
    let account = state.account.clone();
    account.set_image(&kind, &data).await
}

#[tauri::command]
pub async fn remove_profile_image(state: State<'_, AppState>, kind: String) -> AppResult<()> {
    let account = state.account.clone();
    account.remove_image(&kind).await
}

#[tauri::command]
pub async fn get_profile_image(state: State<'_, AppState>, user_id: String, kind: String) -> AppResult<Option<ProfileImage>> {
    let account = state.account.clone();
    account.profile_image(&user_id, &kind).await
}

#[tauri::command]
pub async fn get_friends(state: State<'_, AppState>) -> AppResult<FriendsOverview> {
    let account = state.account.clone();
    account.friends().await
}

#[tauri::command]
pub async fn search_players(state: State<'_, AppState>, query: String) -> AppResult<Vec<SearchHit>> {
    let account = state.account.clone();
    account.search(&query).await
}

/// `action`: request, accept, decline, cancel or remove. Request answers the new relation.
#[tauri::command]
pub async fn friend_action(state: State<'_, AppState>, username: String, action: String) -> AppResult<Option<String>> {
    let account = state.account.clone();
    account.friend_action(&username, &action).await
}

/// `none` or `requested`: whether this account asked for access to the games.
#[tauri::command]
pub async fn games_access(state: State<'_, AppState>) -> AppResult<String> {
    let account = state.account.clone();
    account.games_access().await
}

#[tauri::command]
pub async fn request_games_access(state: State<'_, AppState>) -> AppResult<String> {
    let account = state.account.clone();
    account.request_games_access().await
}

/// Opens one of the three pages on gamenest.cc (sign-up, password reset, rules) in the browser. Nothing else.
#[tauri::command]
pub fn open_website(app: AppHandle, page: String) -> AppResult<()> {
    let url = website_url(&page).ok_or_else(|| AppError::new("Unbekannte Seite."))?;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|error| AppError::new(format!("Der Browser ließ sich nicht öffnen: {error}")))
}
