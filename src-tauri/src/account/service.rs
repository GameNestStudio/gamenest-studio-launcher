//! The account as the launcher uses it: signed in or not, the library, claims and play sessions.
//! Everything goes into the local copy first and reaches the server in the background.
//! Several accounts can be remembered on this PC; only the active one talks to the server, the
//! others sleep with their folder and their saved sign-in.

use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use super::access;
use super::api::ApiError;
use super::auth::Auth;
use super::social::{self, FriendAction, FriendsOverview, ProfileImage, ProfileView, SearchHit};
use super::store::{
    forget_remembered, import_items, load_remembered, play_sessions, remove_sleeping, sleeping_pending,
    upsert_remembered, AccountInfo, LocalAccount, Pending,
};
use super::sync::{sync, SyncReport};
use crate::error::{AppError, AppResult, SIGN_IN_AGAIN, UNSENT};
use crate::state::{LibraryEntry, LIBRARY_FILE};
use crate::storage::{load_json, now_iso};

/// The library from before accounts, after its import. Never read again.
pub const OLD_LIBRARY_FILE: &str = "library-before-accounts.json";

pub const SIGN_IN_FIRST: &str = "Bitte melde dich zuerst an.";

pub const GAME_RUNNING: &str = "Beende zuerst das laufende Spiel, dann kannst du dich abmelden.";

pub const SWITCH_GAME_RUNNING: &str = "Beende zuerst das laufende Spiel, dann kannst du das Konto wechseln.";

pub const OFFLINE_MODE: &str = "Du bist im Offline-Modus.";

pub const SIGN_IN_NEEDS_ONLINE: &str = "Zum Anmelden musst du online sein.";

pub const NOT_REMEMBERED: &str = "Dieses Konto ist auf diesem PC nicht gemerkt.";

pub const FORGET_ACTIVE: &str = "Das angemeldete Konto entfernst du mit „Abmelden“.";

/// How long a game start waits for the access token before it starts without.
const ACCESS_TIMEOUT: Duration = Duration::from_secs(10);

/// How often the launcher syncs on its own (and retries after being offline).
const SYNC_EVERY: Duration = Duration::from_secs(5 * 60);

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountStatus {
    pub signed_in: bool,
    pub username: Option<String>,
    pub member_since: Option<String>,
    pub online: bool,
    /// Switched on by the player: nothing goes to the GameNest server.
    pub offline_mode: bool,
    /// Entries not yet on the server.
    pub pending: usize,
}

/// An account remembered on this PC, as the account switcher shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KnownAccount {
    pub user_id: String,
    pub email: String,
    pub username: Option<String>,
    pub active: bool,
    /// It has a saved sign-in (or the Credential Manager cannot tell).
    pub can_switch: bool,
    /// Entries not yet on the server.
    pub pending: usize,
}

/// The longest base64 text a profile picture may have; longer never goes to the server.
const MAX_IMAGE_BASE64: usize = 700_000;
const IMAGE_TOO_LARGE: &str = "Das Bild ist zu groß.";

/// The only pages the launcher opens in the browser.
pub fn website_url(page: &str) -> Option<&'static str> {
    match page {
        "signup" => Some("https://www.gamenest.cc/signup"),
        "reset" => Some("https://www.gamenest.cc/reset"),
        "rules" => Some("https://www.gamenest.cc/legal/rules"),
        _ => None,
    }
}

pub struct AccountService {
    auth: Auth,
    root: PathBuf,
    /// The active account's copy.
    local: Mutex<Option<LocalAccount>>,
    online: AtomicBool,
    /// See `AccountStatus::offline_mode`.
    offline_mode: AtomicBool,
    /// One sync at a time. Everything that changes the active account or removes one (boot,
    /// login, logout, switch, forget, a forced sign-out) holds it from start to end too.
    ///
    /// Lock order: `syncing`, then `local`, then the session lock inside `Auth`. `local` is a
    /// plain mutex held only for a moment and never across an `await`, so never while waiting
    /// for `Auth`; `Auth` never takes the other two. `hold_sync` lends it to the launcher update,
    /// which changes no account.
    syncing: tokio::sync::Mutex<()>,
    /// Goes up when a change of the active account ends. A `SignedOut` answer to a call that
    /// started in an earlier turn is stale and signs no one out.
    turn: AtomicU64,
    /// Wakes the background loop for an early sync (after a claim or a game).
    wake: tokio::sync::Notify,
    app: OnceLock<AppHandle>,
    last_status: Mutex<Option<AccountStatus>>,
    /// The status at every `publish`, for tests: they run without a window.
    #[cfg(test)]
    published: Mutex<Vec<AccountStatus>>,
}

/// Held for a change of the active account: `syncing` throughout, a new turn at the end.
struct Change<'a> {
    _syncing: tokio::sync::MutexGuard<'a, ()>,
    turn: &'a AtomicU64,
}

impl Drop for Change<'_> {
    fn drop(&mut self) {
        // Runs before the fields drop, so the new turn is there before `syncing` is free.
        self.turn.fetch_add(1, Ordering::SeqCst);
    }
}

impl AccountService {
    pub fn new(mut auth: Auth, root: PathBuf, offline_mode: bool) -> Self {
        let local = LocalAccount::load_current(&root);
        if let Some(account) = &local {
            let user_id = &account.info.user_id;
            // Before anything reads the Credential Manager: the entry of 0.6.0 moves to this
            // account's name. A failure keeps it, and `boot` signs in with it.
            let _ = auth.adopt_legacy(user_id);
            // A window call before `boot` (friends poll, profile) renews this account's saved
            // sign-in instead of finding no one signed in.
            auth.start_with(user_id);
        }
        Self {
            local: Mutex::new(local),
            auth,
            root,
            online: AtomicBool::new(true),
            offline_mode: AtomicBool::new(offline_mode),
            syncing: tokio::sync::Mutex::new(()),
            turn: AtomicU64::new(0),
            wake: tokio::sync::Notify::new(),
            app: OnceLock::new(),
            last_status: Mutex::new(None),
            #[cfg(test)]
            published: Mutex::new(Vec::new()),
        }
    }

    /// Restores the sign-in and syncs in the background, then every five minutes or when woken.
    pub fn start(self: &Arc<Self>, app: AppHandle) {
        let _ = self.app.set(app);
        let service = self.clone();
        tauri::async_runtime::spawn(async move {
            service.boot().await;
            loop {
                let _ = tokio::time::timeout(SYNC_EVERY, service.wake.notified()).await;
                if service.status().signed_in {
                    let _ = service.sync_once().await;
                }
            }
        });
    }

    /// The start: the saved sign-in decides whether the local copy stays active.
    pub async fn boot(&self) {
        let _change = self.change().await;
        let current = self.local().as_ref().map(|account| account.info.clone());
        // Listed also when there is no remembered.json yet (first start after 0.6.0). A list that
        // cannot be read stays as it is; the start goes on.
        if let Some(info) = &current {
            if let Err(error) = upsert_remembered(&self.root, info, false) {
                eprintln!("remembered accounts: {error}");
            }
        }
        if self.offline() {
            // The copy stays without asking the server, unless no sign-in is saved for it. (The
            // entry of 0.6.0, moved at construction, counts if moving it failed.)
            if let Some(info) = &current {
                if self.auth.has_token(&info.user_id) || self.auth.has_legacy() {
                    self.auth.park(&info.user_id).await;
                } else {
                    self.signed_out_locked(&info.user_id, self.turn.load(Ordering::SeqCst)).await;
                }
            }
            self.publish();
            return;
        }
        let restored = match &current {
            Some(info) => {
                if !self.auth.has_token(&info.user_id) && self.auth.has_legacy() {
                    // Moving the entry of 0.6.0 failed: this run signs in with it, and it stays
                    // for the next start to try again.
                    self.auth.restore_legacy().await
                } else {
                    self.auth.restore(&info.user_id).await
                }
            }
            None => self.auth.restore_legacy().await,
        };
        match restored {
            Ok(Some(signed_in)) => {
                self.online.store(true, Ordering::SeqCst);
                if current.as_ref().map(|info| info.user_id.as_str()) != Some(signed_in.user_id.as_str()) {
                    let info = AccountInfo { user_id: signed_in.user_id, email: signed_in.email, username: None, member_since: None };
                    if self.take_over(info, |_| Ok(())).await.is_err() {
                        self.publish();
                        return;
                    }
                }
                let _ = self.sync_locked().await;
            }
            // Signed out without the player asking: the copy sleeps with its unsent entries.
            Ok(None) | Err(ApiError::SignedOut) => {
                if let Some(info) = &current {
                    self.signed_out_locked(&info.user_id, self.turn.load(Ordering::SeqCst)).await;
                }
            }
            // Offline, a server error or a Credential Manager that cannot be read: play with the
            // copy, the background loop tries again.
            Err(_) => self.online.store(false, Ordering::SeqCst),
        }
        self.publish();
    }

    /// Also "Anderes Konto hinzufügen": the active account stays active until this sign-in
    /// worked, then it sleeps, as with a switch. An account signed in again gets its copy back.
    /// So while an account is active, refused while a game runs, like a switch: the game's
    /// playtime would go to the new account. `game_running` is asked at the start, again once the
    /// lock is held and once more after signing in, since a game may start meanwhile. Then the new
    /// account stays remembered, sleeping with its saved sign-in, and the active one stays. A first
    /// sign-in, with no account active, is not refused.
    pub async fn login(&self, email: &str, password: &str, game_running: impl Fn() -> bool) -> AppResult<AccountStatus> {
        let refused = || self.current_id().is_some() && game_running();
        if refused() {
            return Err(AppError::new(SWITCH_GAME_RUNNING));
        }
        let _change = self.change().await;
        // Asked with the lock held: the player may have gone offline while this waited.
        if self.offline() {
            return Err(AppError::new(SIGN_IN_NEEDS_ONLINE));
        }
        if refused() {
            return Err(AppError::new(SWITCH_GAME_RUNNING));
        }
        let signed_in = self.auth.sign_in(email, password).await?;
        self.online.store(true, Ordering::SeqCst);
        let info = AccountInfo { user_id: signed_in.user_id, email: signed_in.email, username: None, member_since: None };
        // A game started while signing in: the slot goes back, the copy never moved. No await
        // between this check and the copy moving (at the start of `take_over`).
        if refused() {
            let _ = upsert_remembered(&self.root, &info, false);
            if let Some(previous) = self.current_id() {
                self.auth.park(&previous).await;
            }
            return Err(AppError::new(SWITCH_GAME_RUNNING));
        }
        if let Err(error) = self.take_over(info, |account| self.import_old_library(account)).await {
            self.publish();
            return Err(error);
        }
        let _ = self.sync_locked().await;
        self.publish();
        Ok(self.status())
    }

    /// Refused while a game runs: its playtime would have no account to go to. `game_running` is
    /// asked at the start, again once the lock is held and once more after the pending send,
    /// since a game may start while the logout waits. With entries still unsent, one more try to
    /// send them first; if some remain, `UNSENT` unless `force`. Then the account leaves this PC:
    /// list entry, folder and saved sign-in. Installed games stay.
    pub async fn logout(&self, force: bool, game_running: impl Fn() -> bool) -> AppResult<()> {
        if game_running() {
            return Err(AppError::new(GAME_RUNNING));
        }
        let _change = self.change().await;
        // Waiting for the lock may have taken a while. No await between the last of these checks
        // and the copy going.
        if game_running() {
            return Err(AppError::new(GAME_RUNNING));
        }
        if !force && self.pending() > 0 {
            let _ = self.sync_locked().await;
            if game_running() {
                return Err(AppError::new(GAME_RUNNING));
            }
            if self.pending() > 0 {
                return Err(AppError::new(UNSENT));
            }
        }
        let account = self.local().take();
        if let Some(account) = account {
            let _ = forget_remembered(&self.root, &account.info.user_id);
            let _ = account.close(false);
        }
        let result = self.end_sign_in().await;
        self.publish();
        result
    }

    /// The remembered accounts: the active one first, then the sleeping ones, last used first.
    pub fn accounts(&self) -> Vec<KnownAccount> {
        let active = self.local().as_ref().map(|account| (account.info.clone(), account.queue.len()));
        let remembered = load_remembered(&self.root);
        let mut accounts = Vec::with_capacity(remembered.len() + 1);
        if let Some((info, pending)) = &active {
            // Right after a sign-in the copy has no name yet; the list may know it.
            let listed = remembered.iter().find(|entry| entry.info.user_id == info.user_id);
            accounts.push(KnownAccount {
                user_id: info.user_id.clone(),
                email: info.email.clone(),
                username: info.username.clone().or_else(|| listed.and_then(|entry| entry.info.username.clone())),
                active: true,
                can_switch: self.auth.has_token(&info.user_id),
                pending: *pending,
            });
        }
        let active_id = active.map(|(info, _)| info.user_id);
        for entry in remembered {
            if active_id.as_ref() == Some(&entry.info.user_id) {
                continue;
            }
            accounts.push(KnownAccount {
                can_switch: self.auth.has_token(&entry.info.user_id),
                pending: sleeping_pending(&self.root, &entry.info.user_id),
                user_id: entry.info.user_id,
                email: entry.info.email,
                username: entry.info.username,
                active: false,
            });
        }
        accounts
    }

    /// Makes a remembered account the active one. Refused while a game runs: `game_running` is
    /// asked at the start, again once the lock is held and the pending send is done, and once more
    /// before the copy moves, since a game may start while the switch waits. The active account
    /// tries once to send what is pending; what stays, stays in its folder. Without a connection
    /// the switch happens anyway, with the copy on this PC. A sign-in that ended for good answers
    /// `SIGN_IN_AGAIN` (its entry is cleared, it stays listed) and changes nothing else.
    pub async fn switch_account(&self, user_id: &str, game_running: impl Fn() -> bool) -> AppResult<AccountStatus> {
        if game_running() {
            return Err(AppError::new(SWITCH_GAME_RUNNING));
        }
        let _change = self.change().await;
        if self.current_id().as_deref() == Some(user_id) {
            return Ok(self.status());
        }
        let chosen = load_remembered(&self.root).into_iter().find(|entry| entry.info.user_id == user_id);
        let Some(chosen) = chosen else { return Err(AppError::new(NOT_REMEMBERED)) };
        if self.pending() > 0 {
            let _ = self.sync_locked().await;
        }
        // Asked again with the lock held and the pending send done; `auth.switch` follows at once.
        if game_running() {
            return Err(AppError::new(SWITCH_GAME_RUNNING));
        }
        // `None`: offline mode, the server is not asked and `online` stays as it is.
        let online = if self.offline() {
            // An unreadable store changes nothing, as online.
            if !self.auth.saved_sign_in(user_id)? {
                return Err(AppError::new(SIGN_IN_AGAIN));
            }
            self.auth.park(user_id).await;
            None
        } else {
            match self.auth.switch(user_id).await {
                Ok(_) => Some(true),
                Err(ApiError::Offline) => Some(false),
                Err(ApiError::SignedOut) => return Err(AppError::new(SIGN_IN_AGAIN)),
                Err(error) => return Err(error.into()),
            }
        };
        // A game started while the chosen account signed in over the network: the slot goes back,
        // the copy never moved. No await between this check and the copy moving (at the start of
        // `take_over`).
        if game_running() {
            if let Some(previous) = self.current_id() {
                self.auth.park(&previous).await;
            }
            return Err(AppError::new(SWITCH_GAME_RUNNING));
        }
        if let Some(online) = online {
            self.online.store(online, Ordering::SeqCst);
        }
        if let Err(error) = self.take_over(chosen.info, |_| Ok(())).await {
            self.publish();
            return Err(error);
        }
        if online == Some(true) {
            let _ = self.sync_locked().await;
        }
        self.publish();
        Ok(self.status())
    }

    /// Removes a sleeping account from this PC: its session on the server if it can, its saved
    /// sign-in, its folder (with unsent entries: `UNSENT` unless `force`) and its list entry.
    pub async fn forget_account(&self, user_id: &str, force: bool) -> AppResult<()> {
        let _one_at_a_time = self.syncing.lock().await;
        if self.current_id().as_deref() == Some(user_id) {
            return Err(AppError::new(FORGET_ACTIVE));
        }
        if !load_remembered(&self.root).iter().any(|entry| entry.info.user_id == user_id) {
            return Err(AppError::new(NOT_REMEMBERED));
        }
        if !force && sleeping_pending(&self.root, user_id) > 0 {
            return Err(AppError::new(UNSENT));
        }
        self.auth.forget(user_id, !self.offline()).await?;
        remove_sleeping(&self.root, user_id)?;
        forget_remembered(&self.root, user_id)
    }

    pub async fn sync_now(&self) -> AppResult<Vec<LibraryEntry>> {
        if !self.status().signed_in {
            return Err(AppError::new(SIGN_IN_FIRST));
        }
        if self.offline() {
            return Err(AppError::new(OFFLINE_MODE));
        }
        self.sync_once().await?;
        Ok(self.library())
    }

    /// Account id and name from the local copy, without the network.
    pub fn identity(&self) -> Option<(String, Option<String>)> {
        self.local().as_ref().map(|account| (account.info.user_id.clone(), account.info.username.clone()))
    }

    /// (access token, account id) for a game that signs in with the account; `None` when the
    /// token cannot be had (offline, offline mode, signed out). Never logged.
    pub async fn access_token(&self) -> Option<(String, String)> {
        if self.offline() {
            return None;
        }
        tokio::time::timeout(ACCESS_TIMEOUT, self.auth.access()).await.ok()?.ok()
    }

    pub fn status(&self) -> AccountStatus {
        let online = self.online.load(Ordering::SeqCst);
        let offline_mode = self.offline();
        match self.local().as_ref() {
            Some(account) => AccountStatus {
                signed_in: true,
                username: account.info.username.clone(),
                member_since: account.info.member_since.clone(),
                online,
                offline_mode,
                pending: account.queue.len(),
            },
            None => AccountStatus { signed_in: false, username: None, member_since: None, online, offline_mode, pending: 0 },
        }
    }

    /// The player's switch. While on, nothing goes to the GameNest server; turning it off syncs
    /// at once. The caller saves it in settings.json.
    pub fn set_offline_mode(&self, on: bool) -> AccountStatus {
        self.offline_mode.store(on, Ordering::SeqCst);
        if !on {
            self.wake.notify_one();
        }
        self.publish();
        self.status()
    }

    /// Signed out: empty.
    pub fn library(&self) -> Vec<LibraryEntry> {
        self.local().as_ref().map(LocalAccount::library).unwrap_or_default()
    }

    /// "Holen": the game joins the library at once and reaches the server in the background.
    pub fn claim(&self, game_id: &str) -> AppResult<Vec<LibraryEntry>> {
        {
            let mut local = self.local();
            let account = local.as_mut().ok_or_else(|| AppError::new(SIGN_IN_FIRST))?;
            if !account.library().iter().any(|entry| entry.game_id == game_id) {
                account.push(vec![Pending::Add { game_id: game_id.to_string(), at: now_iso() }])?;
            }
        }
        self.wake.notify_one();
        self.publish();
        Ok(self.library())
    }

    /// Books a finished game: queued, in the library view at once, sent in the background.
    pub fn record_play(&self, game_id: &str, started_at: DateTime<Utc>, duration: Duration) -> Option<LibraryEntry> {
        let entry = {
            let mut local = self.local();
            let account = local.as_mut()?;
            // Even if saving fails, the entry stays in memory and is sent this run.
            let _ = account.push(play_sessions(game_id, started_at, duration));
            account.library().into_iter().find(|entry| entry.game_id == game_id)
        };
        self.wake.notify_one();
        self.publish();
        entry
    }

    /// For the launcher update: waits for a running sync, and none starts while this is held.
    pub async fn hold_sync(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.syncing.lock().await
    }

    async fn sync_once(&self) -> Result<SyncReport, ApiError> {
        let _one_at_a_time = self.syncing.lock().await;
        self.restore_unmoved_locked().await?;
        self.sync_locked().await
    }

    /// The entry of 0.6.0 that could not be moved, while this run has not signed anyone in with it
    /// yet (after a start in offline mode, or without a connection).
    async fn sign_in_unmoved(&self) -> bool {
        let Some(user_id) = self.current_id() else { return false };
        !self.auth.has_token(&user_id) && self.auth.has_legacy() && !self.auth.has_session(&user_id).await
    }

    /// Does what `boot` does with such an entry, once: signs in with it, and the account the
    /// server names becomes the current one. The caller holds `syncing`.
    async fn restore_unmoved_locked(&self) -> Result<(), ApiError> {
        if self.offline() || !self.sign_in_unmoved().await {
            return Ok(());
        }
        let turn = self.turn.load(Ordering::SeqCst);
        let Some(user_id) = self.current_id() else { return Ok(()) };
        let result = match self.auth.restore_legacy().await {
            Ok(Some(signed_in)) if signed_in.user_id != user_id => {
                let info = AccountInfo { user_id: signed_in.user_id, email: signed_in.email, username: None, member_since: None };
                let taken = self.take_over(info, |_| Ok(())).await;
                if taken.is_ok() {
                    self.turn.fetch_add(1, Ordering::SeqCst);
                }
                taken.map_err(|error| ApiError::Local(error.0))
            }
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(ApiError::SignedOut),
            Err(error) => Err(error),
        };
        match &result {
            Ok(()) => return result,
            Err(ApiError::Offline) => self.online.store(false, Ordering::SeqCst),
            Err(ApiError::SignedOut) => {
                self.signed_out_locked(&user_id, turn).await;
            }
            Err(_) => {}
        }
        self.publish();
        result
    }

    /// One sync of the active copy, for a caller that holds `syncing`.
    async fn sync_locked(&self) -> Result<SyncReport, ApiError> {
        // An unmoved 0.6.0 entry: nothing to send with until `sync_once` signed in with it. A
        // send before a logout or a switch must not change the account, nor sign it out.
        if self.offline() || self.sign_in_unmoved().await {
            return Ok(SyncReport::default());
        }
        let turn = self.turn.load(Ordering::SeqCst);
        let user_id = self.current_id();
        let result = sync(&self.auth, &self.local).await;
        match &result {
            Ok(_) => {
                self.online.store(true, Ordering::SeqCst);
                // Keeps the name in the account list fresh.
                let info = self.local().as_ref().map(|account| account.info.clone());
                if let Some(info) = info {
                    let _ = upsert_remembered(&self.root, &info, false);
                }
            }
            Err(ApiError::Offline) => self.online.store(false, Ordering::SeqCst),
            // The account is gone (deleted, or its sign-in ended for good).
            Err(ApiError::SignedOut) => {
                if let Some(user_id) = user_id {
                    self.signed_out_locked(&user_id, turn).await;
                }
            }
            Err(_) => {}
        }
        self.publish();
        result
    }

    /// One call to the server for the signed-in account (profiles, pictures, friends). Not signed
    /// in: refused without a request. The status goes to the window only when it changed: these
    /// calls run for every picture and every friends poll.
    async fn server_call<'s, T, F, Fut>(&'s self, call: F) -> AppResult<T>
    where
        F: FnOnce(&'s Auth, String) -> Fut,
        Fut: Future<Output = Result<T, ApiError>> + 's,
    {
        // Else a call right after going online would find no saved sign-in and sign out.
        if !self.offline() && self.sign_in_unmoved().await {
            let _one_at_a_time = self.syncing.lock().await;
            self.restore_unmoved_locked().await.map_err(social::social_error)?;
        }
        let turn = self.turn.load(Ordering::SeqCst);
        let Some(user_id) = self.current_id() else { return Err(AppError::new(SIGN_IN_FIRST)) };
        if self.offline() {
            return Err(AppError::new(OFFLINE_MODE));
        }
        let result = call(&self.auth, user_id.clone()).await;
        let mut changed = false;
        match &result {
            Ok(_) => changed = !self.online.swap(true, Ordering::SeqCst),
            Err(ApiError::Offline) => changed = self.online.swap(false, Ordering::SeqCst),
            // The account is gone - unless the player switched, signed out or in meanwhile.
            Err(ApiError::SignedOut) => changed = self.signed_out(&user_id, turn).await,
            Err(_) => {}
        }
        if changed {
            self.publish();
        }
        result.map_err(social::social_error)
    }

    pub async fn get_profile(&self, username: &str) -> AppResult<ProfileView> {
        social::check_username(username)?;
        self.server_call(|auth, me| async move { social::profile_view(auth, &me, username).await }).await
    }

    pub async fn set_visibility(&self, value: &str) -> AppResult<()> {
        let value = social::check_visibility(value)?;
        self.server_call(|auth, me| async move { social::set_visibility(auth, &me, value).await }).await
    }

    /// `data` is the base64 of an already shrunk picture.
    pub async fn set_image(&self, kind: &str, data: &str) -> AppResult<i64> {
        let kind = social::check_kind(kind)?;
        if data.len() > MAX_IMAGE_BASE64 {
            return Err(AppError::new(IMAGE_TOO_LARGE));
        }
        self.server_call(|auth, me| async move { social::set_image(auth, &me, kind, data).await }).await
    }

    pub async fn remove_image(&self, kind: &str) -> AppResult<()> {
        let kind = social::check_kind(kind)?;
        self.server_call(|auth, me| async move { social::remove_image(auth, &me, kind).await }).await
    }

    pub async fn profile_image(&self, owner_id: &str, kind: &str) -> AppResult<Option<ProfileImage>> {
        social::check_user_id(owner_id)?;
        let kind = social::check_kind(kind)?;
        self.server_call(|auth, me| async move { social::image(auth, &me, owner_id, kind).await }).await
    }

    pub async fn friends(&self) -> AppResult<FriendsOverview> {
        self.server_call(|auth, me| async move { social::friends_overview(auth, &me).await }).await
    }

    pub async fn search(&self, query: &str) -> AppResult<Vec<SearchHit>> {
        self.server_call(|auth, me| async move { social::search(auth, &me, query).await }).await
    }

    pub async fn friend_action(&self, username: &str, action: &str) -> AppResult<Option<String>> {
        social::check_username(username)?;
        let action = FriendAction::parse(action)?;
        self.server_call(|auth, me| async move { social::friend_action(auth, &me, username, action).await }).await
    }

    pub async fn games_access(&self) -> AppResult<String> {
        self.server_call(|auth, me| async move { access::games_access(auth, &me).await }).await
    }

    pub async fn request_games_access(&self) -> AppResult<String> {
        self.server_call(|auth, me| async move { access::request_games_access(auth, &me).await }).await
    }

    /// `library.json` from before accounts goes into the queue once, then is put aside.
    fn import_old_library(&self, account: &mut LocalAccount) -> AppResult<()> {
        let old_file = self.root.join(LIBRARY_FILE);
        if !old_file.exists() {
            return Ok(());
        }
        let old: Vec<LibraryEntry> = load_json(&old_file);
        account.push(import_items(&old))?;
        std::fs::rename(&old_file, self.root.join(OLD_LIBRARY_FILE))?;
        Ok(())
    }

    fn offline(&self) -> bool {
        self.offline_mode.load(Ordering::SeqCst)
    }

    fn pending(&self) -> usize {
        self.local().as_ref().map_or(0, |account| account.queue.len())
    }

    fn current_id(&self) -> Option<String> {
        self.local().as_ref().map(|account| account.info.user_id.clone())
    }

    /// Starts a change of the active account (see `syncing` and `turn`).
    async fn change(&self) -> Change<'_> {
        Change { _syncing: self.syncing.lock().await, turn: &self.turn }
    }

    /// After the slot moved to `info`'s account: its copy becomes the current one, `prepare`d
    /// before it counts. The previous copy sleeps and stays in the list (also without a
    /// remembered.json yet, as after 0.6.0). The same account signed in again just gets its copy
    /// opened anew, and the window is told at once. If the new copy cannot be opened, the previous
    /// one stays and so does its account in the slot. The caller holds `syncing`.
    async fn take_over(&self, info: AccountInfo, prepare: impl FnOnce(&mut LocalAccount) -> AppResult<()>) -> AppResult<()> {
        let result = {
            let mut local = self.local();
            let previous = local.take_if(|account| account.info.user_id != info.user_id);
            if let Some(previous) = &previous {
                let _ = upsert_remembered(&self.root, &previous.info, false);
            }
            let opened = LocalAccount::open(&self.root, info).and_then(|mut account| prepare(&mut account).map(|()| account));
            match opened {
                Ok(account) => {
                    let _ = upsert_remembered(&self.root, &account.info, true);
                    *local = Some(account);
                    if let Some(previous) = previous {
                        // Its unsent entries wait in its folder until it is active again.
                        let _ = previous.sleep();
                    }
                    Ok(())
                }
                Err(error) => {
                    if previous.is_some() {
                        *local = previous;
                    }
                    Err(error)
                }
            }
        };
        match &result {
            // Another account is active: the window hears of it at once, not only after its first
            // sync, and even if its status looks like the last one (two accounts without a name
            // yet, both offline).
            Ok(()) => {
                *self.last_status.lock().unwrap_or_else(PoisonError::into_inner) = None;
                self.publish();
            }
            Err(_) => {
                if let Some(previous) = self.current_id() {
                    self.auth.park(&previous).await;
                }
            }
        }
        result
    }

    /// A `SignedOut` answer outside a sync: waits for `syncing`, like every change of the account.
    async fn signed_out(&self, user_id: &str, turn: u64) -> bool {
        let _one_at_a_time = self.syncing.lock().await;
        self.signed_out_locked(user_id, turn).await
    }

    /// The server says `user_id`'s sign-in is gone for good. Acts only on an answer from this turn
    /// while both the copy and the slot still name that account (else the player switched, signed
    /// in or out meanwhile): the copy sleeps with its unsent entries and stays in the list, its
    /// saved sign-in goes. `true` when it signed out. The caller holds `syncing`.
    async fn signed_out_locked(&self, user_id: &str, turn: u64) -> bool {
        if self.turn.load(Ordering::SeqCst) != turn || self.current_id().as_deref() != Some(user_id) {
            return false;
        }
        if self.auth.active_account().await.as_deref() != Some(user_id) {
            return false;
        }
        let Some(account) = self.local().take() else { return false };
        let _ = upsert_remembered(&self.root, &account.info, false);
        let _ = account.sleep_signed_out();
        let _ = self.end_sign_in().await;
        self.turn.fetch_add(1, Ordering::SeqCst);
        true
    }

    /// Forgets the active account's saved sign-in. In offline mode the session is dropped first,
    /// so the server is not told.
    async fn end_sign_in(&self) -> AppResult<()> {
        if self.offline() {
            if let Some(user_id) = self.auth.active_account().await {
                self.auth.park(&user_id).await;
            }
        }
        self.auth.sign_out().await
    }

    fn local(&self) -> MutexGuard<'_, Option<LocalAccount>> {
        self.local.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells the window: the library always, the account when something about it changed or
    /// another account became active (`take_over` clears `last_status`).
    fn publish(&self) {
        #[cfg(test)]
        self.published.lock().unwrap_or_else(PoisonError::into_inner).push(self.status());
        let Some(app) = self.app.get() else { return };
        if let Some(status) = self.account_news() {
            let _ = app.emit("account-changed", status);
        }
        let _ = app.emit("library-changed", self.library());
    }

    /// The status `account-changed` sends next; `None` when the window has it already.
    fn account_news(&self) -> Option<AccountStatus> {
        let status = self.status();
        let mut last = self.last_status.lock().unwrap_or_else(PoisonError::into_inner);
        if last.as_ref() == Some(&status) {
            return None;
        }
        *last = Some(status.clone());
        Some(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::api::Api;
    use crate::account::secret::{token_name, LegacyOnlyStore, MemoryStore, SecretStore, UnreadableStore, LEGACY_NAME};
    use crate::account::store::{Overview, Pending, ServerGame, SessionKind};
    use crate::settings::Settings;
    use chrono::TimeZone;
    use mockito::{Matcher, Mock, ServerGuard};
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::path::Path;
    use uuid::Uuid;

    const USER: &str = "6f1c2c1e-1111-4222-8333-944455556666";
    const OFFLINE: &str = "http://127.0.0.1:9";

    fn service(base: &str, store: &Arc<MemoryStore>, root: &Path) -> AccountService {
        let auth = Auth::new(Api::new(reqwest::Client::new(), base, "key"), store.clone());
        AccountService::new(auth, root.to_path_buf(), false)
    }

    /// Started with the offline mode already on.
    fn offline_service(base: &str, store: &Arc<MemoryStore>, root: &Path) -> AccountService {
        let auth = Auth::new(Api::new(reqwest::Client::new(), base, "key"), store.clone());
        AccountService::new(auth, root.to_path_buf(), true)
    }

    fn info() -> AccountInfo {
        AccountInfo { user_id: USER.into(), email: "spieler@example.test".into(), username: Some("leo".into()), member_since: None }
    }

    fn overview_with(game_id: &str, seconds: i64) -> Overview {
        Overview {
            games: vec![ServerGame {
                game_id: game_id.into(),
                added_at: "2026-11-01T10:00:00+00:00".into(),
                playtime_seconds: seconds,
                last_played_at: None,
                unlocked: BTreeMap::new(),
            }],
        }
    }

    fn session() -> Pending {
        Pending::Session {
            id: Uuid::new_v4(),
            game_id: "twisty-turvy".into(),
            started_at: "2026-12-06T09:00:00Z".into(),
            ended_at: "2026-12-06T09:30:00Z".into(),
            kind: SessionKind::Play,
        }
    }

    /// What a previous launcher run left on this PC.
    fn saved_account(root: &Path, overview: Overview, queue: Vec<Pending>) {
        let mut account = LocalAccount::open(root, info()).unwrap();
        account.set_overview(overview).unwrap();
        account.push(queue).unwrap();
    }

    #[tokio::test]
    async fn login_imports_old_library_once() {
        let mut server = mockito::Server::new_async().await;
        let signed_in = server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "password".into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                json!({"access_token": "access-1", "token_type": "bearer", "expires_in": 3600, "refresh_token": "refresh-1",
                       "user": {"id": USER, "email": "spieler@example.test"}})
                .to_string(),
            )
            .expect(2)
            .create_async()
            .await;
        // The server is down right after signing in: the import waits in the queue.
        server.mock("GET", "/auth/v1/health").with_status(503).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        let old = json!([{"gameId": "twisty-turvy", "addedAt": "2026-10-01T08:00:00Z", "playtimeMinutes": 90.0,
                          "lastPlayedAt": "2026-11-20T21:30:00Z", "unlocked": {"first-flip": "2026-11-20T21:00:00Z"}}]);
        std::fs::write(dir.path().join(LIBRARY_FILE), old.to_string()).unwrap();
        let store = Arc::new(MemoryStore::default());
        let service = service(&server.url(), &store, dir.path());

        let status = service.login("spieler@example.test", "geheim", no_game).await.unwrap();

        assert!(status.signed_in);
        assert!(!status.online);
        assert_eq!(status.pending, 3); // Add, Import, Unlock
        assert!(!dir.path().join(LIBRARY_FILE).exists());
        assert!(dir.path().join(OLD_LIBRARY_FILE).exists());
        assert_eq!(service.library()[0].playtime_minutes, 90.0);
        assert_eq!(store.load(&token_name(USER)).unwrap().as_deref(), Some("refresh-1"));

        service.login("spieler@example.test", "geheim", no_game).await.unwrap();

        signed_in.assert_async().await;
        assert_eq!(service.status().pending, 3);
    }

    #[tokio::test]
    async fn logout_with_unsent_queue_needs_force() {
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), vec![session()]);
        let store = Arc::new(MemoryStore::with(&token_name(USER), "refresh-1"));
        let service = service(OFFLINE, &store, dir.path());
        service.boot().await;

        let err = service.logout(false, no_game).await.unwrap_err();

        assert_eq!(err.0, UNSENT);
        assert!(service.status().signed_in);
        assert_eq!(store.load(&token_name(USER)).unwrap().as_deref(), Some("refresh-1"));

        service.logout(true, no_game).await.unwrap();

        assert!(!service.status().signed_in);
        assert_eq!(store.load(&token_name(USER)).unwrap(), None);
        assert!(!dir.path().join("accounts").join(USER).exists());
        assert!(service.accounts().is_empty());
    }

    #[tokio::test]
    async fn logout_removes_local_copy_and_token_keeps_installs() {
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), overview_with("twisty-turvy", 60), Vec::new());
        std::fs::write(dir.path().join("installs.json"), "[]").unwrap();
        std::fs::create_dir_all(dir.path().join("games").join("twisty-turvy")).unwrap();
        let store = Arc::new(MemoryStore::with(&token_name(USER), "refresh-1"));
        let service = service(OFFLINE, &store, dir.path());

        service.logout(false, no_game).await.unwrap();

        assert_eq!(service.status(), AccountStatus { signed_in: false, username: None, member_since: None, online: true, offline_mode: false, pending: 0 });
        assert!(service.library().is_empty());
        assert_eq!(store.load(&token_name(USER)).unwrap(), None);
        assert!(!dir.path().join("accounts").join(USER).exists());
        assert!(LocalAccount::load_current(dir.path()).is_none());
        assert!(dir.path().join("installs.json").exists());
        assert!(dir.path().join("games").join("twisty-turvy").exists());
    }

    #[tokio::test]
    async fn offline_start_with_saved_login_shows_cached_library() {
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), overview_with("twisty-turvy", 1800), Vec::new());
        let store = Arc::new(MemoryStore::with(&token_name(USER), "refresh-1"));
        let service = service(OFFLINE, &store, dir.path());

        service.boot().await;

        let status = service.status();
        assert!(status.signed_in);
        assert!(!status.online);
        assert_eq!(status.username.as_deref(), Some("leo"));
        assert_eq!(service.library()[0].playtime_minutes, 30.0);
        assert_eq!(store.load(&token_name(USER)).unwrap().as_deref(), Some("refresh-1"));
    }

    fn token_body(access: &str, refresh: &str, expires_in: u64) -> String {
        json!({"access_token": access, "token_type": "bearer", "expires_in": expires_in, "refresh_token": refresh,
               "user": {"id": USER, "email": "spieler@example.test"}})
        .to_string()
    }

    const DEAD_TOKEN: &str = r#"{"code":400,"error_code":"refresh_token_not_found","msg":"Invalid Refresh Token"}"#;

    #[tokio::test]
    async fn dead_saved_login_goes_to_sign_in_and_keeps_unsent() {
        let mut server = mockito::Server::new_async().await;
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .with_status(400)
            .with_header("content-type", "application/json")
            .with_body(DEAD_TOKEN)
            .create_async()
            .await;
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "password".into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(token_body("access-1", "refresh-1", 3600))
            .create_async()
            .await;
        server.mock("GET", "/auth/v1/health").with_status(503).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), overview_with("twisty-turvy", 60), vec![session()]);
        let store = Arc::new(MemoryStore::with(&token_name(USER), "refresh-dead"));
        let service = service(&server.url(), &store, dir.path());

        service.boot().await;

        assert!(!service.status().signed_in);
        assert!(service.library().is_empty());
        assert!(LocalAccount::load_current(dir.path()).is_none());
        assert_eq!(store.load(&token_name(USER)).unwrap(), None);

        // The same player signs in again (password changed on the website): the unsent playtime is back.
        let status = service.login("spieler@example.test", "neu", no_game).await.unwrap();

        assert_eq!(status.pending, 1);
        // The last server copy (1 minute) came back with it, plus the unsent 30 minutes.
        assert_eq!(service.library()[0].playtime_minutes, 31.0);
    }

    #[tokio::test]
    async fn sign_in_ending_during_sync_keeps_unsent() {
        let mut server = mockito::Server::new_async().await;
        // The start works, but the next renewal finds the sign-in ended (password changed meanwhile).
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .match_body(Matcher::Json(json!({"refresh_token": "refresh-1"})))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(token_body("access-1", "refresh-2", 0))
            .create_async()
            .await;
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .match_body(Matcher::Json(json!({"refresh_token": "refresh-2"})))
            .with_status(400)
            .with_header("content-type", "application/json")
            .with_body(DEAD_TOKEN)
            .create_async()
            .await;
        let date = Utc::now().format("%a, %d %b %Y %H:%M:%S GMT").to_string();
        server.mock("GET", "/auth/v1/health").with_status(200).with_header("date", &date).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), vec![session()]);
        let store = Arc::new(MemoryStore::with(&token_name(USER), "refresh-1"));
        let service = service(&server.url(), &store, dir.path());

        service.boot().await;

        assert!(!service.status().signed_in);
        assert_eq!(store.load(&token_name(USER)).unwrap(), None);
        assert_eq!(LocalAccount::open(dir.path(), info()).unwrap().queue.len(), 1);
    }

    #[tokio::test]
    async fn unreadable_credential_store_keeps_local_copy() {
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), overview_with("twisty-turvy", 60), vec![session()]);
        let auth = Auth::new(Api::new(reqwest::Client::new(), OFFLINE, "key"), Arc::new(UnreadableStore));
        let service = AccountService::new(auth, dir.path().to_path_buf(), false);

        service.boot().await;

        let status = service.status();
        assert!(status.signed_in);
        assert!(!status.online);
        assert_eq!(status.pending, 1);
        assert_eq!(LocalAccount::load_current(dir.path()).unwrap().queue.len(), 1);
    }

    #[tokio::test]
    async fn boot_moves_the_old_entry_to_the_current_account() {
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), Vec::new());
        let store = Arc::new(MemoryStore::with(LEGACY_NAME, "refresh-1"));
        let service = service(OFFLINE, &store, dir.path());

        service.boot().await;

        assert!(service.status().signed_in);
        assert_eq!(store.names(), [token_name(USER)]);
    }

    #[tokio::test]
    async fn logout_while_a_game_runs_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), overview_with("twisty-turvy", 60), Vec::new());
        let store = Arc::new(MemoryStore::with(&token_name(USER), "refresh-1"));
        let service = service(OFFLINE, &store, dir.path());

        let err = service.logout(true, || true).await.unwrap_err();

        assert_eq!(err.0, GAME_RUNNING);
        assert!(service.status().signed_in);
        assert_eq!(store.load(&token_name(USER)).unwrap().as_deref(), Some("refresh-1"));
    }

    #[tokio::test]
    async fn no_saved_login_means_signed_out() {
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), overview_with("twisty-turvy", 60), Vec::new());
        let store = Arc::new(MemoryStore::default());
        let service = service(OFFLINE, &store, dir.path());

        service.boot().await;

        assert!(!service.status().signed_in);
        // Signed out without asking: the account stays on this PC, its copy sleeps.
        assert!(LocalAccount::load_current(dir.path()).is_none());
        assert_eq!(service.accounts(), [LEO.known(false, false, 0)]);
        assert_eq!(games_of(dir.path(), &LEO), ["twisty-turvy"]);
    }

    #[test]
    fn record_play_lands_in_queue_and_view() {
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), overview_with("twisty-turvy", 1800), Vec::new());
        let service = service(OFFLINE, &Arc::new(MemoryStore::with(&token_name(USER), "refresh-1")), dir.path());
        let started_at = Utc.with_ymd_and_hms(2026, 12, 6, 9, 30, 0).unwrap();

        let entry = service.record_play("twisty-turvy", started_at, Duration::from_secs(30 * 60)).unwrap();

        assert_eq!(entry.playtime_minutes, 60.0);
        assert_eq!(entry.last_played_at.as_deref(), Some("2026-12-06T10:00:00Z"));
        assert_eq!(service.status().pending, 1);
        assert_eq!(LocalAccount::load_current(dir.path()).unwrap().queue.len(), 1);
    }

    #[test]
    fn record_play_while_signed_out_keeps_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let service = service(OFFLINE, &Arc::new(MemoryStore::default()), dir.path());
        let started_at = Utc.with_ymd_and_hms(2026, 12, 6, 9, 30, 0).unwrap();

        assert!(service.record_play("twisty-turvy", started_at, Duration::from_secs(60)).is_none());
        assert!(!dir.path().join("accounts").exists());
    }

    #[test]
    fn claim_while_signed_out_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let service = service(OFFLINE, &Arc::new(MemoryStore::default()), dir.path());

        let err = service.claim("twisty-turvy").unwrap_err();

        assert_eq!(err.0, "Bitte melde dich zuerst an.");
    }

    #[test]
    fn claim_queues_the_game_once() {
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), Vec::new());
        let service = service(OFFLINE, &Arc::new(MemoryStore::with(&token_name(USER), "refresh-1")), dir.path());

        let library = service.claim("twisty-turvy").unwrap();
        service.claim("twisty-turvy").unwrap();

        assert_eq!(library.len(), 1);
        assert_eq!(library[0].game_id, "twisty-turvy");
        assert_eq!(service.status().pending, 1);
    }

    /// A signed-in service whose server is unreachable: any request that goes out turns it offline.
    fn signed_in_service(dir: &Path) -> AccountService {
        saved_account(dir, Overview::default(), Vec::new());
        service(OFFLINE, &Arc::new(MemoryStore::with(&token_name(USER), "refresh-1")), dir)
    }

    #[tokio::test]
    async fn server_call_while_signed_out_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let service = service(OFFLINE, &Arc::new(MemoryStore::default()), dir.path());

        let err = service.server_call(|_, _| async { Ok::<_, ApiError>(()) }).await.unwrap_err();

        assert_eq!(err.0, SIGN_IN_FIRST);
    }

    #[tokio::test]
    async fn server_call_offline_flips_online_and_success_flips_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let service = signed_in_service(dir.path());

        let err = service.server_call(|_, _| async { Err::<(), _>(ApiError::Offline) }).await.unwrap_err();

        assert_eq!(err.0, "Keine Verbindung zum GameNest-Server.");
        assert!(!service.status().online);

        let user = service.server_call(|_, user_id| async move { Ok::<_, ApiError>(user_id) }).await.unwrap();

        assert_eq!(user, USER);
        assert!(service.status().online);
    }

    #[tokio::test]
    async fn server_call_maps_server_codes_to_player_texts() {
        let dir = tempfile::tempdir().unwrap();
        let service = signed_in_service(dir.path());

        let err = service.server_call(|_, _| async { Err::<(), _>(ApiError::Server("cannot_add_self".into())) }).await.unwrap_err();

        assert_eq!(err.0, "Das bist du selbst.");
        assert!(service.status().online);
    }

    #[tokio::test]
    async fn server_call_signed_out_by_server_ends_the_account_and_keeps_unsent() {
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), vec![session()]);
        let store = Arc::new(MemoryStore::with(&token_name(USER), "refresh-1"));
        let service = service(OFFLINE, &store, dir.path());

        let _ = service.server_call(|_, _| async { Err::<(), _>(ApiError::SignedOut) }).await.unwrap_err();

        assert!(!service.status().signed_in);
        assert_eq!(store.load(&token_name(USER)).unwrap(), None);
        assert_eq!(LocalAccount::open(dir.path(), info()).unwrap().queue.len(), 1);
    }

    #[tokio::test]
    async fn refused_inputs_never_reach_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let service = signed_in_service(dir.path());
        let too_big = "A".repeat(700_001);

        assert_eq!(service.get_profile("a b").await.unwrap_err().0, "Diesen Spieler gibt es nicht.");
        assert_eq!(service.profile_image("x&y", "avatar").await.unwrap_err().0, "Diesen Spieler gibt es nicht.");
        assert_eq!(service.profile_image(USER, "cover").await.unwrap_err().0, "Das hat nicht geklappt.");
        assert_eq!(service.set_visibility("public").await.unwrap_err().0, "Das hat nicht geklappt.");
        assert_eq!(service.set_image("avatar", &too_big).await.unwrap_err().0, "Das Bild ist zu groß.");
        assert_eq!(service.set_image("cover", "AQID").await.unwrap_err().0, "Das hat nicht geklappt.");
        assert_eq!(service.remove_image("cover").await.unwrap_err().0, "Das hat nicht geklappt.");
        assert_eq!(service.friend_action("ben16", "block").await.unwrap_err().0, "Das hat nicht geklappt.");
        assert_eq!(service.friend_action("a b", "request").await.unwrap_err().0, "Diesen Spieler gibt es nicht.");
        assert!(service.search("be").await.unwrap().is_empty());
        // A request to the unreachable server would have turned this offline.
        assert!(service.status().online);
    }

    #[tokio::test]
    async fn games_access_needs_a_sign_in_and_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let signed_out = service(OFFLINE, &Arc::new(MemoryStore::default()), dir.path());
        assert_eq!(signed_out.games_access().await.unwrap_err().0, SIGN_IN_FIRST);
        assert_eq!(signed_out.request_games_access().await.unwrap_err().0, SIGN_IN_FIRST);

        let dir = tempfile::tempdir().unwrap();
        let service = signed_in_service(dir.path());
        service.set_offline_mode(true);
        assert_eq!(service.request_games_access().await.unwrap_err().0, OFFLINE_MODE);
        service.set_offline_mode(false);
        assert_eq!(service.request_games_access().await.unwrap_err().0, "Keine Verbindung zum GameNest-Server.");
    }

    const USER_B: &str = "7a2d3d2f-2222-4333-9444-a55566667777";
    const USER_C: &str = "0a2b3c4d-5555-4666-8777-988899990000";

    /// An account the test server knows. Its refresh tokens start with `r<key>`, its access
    /// tokens with `access-r<key>`.
    struct Player {
        id: &'static str,
        email: &'static str,
        name: &'static str,
        game: &'static str,
        key: &'static str,
    }

    const LEO: Player = Player { id: USER, email: "spieler@example.test", name: "leo", game: "twisty-turvy", key: "a" };
    const KIM: Player = Player { id: USER_B, email: "kim@example.test", name: "kim", game: "tight-lines", key: "b" };
    const MIA: Player = Player { id: USER_C, email: "mia@example.test", name: "mia", game: "nest-click", key: "c" };

    impl Player {
        fn info(&self) -> AccountInfo {
            AccountInfo { user_id: self.id.into(), email: self.email.into(), username: Some(self.name.into()), member_since: None }
        }

        /// What a sign-in with the password gives.
        fn first_token(&self) -> String {
            format!("r{}", self.key)
        }

        fn tokens(&self, refresh: &str) -> String {
            json!({"access_token": format!("access-{refresh}"), "token_type": "bearer", "expires_in": 3600,
                   "refresh_token": refresh, "user": {"id": self.id, "email": self.email}})
            .to_string()
        }

        fn bearer(&self) -> Matcher {
            Matcher::Regex(format!("^Bearer access-r{}", self.key))
        }

        fn known(&self, active: bool, can_switch: bool, pending: usize) -> KnownAccount {
            KnownAccount {
                user_id: self.id.into(),
                email: self.email.into(),
                username: Some(self.name.into()),
                active,
                can_switch,
                pending,
            }
        }
    }

    /// A server on which each player can sign in with the password and sync.
    async fn server_for(players: &[&Player]) -> ServerGuard {
        let mut server = mockito::Server::new_async().await;
        let date = Utc::now().format("%a, %d %b %Y %H:%M:%S GMT").to_string();
        server.mock("GET", "/auth/v1/health").with_status(200).with_header("date", &date).create_async().await;
        for player in players {
            server
                .mock("POST", "/auth/v1/token")
                .match_query(Matcher::UrlEncoded("grant_type".into(), "password".into()))
                .match_body(Matcher::PartialJson(json!({"email": player.email})))
                .with_status(200)
                .with_header("content-type", "application/json")
                .with_body(player.tokens(&player.first_token()))
                .create_async()
                .await;
            mock_sync_of(&mut server, player).await;
        }
        server
    }

    /// What a sync with `player`'s token finds: its game and its name.
    async fn mock_sync_of(server: &mut ServerGuard, player: &Player) {
        let overview = json!({"games": [{"gameId": player.game, "addedAt": "2026-11-01T10:00:00+00:00",
                                         "playtimeSeconds": 60, "lastPlayedAt": null, "unlocked": {}}]});
        server
            .mock("POST", "/rest/v1/rpc/launcher_overview")
            .match_header("authorization", player.bearer())
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(overview.to_string())
            .create_async()
            .await;
        server
            .mock("GET", "/rest/v1/profiles")
            .match_query(Matcher::UrlEncoded("id".into(), format!("eq.{}", player.id)))
            .match_header("authorization", player.bearer())
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(json!([{"username": player.name, "created_at": "2026-03-01T12:00:00+00:00"}]).to_string())
            .create_async()
            .await;
    }

    /// The renewal of `player`'s token `from` to `to`; the caller says how often and creates it.
    fn refresh_of(server: &mut ServerGuard, player: &Player, from: &str, to: &str) -> Mock {
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .match_body(Matcher::Json(json!({"refresh_token": from})))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(player.tokens(to))
    }

    /// A remembered account sleeping on this PC: its folder with its game and `queue`.
    fn sleeping_copy(root: &Path, player: &Player, queue: Vec<Pending>) {
        let mut account = LocalAccount::open(root, player.info()).unwrap();
        account.set_overview(overview_with(player.game, 60)).unwrap();
        account.push(queue).unwrap();
        account.sleep_signed_out().unwrap(); // not the current one
        upsert_remembered(root, &player.info(), false).unwrap();
    }

    /// The account that was active when the launcher ran last (made after the sleeping ones).
    fn current_copy(root: &Path, player: &Player, queue: Vec<Pending>) {
        let mut account = LocalAccount::open(root, player.info()).unwrap();
        account.set_overview(overview_with(player.game, 60)).unwrap();
        account.push(queue).unwrap();
        upsert_remembered(root, &player.info(), true).unwrap();
    }

    /// Each player with the token a password sign-in gave it.
    fn store_with(players: &[&Player]) -> Arc<MemoryStore> {
        let store = Arc::new(MemoryStore::default());
        for player in players {
            store.save(&token_name(player.id), &player.first_token()).unwrap();
        }
        store
    }

    fn games(service: &AccountService) -> Vec<String> {
        service.library().into_iter().map(|entry| entry.game_id).collect()
    }

    /// The games in a sleeping account's folder.
    fn games_of(root: &Path, player: &Player) -> Vec<String> {
        let overview: Overview = load_json(&folder(root, player).join("overview.json"));
        overview.games.into_iter().map(|game| game.game_id).collect()
    }

    fn folder(root: &Path, player: &Player) -> PathBuf {
        root.join("accounts").join(player.id)
    }

    fn entry(store: &MemoryStore, player: &Player) -> Option<String> {
        store.load(&token_name(player.id)).unwrap()
    }

    #[tokio::test]
    async fn hold_sync_stops_new_syncs_until_dropped() {
        let dir = tempfile::tempdir().unwrap();
        current_copy(dir.path(), &LEO, Vec::new());
        // Offline mode: a sync that gets the lock ends at once.
        let service = Arc::new(offline_service(OFFLINE, &store_with(&[&LEO]), dir.path()));
        let held = service.hold_sync().await;
        let sync = {
            let service = service.clone();
            tokio::spawn(async move { service.sync_once().await.map(|_| ()) })
        };
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
        assert!(!sync.is_finished());

        drop(held);

        sync.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn login_of_a_second_account_lets_the_first_sleep() {
        let server = server_for(&[&LEO, &KIM]).await;
        let dir = tempfile::tempdir().unwrap();
        let service = service(&server.url(), &Arc::new(MemoryStore::default()), dir.path());
        service.login(LEO.email, "geheim", no_game).await.unwrap();

        let status = service.login(KIM.email, "geheim", no_game).await.unwrap();

        assert_eq!(status.username.as_deref(), Some("kim"));
        assert_eq!(games(&service), [KIM.game]);
        assert_eq!(service.accounts(), [KIM.known(true, true, 0), LEO.known(false, true, 0)]);
        assert_eq!(games_of(dir.path(), &LEO), [LEO.game]);
    }

    #[tokio::test]
    async fn switch_moves_to_the_other_account() {
        let mut server = server_for(&[&LEO, &KIM]).await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(MemoryStore::default());
        let service = service(&server.url(), &store, dir.path());
        service.login(LEO.email, "geheim", no_game).await.unwrap();
        service.login(KIM.email, "geheim", no_game).await.unwrap();
        let renewed = refresh_of(&mut server, &LEO, "ra", "ra2").expect(1).create_async().await;

        let status = service.switch_account(LEO.id, no_game).await.unwrap();

        renewed.assert_async().await;
        assert_eq!(status.username.as_deref(), Some("leo"));
        assert!(status.online);
        assert_eq!(games(&service), [LEO.game]);
        assert_eq!(service.accounts(), [LEO.known(true, true, 0), KIM.known(false, true, 0)]);
        assert_eq!(games_of(dir.path(), &KIM), [KIM.game]);
        assert_eq!(entry(&store, &KIM).as_deref(), Some("rb"));
        assert_eq!(service.auth.active_account().await.as_deref(), Some(LEO.id));
        assert_eq!(LocalAccount::load_current(dir.path()).unwrap().info.user_id, LEO.id);
    }

    #[tokio::test]
    async fn switch_sends_what_is_pending_first() {
        let mut server = server_for(&[&LEO, &KIM]).await;
        let dir = tempfile::tempdir().unwrap();
        let service = service(&server.url(), &Arc::new(MemoryStore::default()), dir.path());
        service.login(KIM.email, "geheim", no_game).await.unwrap();
        service.login(LEO.email, "geheim", no_game).await.unwrap();
        let started_at = Utc.with_ymd_and_hms(2026, 12, 6, 9, 30, 0).unwrap();
        service.record_play(LEO.game, started_at, Duration::from_secs(30 * 60));
        // Only leo's token can send it: after the switch the slot holds kim.
        let sent = mock_sessions_accepted(&mut server, &LEO).expect(1).create_async().await;
        refresh_of(&mut server, &KIM, "rb", "rb2").expect(1).create_async().await;

        service.switch_account(KIM.id, no_game).await.unwrap();

        sent.assert_async().await;
        assert_eq!(service.status().username.as_deref(), Some("kim"));
        assert_eq!(service.accounts()[1], LEO.known(false, true, 0));
    }

    #[tokio::test]
    async fn switch_while_a_game_runs_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        current_copy(dir.path(), &LEO, Vec::new());
        let service = service(OFFLINE, &store_with(&[&LEO, &KIM]), dir.path());

        let err = service.switch_account(KIM.id, || true).await.unwrap_err();

        assert_eq!(err.0, SWITCH_GAME_RUNNING);
        assert_still_on(&service, dir.path(), &LEO).await;
    }

    #[tokio::test]
    async fn a_game_started_while_the_switch_waits_stops_it() {
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        current_copy(dir.path(), &LEO, Vec::new());
        let service = service(OFFLINE, &store_with(&[&LEO, &KIM]), dir.path());
        let running = AtomicBool::new(false);
        // A sync is running when the player picks kim.
        let sync_runs = service.syncing.lock().await;

        let switch = service.switch_account(KIM.id, || running.load(Ordering::SeqCst));
        let game = async {
            // The switch passed its first check and waits for the lock; now a game starts.
            tokio::task::yield_now().await;
            running.store(true, Ordering::SeqCst);
            drop(sync_runs);
        };
        let (switched, ()) = tokio::join!(switch, game);

        assert_eq!(switched.unwrap_err().0, SWITCH_GAME_RUNNING);
        assert_still_on(&service, dir.path(), &LEO).await;
    }

    #[tokio::test]
    async fn a_game_started_while_the_playtime_goes_out_stops_the_switch() {
        let mut server = server_for(&[&LEO]).await;
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        let service = service(&server.url(), &store_with(&[&KIM]), dir.path());
        service.login(LEO.email, "geheim", no_game).await.unwrap();
        let started_at = Utc.with_ymd_and_hms(2026, 12, 6, 9, 30, 0).unwrap();
        service.record_play(LEO.game, started_at, Duration::from_secs(30 * 60));
        let running = Arc::new(AtomicBool::new(false));
        sessions_accepted_as_a_game_starts(&mut server, &LEO, &running).expect(1).create_async().await;
        let to_kim = refresh_of(&mut server, &KIM, "rb", "rb2").expect(0).create_async().await;

        let err = service.switch_account(KIM.id, || running.load(Ordering::SeqCst)).await.unwrap_err();

        assert_eq!(err.0, SWITCH_GAME_RUNNING);
        to_kim.assert_async().await;
        assert_still_on(&service, dir.path(), &LEO).await;
        assert_eq!(service.status().pending, 0);
    }

    #[tokio::test]
    async fn a_game_started_while_logout_waits_stops_it() {
        let dir = tempfile::tempdir().unwrap();
        current_copy(dir.path(), &LEO, Vec::new());
        let store = store_with(&[&LEO]);
        let service = service(OFFLINE, &store, dir.path());
        let running = AtomicBool::new(false);
        // A sync is running when the player signs out.
        let sync_runs = service.syncing.lock().await;

        let logout = service.logout(false, || running.load(Ordering::SeqCst));
        let game = async {
            // The logout passed its first check and waits for the lock; now a game starts.
            tokio::task::yield_now().await;
            running.store(true, Ordering::SeqCst);
            drop(sync_runs);
        };
        let (signed_out, ()) = tokio::join!(logout, game);

        assert_eq!(signed_out.unwrap_err().0, GAME_RUNNING);
        assert_still_on(&service, dir.path(), &LEO).await;
        assert_eq!(entry(&store, &LEO).as_deref(), Some("ra"));
        assert_eq!(service.accounts(), [LEO.known(true, true, 0)]);
    }

    #[tokio::test]
    async fn a_game_started_while_the_playtime_goes_out_stops_logout() {
        let mut server = server_for(&[&LEO]).await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(MemoryStore::default());
        let service = service(&server.url(), &store, dir.path());
        service.login(LEO.email, "geheim", no_game).await.unwrap();
        let started_at = Utc.with_ymd_and_hms(2026, 12, 6, 9, 30, 0).unwrap();
        service.record_play(LEO.game, started_at, Duration::from_secs(30 * 60));
        let running = Arc::new(AtomicBool::new(false));
        sessions_accepted_as_a_game_starts(&mut server, &LEO, &running).expect(1).create_async().await;

        let err = service.logout(false, || running.load(Ordering::SeqCst)).await.unwrap_err();

        assert_eq!(err.0, GAME_RUNNING);
        assert_still_on(&service, dir.path(), &LEO).await;
        assert_eq!(entry(&store, &LEO).as_deref(), Some("ra"));
        assert_eq!(service.accounts(), [LEO.known(true, true, 0)]);
    }

    /// `launcher_record_sessions` with `player`'s token accepts everything, and while it does,
    /// the player starts a game (`running` turns true).
    fn sessions_accepted_as_a_game_starts(server: &mut ServerGuard, player: &Player, running: &Arc<AtomicBool>) -> Mock {
        let game_starts = running.clone();
        server
            .mock("POST", "/rest/v1/rpc/launcher_record_sessions")
            .match_header("authorization", player.bearer())
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body_from_request(move |request| {
                game_starts.store(true, Ordering::SeqCst);
                accept_all(request)
            })
    }

    #[tokio::test]
    async fn a_game_started_while_the_switch_signs_in_stops_it() {
        let mut server = server_for(&[&LEO]).await;
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        let store = store_with(&[&KIM]);
        let service = service(&server.url(), &store, dir.path());
        service.login(LEO.email, "geheim", no_game).await.unwrap();
        let running = Arc::new(AtomicBool::new(false));
        let game_starts = running.clone();
        refresh_of(&mut server, &KIM, "rb", "rb2")
            .with_body_from_request(move |_| {
                game_starts.store(true, Ordering::SeqCst);
                KIM.tokens("rb2").into_bytes()
            })
            .expect(1)
            .create_async()
            .await;
        // Leo's sign-in in memory went with the switch; the next call renews the saved one.
        let leo_again = refresh_of(&mut server, &LEO, "ra", "ra2").expect(1).create_async().await;

        let err = service.switch_account(KIM.id, || running.load(Ordering::SeqCst)).await.unwrap_err();

        assert_eq!(err.0, SWITCH_GAME_RUNNING);
        assert_still_on(&service, dir.path(), &LEO).await;
        // Kim's renewed sign-in is kept for the next switch.
        assert_eq!(entry(&store, &KIM).as_deref(), Some("rb2"));
        assert_eq!(service.access_token().await, Some(("access-ra2".to_string(), LEO.id.to_string())));
        leo_again.assert_async().await;
    }

    #[tokio::test]
    async fn login_while_a_game_runs_is_refused() {
        let mut server = mockito::Server::new_async().await;
        let requests = expect_no_requests(&mut server).await;
        let dir = tempfile::tempdir().unwrap();
        current_copy(dir.path(), &LEO, Vec::new());
        let store = store_with(&[&LEO]);
        let service = service(&server.url(), &store, dir.path());

        // „Anderes Konto hinzufügen“ while leo plays: the game's playtime would go to kim.
        let err = service.login(KIM.email, "geheim", || true).await.unwrap_err();

        assert_eq!(err.0, SWITCH_GAME_RUNNING);
        assert_no_requests(&requests).await;
        assert_still_on(&service, dir.path(), &LEO).await;
        assert_eq!(store.names(), [token_name(LEO.id)]);
        assert_eq!(service.accounts(), [LEO.known(true, true, 0)]);
        assert!(!folder(dir.path(), &KIM).exists());
    }

    #[tokio::test]
    async fn a_first_sign_in_while_a_game_runs_is_not_refused() {
        let server = server_for(&[&KIM]).await;
        let dir = tempfile::tempdir().unwrap();
        let service = service(&server.url(), &Arc::new(MemoryStore::default()), dir.path());

        // No account is active: the game's playtime has no copy to go to anyway.
        let status = service.login(KIM.email, "geheim", || true).await.unwrap();

        assert_eq!(status.username.as_deref(), Some("kim"));
    }

    #[tokio::test]
    async fn a_game_started_while_login_signs_in_stops_it() {
        let mut server = server_for(&[&LEO]).await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(MemoryStore::default());
        let service = service(&server.url(), &store, dir.path());
        service.login(LEO.email, "geheim", no_game).await.unwrap();
        let running = Arc::new(AtomicBool::new(false));
        let game_starts = running.clone();
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "password".into()))
            .match_body(Matcher::PartialJson(json!({"email": KIM.email})))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body_from_request(move |_| {
                game_starts.store(true, Ordering::SeqCst);
                KIM.tokens(&KIM.first_token()).into_bytes()
            })
            .expect(1)
            .create_async()
            .await;
        // Kim never syncs. Leo's sign-in in memory went with the sign-in; the next call renews the
        // saved one.
        let kim_syncs = server
            .mock("POST", "/rest/v1/rpc/launcher_overview")
            .match_header("authorization", KIM.bearer())
            .expect(0)
            .create_async()
            .await;
        let leo_again = refresh_of(&mut server, &LEO, "ra", "ra2").expect(1).create_async().await;

        let err = service.login(KIM.email, "geheim", || running.load(Ordering::SeqCst)).await.unwrap_err();

        assert_eq!(err.0, SWITCH_GAME_RUNNING);
        assert_still_on(&service, dir.path(), &LEO).await;
        // Kim stays on this PC, sleeping with the sign-in it just got.
        assert_eq!(entry(&store, &KIM).as_deref(), Some("rb"));
        assert_eq!(entry(&store, &LEO).as_deref(), Some("ra"));
        let kim = KnownAccount { username: None, ..KIM.known(false, true, 0) };
        assert_eq!(service.accounts(), [LEO.known(true, true, 0), kim]);
        assert!(!folder(dir.path(), &KIM).exists());
        assert_eq!(service.access_token().await, Some(("access-ra2".to_string(), LEO.id.to_string())));
        leo_again.assert_async().await;
        kim_syncs.assert_async().await;
    }

    /// The health check opens every sync. Its answer notes what the window was last told then:
    /// signed in or not, and the name.
    async fn first_sync_notes_the_window(server: &mut ServerGuard, service: &Arc<AccountService>) -> Arc<Mutex<Vec<Option<(bool, Option<String>)>>>> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (watched, notes) = (service.clone(), seen.clone());
        let date = Utc::now().format("%a, %d %b %Y %H:%M:%S GMT").to_string();
        server
            .mock("GET", "/auth/v1/health")
            .with_status(200)
            .with_header("date", &date)
            .with_body_from_request(move |_| {
                let told = watched.published.lock().unwrap().last().map(|status| (status.signed_in, status.username.clone()));
                notes.lock().unwrap().push(told);
                b"{}".to_vec()
            })
            .create_async()
            .await;
        seen
    }

    #[tokio::test]
    async fn a_switch_tells_the_window_before_the_new_account_syncs() {
        let mut server = mockito::Server::new_async().await;
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        current_copy(dir.path(), &LEO, Vec::new());
        let service = Arc::new(service(&server.url(), &store_with(&[&LEO, &KIM]), dir.path()));
        let seen = first_sync_notes_the_window(&mut server, &service).await;
        refresh_of(&mut server, &KIM, "rb", "rb2").expect(1).create_async().await;
        mock_sync_of(&mut server, &KIM).await;

        service.switch_account(KIM.id, no_game).await.unwrap();

        assert_eq!(*seen.lock().unwrap(), [Some((true, Some("kim".to_string())))]);
    }

    #[tokio::test]
    async fn a_login_tells_the_window_before_the_new_account_syncs() {
        let mut server = mockito::Server::new_async().await;
        let dir = tempfile::tempdir().unwrap();
        let service = Arc::new(service(&server.url(), &Arc::new(MemoryStore::default()), dir.path()));
        let seen = first_sync_notes_the_window(&mut server, &service).await;
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "password".into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(KIM.tokens(&KIM.first_token()))
            .create_async()
            .await;
        mock_sync_of(&mut server, &KIM).await;

        service.login(KIM.email, "geheim", no_game).await.unwrap();

        // Signed in, the name comes with that sync.
        assert_eq!(*seen.lock().unwrap(), [Some((true, None))]);
        assert_eq!(service.status().username.as_deref(), Some("kim"));
    }

    #[tokio::test]
    async fn a_switch_tells_the_window_even_when_the_status_looks_the_same() {
        let dir = tempfile::tempdir().unwrap();
        // Neither copy knows its name yet: both accounts show the same status.
        let nameless = |player: &Player| AccountInfo { username: None, ..player.info() };
        LocalAccount::open(dir.path(), nameless(&KIM)).unwrap().sleep_signed_out().unwrap();
        upsert_remembered(dir.path(), &nameless(&KIM), false).unwrap();
        LocalAccount::open(dir.path(), nameless(&LEO)).unwrap();
        let service = service(OFFLINE, &store_with(&[&LEO, &KIM]), dir.path());
        service.boot().await;
        let shown = service.account_news().unwrap();
        assert_eq!(service.account_news(), None);

        let status = service.switch_account(KIM.id, no_game).await.unwrap();

        assert_eq!(status, shown);
        assert_eq!(service.identity().unwrap().0, KIM.id);
        assert_eq!(service.account_news(), Some(status));
    }

    /// For a switch, a login or a logout: no game runs.
    fn no_game() -> bool {
        false
    }

    /// The switch changed nothing: `player` is still the active account everywhere.
    async fn assert_still_on(service: &AccountService, root: &Path, player: &Player) {
        assert_eq!(service.status().username.as_deref(), Some(player.name));
        assert_eq!(service.identity().unwrap().0, player.id);
        assert_eq!(service.auth.active_account().await.as_deref(), Some(player.id));
        assert_eq!(LocalAccount::load_current(root).unwrap().info.user_id, player.id);
        assert_eq!(games(service), [player.game]);
    }

    #[tokio::test]
    async fn switch_to_an_expired_account_asks_for_the_password() {
        let mut server = server_for(&[&LEO]).await;
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        let service = service(&server.url(), &store_with(&[&KIM]), dir.path());
        service.login(LEO.email, "geheim", no_game).await.unwrap();
        let dead = server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .match_body(Matcher::Json(json!({"refresh_token": "rb"})))
            .with_status(400)
            .with_header("content-type", "application/json")
            .with_body(DEAD_TOKEN)
            .expect(1)
            .create_async()
            .await;

        let err = service.switch_account(KIM.id, no_game).await.unwrap_err();

        dead.assert_async().await;
        assert_eq!(err.0, SIGN_IN_AGAIN);
        let status = service.status();
        assert!(status.signed_in);
        assert_eq!(status.username.as_deref(), Some("leo"));
        assert_eq!(service.access_token().await, Some(("access-ra".to_string(), LEO.id.to_string())));
        assert_eq!(service.accounts(), [LEO.known(true, true, 0), KIM.known(false, false, 0)]);
        assert_eq!(games_of(dir.path(), &KIM), [KIM.game]);
    }

    #[tokio::test]
    async fn switch_without_network_uses_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        current_copy(dir.path(), &LEO, Vec::new());
        let store = store_with(&[&LEO, &KIM]);
        let service = service(OFFLINE, &store, dir.path());

        let status = service.switch_account(KIM.id, no_game).await.unwrap();

        assert!(!status.online);
        assert_eq!(status.username.as_deref(), Some("kim"));
        assert_eq!(games(&service), [KIM.game]);
        assert_eq!(service.auth.active_account().await.as_deref(), Some(KIM.id));
        assert_eq!(entry(&store, &KIM).as_deref(), Some("rb"));
        assert_eq!(service.accounts(), [KIM.known(true, true, 0), LEO.known(false, true, 0)]);
    }

    #[tokio::test]
    async fn switching_to_an_account_without_folder_starts_empty() {
        let mut server = mockito::Server::new_async().await;
        let dir = tempfile::tempdir().unwrap();
        current_copy(dir.path(), &LEO, Vec::new());
        // Remembered, but its folder is gone (deleted by 0.6.0 or by hand).
        upsert_remembered(dir.path(), &KIM.info(), false).unwrap();
        let service = Arc::new(service(&server.url(), &store_with(&[&LEO, &KIM]), dir.path()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (watched, before_sync) = (service.clone(), seen.clone());
        let date = Utc::now().format("%a, %d %b %Y %H:%M:%S GMT").to_string();
        server
            .mock("GET", "/auth/v1/health")
            .with_status(200)
            .with_header("date", &date)
            .with_body_from_request(move |_| {
                before_sync.lock().unwrap().push(games(&watched));
                b"{}".to_vec()
            })
            .create_async()
            .await;
        refresh_of(&mut server, &KIM, "rb", "rb2").expect(1).create_async().await;
        mock_sync_of(&mut server, &KIM).await;

        let status = service.switch_account(KIM.id, no_game).await.unwrap();

        assert!(status.online);
        assert_eq!(*seen.lock().unwrap(), [Vec::<String>::new()]);
        assert_eq!(games(&service), [KIM.game]);
        assert_eq!(games_of(dir.path(), &KIM), [KIM.game]);
    }

    #[tokio::test]
    async fn a_signed_out_answer_for_the_old_account_leaves_the_new_one_alone() {
        let mut server = server_for(&[&LEO, &KIM]).await;
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        let store = store_with(&[&KIM]);
        let service = service(&server.url(), &store, dir.path());
        service.login(LEO.email, "geheim", no_game).await.unwrap();
        refresh_of(&mut server, &KIM, "rb", "rb2").expect(1).create_async().await;
        let (answer, arrives) = tokio::sync::oneshot::channel::<()>();

        // A call for leo is on its way; its answer comes after the switch to kim.
        let late = service.server_call(|_, _| async move {
            let _ = arrives.await;
            Err::<(), _>(ApiError::SignedOut)
        });
        let switch = async {
            let switched = service.switch_account(KIM.id, no_game).await;
            answer.send(()).unwrap();
            switched
        };
        let (late, switched) = tokio::join!(late, switch);

        assert!(late.is_err());
        assert_eq!(switched.unwrap().username.as_deref(), Some("kim"));
        // Taken now, the sign-out path for leo changes nothing either.
        assert!(!service.signed_out(LEO.id, service.turn.load(Ordering::SeqCst)).await);
        assert!(service.status().signed_in);
        assert_eq!(service.auth.active_account().await.as_deref(), Some(KIM.id));
        assert_eq!(entry(&store, &KIM).as_deref(), Some("rb2"));
        assert_eq!(service.access_token().await, Some(("access-rb2".to_string(), KIM.id.to_string())));
        assert_eq!(games(&service), [KIM.game]);
        assert_eq!(entry(&store, &LEO).as_deref(), Some("ra"));
        assert_eq!(service.accounts(), [KIM.known(true, true, 0), LEO.known(false, true, 0)]);
    }

    #[tokio::test]
    async fn a_stale_signed_out_answer_spares_a_new_sign_in_of_the_same_account() {
        let server = server_for(&[&LEO]).await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(MemoryStore::default());
        let service = service(&server.url(), &store, dir.path());
        service.login(LEO.email, "geheim", no_game).await.unwrap();
        let (answer, arrives) = tokio::sync::oneshot::channel::<()>();

        // The old sign-in's answer comes after leo signed in again.
        let late = service.server_call(|_, _| async move {
            let _ = arrives.await;
            Err::<(), _>(ApiError::SignedOut)
        });
        let again = async {
            let signed_in = service.login(LEO.email, "geheim", no_game).await;
            answer.send(()).unwrap();
            signed_in
        };
        let (late, again) = tokio::join!(late, again);

        assert!(late.is_err());
        again.unwrap();
        assert!(service.status().signed_in);
        assert_eq!(entry(&store, &LEO).as_deref(), Some("ra"));
        assert_eq!(service.access_token().await, Some(("access-ra".to_string(), LEO.id.to_string())));
    }

    #[tokio::test]
    async fn two_switches_at_once_end_on_one_account() {
        let mut server = server_for(&[&LEO, &KIM, &MIA]).await;
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &LEO, Vec::new());
        sleeping_copy(dir.path(), &MIA, Vec::new());
        let service = service(&server.url(), &store_with(&[&LEO, &MIA]), dir.path());
        service.login(KIM.email, "geheim", no_game).await.unwrap();
        let started_at = Utc.with_ymd_and_hms(2026, 12, 6, 9, 30, 0).unwrap();
        service.record_play(KIM.game, started_at, Duration::from_secs(30 * 60));
        let to_leo = refresh_of(&mut server, &LEO, "ra", "ra2").expect_at_most(1).create_async().await;
        let to_mia = refresh_of(&mut server, &MIA, "rc", "rc2").expect_at_most(1).create_async().await;
        // Kim's playtime goes out once, before the first switch; the second waits for it.
        let sent = mock_sessions_accepted(&mut server, &KIM).expect(1).create_async().await;

        let (first, second) =
            tokio::join!(service.switch_account(LEO.id, no_game), service.switch_account(MIA.id, no_game));

        first.unwrap();
        second.unwrap();
        to_leo.assert_async().await;
        to_mia.assert_async().await;
        sent.assert_async().await;
        assert_ended_on_one_account(&service, dir.path()).await;
    }

    #[tokio::test]
    async fn a_switch_during_a_login_ends_on_one_account() {
        let mut server = server_for(&[&KIM, &MIA]).await;
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &LEO, Vec::new());
        let service = service(&server.url(), &store_with(&[&LEO]), dir.path());
        service.login(KIM.email, "geheim", no_game).await.unwrap();
        let to_leo = refresh_of(&mut server, &LEO, "ra", "ra2").expect_at_most(1).create_async().await;

        let (signed_in, switched) =
            tokio::join!(service.login(MIA.email, "geheim", no_game), service.switch_account(LEO.id, no_game));

        signed_in.unwrap();
        switched.unwrap();
        to_leo.assert_async().await;
        assert_ended_on_one_account(&service, dir.path()).await;
        assert_eq!(service.accounts().len(), 3);
    }

    /// The copy, the slot and `current.json` name the same account, and its name shows.
    async fn assert_ended_on_one_account(service: &AccountService, root: &Path) {
        let active = service.auth.active_account().await.unwrap();
        let name = [&LEO, &KIM, &MIA].into_iter().find(|player| player.id == active).unwrap().name;
        assert_eq!(service.status().username.as_deref(), Some(name));
        assert_eq!(service.identity().unwrap().0, active);
        assert_eq!(LocalAccount::load_current(root).unwrap().info.user_id, active);
        assert_eq!(service.accounts().iter().filter(|account| account.active).count(), 1);
    }

    /// `launcher_record_sessions` with `player`'s token: every session accepted.
    fn mock_sessions_accepted(server: &mut ServerGuard, player: &Player) -> Mock {
        server
            .mock("POST", "/rest/v1/rpc/launcher_record_sessions")
            .match_header("authorization", player.bearer())
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body_from_request(accept_all)
    }

    /// The answer of `launcher_record_sessions` that accepts every session sent.
    fn accept_all(request: &mockito::Request) -> Vec<u8> {
        let body: serde_json::Value = serde_json::from_slice(request.body().unwrap()).unwrap();
        let ids: Vec<serde_json::Value> = body["p_sessions"].as_array().unwrap().iter().map(|s| s["id"].clone()).collect();
        json!({"accepted": ids, "rejected": []}).to_string().into_bytes()
    }

    #[tokio::test]
    async fn forget_a_sleeping_account() {
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, vec![session()]);
        sleeping_copy(dir.path(), &MIA, Vec::new());
        current_copy(dir.path(), &LEO, Vec::new());
        let store = store_with(&[&LEO, &KIM, &MIA]);
        let service = service(OFFLINE, &store, dir.path());

        // Kim's playtime never reached the server: the window asks first.
        assert_eq!(service.forget_account(KIM.id, false).await.unwrap_err().0, UNSENT);
        assert_eq!(entry(&store, &KIM).as_deref(), Some("rb"));
        assert_eq!(service.accounts()[2], KIM.known(false, true, 1));

        service.forget_account(KIM.id, true).await.unwrap();

        assert_eq!(entry(&store, &KIM), None);
        assert!(!folder(dir.path(), &KIM).exists());
        assert_eq!(service.accounts(), [LEO.known(true, true, 0), MIA.known(false, true, 0)]);
        assert_eq!(service.forget_account(KIM.id, true).await.unwrap_err().0, NOT_REMEMBERED);

        service.forget_account(MIA.id, false).await.unwrap();

        assert_eq!(service.forget_account(LEO.id, true).await.unwrap_err().0, FORGET_ACTIVE);
        assert_eq!(service.accounts(), [LEO.known(true, true, 0)]);
        assert_eq!(store.names(), [token_name(LEO.id)]);
        assert!(folder(dir.path(), &LEO).exists());
    }

    #[tokio::test]
    async fn logout_removes_the_account_from_this_pc() {
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        current_copy(dir.path(), &LEO, Vec::new());
        let store = store_with(&[&LEO, &KIM]);
        let service = service(OFFLINE, &store, dir.path());

        service.logout(false, no_game).await.unwrap();

        assert!(!service.status().signed_in);
        assert_eq!(service.accounts(), [KIM.known(false, true, 0)]);
        assert!(!folder(dir.path(), &LEO).exists());
        assert_eq!(games_of(dir.path(), &KIM), [KIM.game]);
        assert_eq!(store.names(), [token_name(KIM.id)]);
    }

    #[tokio::test]
    async fn a_forced_sign_out_keeps_the_account_remembered() {
        let mut server = mockito::Server::new_async().await;
        // The start works, the next renewal finds the sign-in ended.
        refresh_of(&mut server, &LEO, "ra", "ra2").create_async().await;
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .match_body(Matcher::Json(json!({"refresh_token": "ra2"})))
            .with_status(400)
            .with_header("content-type", "application/json")
            .with_body(DEAD_TOKEN)
            .create_async()
            .await;
        let date = Utc::now().format("%a, %d %b %Y %H:%M:%S GMT").to_string();
        server.mock("GET", "/auth/v1/health").with_status(200).with_header("date", &date).create_async().await;
        server
            .mock("POST", "/rest/v1/rpc/launcher_record_sessions")
            .with_status(401)
            .with_header("content-type", "application/json")
            .with_body(r#"{"code":"PGRST303","details":null,"hint":null,"message":"JWT expired"}"#)
            .create_async()
            .await;
        let dir = tempfile::tempdir().unwrap();
        current_copy(dir.path(), &LEO, vec![session()]);
        let store = store_with(&[&LEO]);
        let service = service(&server.url(), &store, dir.path());

        service.boot().await;

        assert!(!service.status().signed_in);
        assert_eq!(service.accounts(), [LEO.known(false, false, 1)]);
        assert!(LocalAccount::load_current(dir.path()).is_none());
        assert_eq!(entry(&store, &LEO), None);
        assert_eq!(games_of(dir.path(), &LEO), [LEO.game]);
    }

    #[tokio::test]
    async fn boot_moves_the_0_6_0_sign_in() {
        let mut server = server_for(&[&LEO]).await;
        let renewed = refresh_of(&mut server, &LEO, "ra0", "ra1").expect(1).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), Vec::new());
        let store = Arc::new(MemoryStore::with(LEGACY_NAME, "ra0"));
        let service = service(&server.url(), &store, dir.path());

        service.boot().await;

        renewed.assert_async().await;
        assert_eq!(store.names(), [format!("refresh-token:{USER}")]);
        assert_eq!(entry(&store, &LEO).as_deref(), Some("ra1"));
        let status = service.status();
        assert!(status.signed_in && status.online);
        assert_eq!(service.access_token().await, Some(("access-ra1".to_string(), USER.to_string())));
    }

    #[tokio::test]
    async fn boot_moves_the_0_6_0_sign_in_without_current_json() {
        let mut server = server_for(&[&LEO]).await;
        let renewed = refresh_of(&mut server, &LEO, "ra0", "ra1").expect(1).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        // 0.6.0 left only its entry: no current.json, no folder, no list.
        let store = Arc::new(MemoryStore::with(LEGACY_NAME, "ra0"));
        let service = service(&server.url(), &store, dir.path());

        service.boot().await;

        renewed.assert_async().await;
        // Saved under the id the server named, the old entry is gone.
        assert_eq!(store.names(), [token_name(LEO.id)]);
        assert_eq!(entry(&store, &LEO).as_deref(), Some("ra1"));
        let status = service.status();
        assert!(status.signed_in && status.online);
        assert_eq!(status.username.as_deref(), Some("leo"));
        assert_eq!(LocalAccount::load_current(dir.path()).unwrap().info.user_id, LEO.id);
        assert_eq!(service.accounts(), [LEO.known(true, true, 0)]);
        assert_eq!(load_remembered(dir.path()).into_iter().map(|entry| entry.info.user_id).collect::<Vec<_>>(), [LEO.id]);
        assert_eq!(service.access_token().await, Some(("access-ra1".to_string(), LEO.id.to_string())));
    }

    #[test]
    fn accounts_are_listed_even_when_the_store_is_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        current_copy(dir.path(), &LEO, Vec::new());
        let auth = Auth::new(Api::new(reqwest::Client::new(), OFFLINE, "key"), Arc::new(UnreadableStore));
        let service = AccountService::new(auth, dir.path().to_path_buf(), false);

        assert_eq!(service.accounts(), [LEO.known(true, true, 0), KIM.known(false, true, 0)]);
    }

    #[tokio::test]
    async fn a_broken_remembered_file_survives_the_start() {
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        current_copy(dir.path(), &LEO, Vec::new());
        let file = dir.path().join("accounts").join("remembered.json");
        std::fs::write(&file, "[{\"user_id\": 7}]").unwrap();
        let service = service(OFFLINE, &store_with(&[&LEO, &KIM]), dir.path());

        service.boot().await;

        assert!(service.status().signed_in);
        assert_eq!(service.accounts(), [LEO.known(true, true, 0)]);
        // Kim is still on this PC; a list rewritten from current.json alone would have lost her.
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[{\"user_id\": 7}]");
        assert_eq!(games_of(dir.path(), &KIM), [KIM.game]);
    }

    #[tokio::test]
    async fn a_copy_from_the_last_run_is_signed_in_before_boot() {
        let mut server = mockito::Server::new_async().await;
        let renewed = refresh_of(&mut server, &LEO, "ra", "ra2").expect(1).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), Vec::new());
        let service = service(&server.url(), &store_with(&[&LEO]), dir.path());

        // A window call before `boot` ran (friends poll, profile).
        assert_eq!(service.access_token().await, Some(("access-ra2".to_string(), USER.to_string())));
        renewed.assert_async().await;
    }

    #[tokio::test]
    async fn boot_signs_in_with_the_0_6_0_entry_when_moving_it_fails() {
        let mut server = server_for(&[&LEO]).await;
        let renewed = refresh_of(&mut server, &LEO, "ra0", "ra1").expect(1).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), Vec::new());
        let store = Arc::new(LegacyOnlyStore(MemoryStore::with(LEGACY_NAME, "ra0")));
        let auth = Auth::new(Api::new(reqwest::Client::new(), &server.url(), "key"), store.clone());
        let service = AccountService::new(auth, dir.path().to_path_buf(), false);

        service.boot().await;

        renewed.assert_async().await;
        let status = service.status();
        assert!(status.signed_in && status.online);
        assert_eq!(status.username.as_deref(), Some("leo"));
        // The old entry stays, with the token the server gave now; the next start tries again.
        assert_eq!(store.0.names(), [LEGACY_NAME]);
        assert_eq!(store.0.load(LEGACY_NAME).unwrap().as_deref(), Some("ra1"));
    }

    #[tokio::test]
    async fn a_0_6_0_account_stays_listed_when_another_signs_in() {
        let server = server_for(&[&KIM]).await;
        let dir = tempfile::tempdir().unwrap();
        // 0.6.0 left current.json and the folder, but no remembered.json.
        saved_account(dir.path(), overview_with(LEO.game, 60), Vec::new());
        let service = service(&server.url(), &store_with(&[&LEO]), dir.path());

        service.login(KIM.email, "geheim", no_game).await.unwrap();

        assert_eq!(service.accounts(), [KIM.known(true, true, 0), LEO.known(false, true, 0)]);
        assert_eq!(games_of(dir.path(), &LEO), [LEO.game]);
    }

    /// Every request is a failure: nothing may reach the server.
    async fn expect_no_requests(server: &mut ServerGuard) -> Vec<Mock> {
        let mut mocks = Vec::new();
        for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
            mocks.push(server.mock(method, Matcher::Any).expect(0).create_async().await);
        }
        mocks
    }

    async fn assert_no_requests(mocks: &[Mock]) {
        for mock in mocks {
            mock.assert_async().await;
        }
    }

    #[tokio::test]
    async fn offline_mode_sends_nothing() {
        let mut server = mockito::Server::new_async().await;
        let requests = expect_no_requests(&mut server).await;
        let dir = tempfile::tempdir().unwrap();
        current_copy(dir.path(), &LEO, vec![session()]);
        let service = service(&server.url(), &store_with(&[&LEO]), dir.path());
        service.set_offline_mode(true);

        assert_eq!(service.sync_now().await.unwrap_err().0, OFFLINE_MODE);
        assert_eq!(service.sync_once().await.unwrap(), SyncReport::default());
        assert_eq!(service.friends().await.unwrap_err().0, OFFLINE_MODE);
        assert_eq!(service.access_token().await, None);

        let status = service.status();
        assert!(status.signed_in && status.offline_mode && status.online);
        assert_eq!(status.pending, 1);
        assert_no_requests(&requests).await;
    }

    #[tokio::test]
    async fn offline_mode_boot_keeps_the_copy_without_the_server() {
        let mut server = mockito::Server::new_async().await;
        let requests = expect_no_requests(&mut server).await;
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), overview_with(LEO.game, 60), vec![session()]);
        let store = store_with(&[&LEO]);
        let service = offline_service(&server.url(), &store, dir.path());

        service.boot().await;

        let status = service.status();
        assert!(status.signed_in && status.offline_mode);
        assert_eq!(status.pending, 1);
        assert_eq!(games(&service), [LEO.game]);
        assert_eq!(service.accounts(), [LEO.known(true, true, 1)]);
        assert_eq!(entry(&store, &LEO).as_deref(), Some("ra"));
        assert_no_requests(&requests).await;
    }

    #[tokio::test]
    async fn offline_mode_boot_without_token_signs_out() {
        let mut server = mockito::Server::new_async().await;
        let requests = expect_no_requests(&mut server).await;
        let dir = tempfile::tempdir().unwrap();
        current_copy(dir.path(), &LEO, vec![session()]);
        let service = offline_service(&server.url(), &Arc::new(MemoryStore::default()), dir.path());

        service.boot().await;

        assert!(!service.status().signed_in);
        assert_eq!(service.accounts(), [LEO.known(false, false, 1)]);
        assert!(LocalAccount::load_current(dir.path()).is_none());
        assert_no_requests(&requests).await;
    }

    #[tokio::test]
    async fn offline_mode_boot_moves_the_0_6_0_sign_in_without_the_server() {
        let mut server = mockito::Server::new_async().await;
        let requests = expect_no_requests(&mut server).await;
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), Vec::new());
        let store = Arc::new(MemoryStore::with(LEGACY_NAME, "ra"));
        let service = offline_service(&server.url(), &store, dir.path());

        service.boot().await;

        assert!(service.status().signed_in);
        assert_eq!(store.names(), [token_name(USER)]);
        assert_no_requests(&requests).await;
    }

    #[tokio::test]
    async fn an_unmoved_0_6_0_sign_in_survives_offline_mode() {
        let mut server = server_for(&[&LEO]).await;
        let renewed = refresh_of(&mut server, &LEO, "ra0", "ra1").expect(1).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), Vec::new());
        let store = Arc::new(LegacyOnlyStore(MemoryStore::with(LEGACY_NAME, "ra0")));
        let auth = Auth::new(Api::new(reqwest::Client::new(), &server.url(), "key"), store.clone());
        let service = AccountService::new(auth, dir.path().to_path_buf(), true);

        service.boot().await;
        assert!(service.status().signed_in);

        service.set_offline_mode(false);
        service.sync_once().await.unwrap();

        renewed.assert_async().await;
        assert!(service.status().signed_in);
        assert_eq!(store.0.load(LEGACY_NAME).unwrap().as_deref(), Some("ra1"));
    }

    /// A start whose 0.6.0 entry (`token`) cannot be moved to the copy's account.
    fn unmoved_service(base: &str, root: &Path, token: &str, offline_mode: bool) -> (AccountService, Arc<LegacyOnlyStore>) {
        let store = Arc::new(LegacyOnlyStore(MemoryStore::with(LEGACY_NAME, token)));
        let auth = Auth::new(Api::new(reqwest::Client::new(), base, "key"), store.clone());
        (AccountService::new(auth, root.to_path_buf(), offline_mode), store)
    }

    #[tokio::test]
    async fn an_unmoved_0_6_0_sign_in_is_used_once_per_run() {
        let mut server = server_for(&[]).await;
        let renewed = refresh_of(&mut server, &LEO, "ra0", "ra1").expect(1).create_async().await;
        let again = refresh_of(&mut server, &LEO, "ra1", "ra2").expect(0).create_async().await;
        let overview = server
            .mock("POST", "/rest/v1/rpc/launcher_overview")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"games":[]}"#)
            .expect(2)
            .create_async()
            .await;
        mock_sync_of(&mut server, &LEO).await;
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), Vec::new());
        let (service, _) = unmoved_service(&server.url(), dir.path(), "ra0", false);

        service.boot().await;
        service.sync_once().await.unwrap();

        renewed.assert_async().await;
        again.assert_async().await;
        overview.assert_async().await;
    }

    #[tokio::test]
    async fn an_unmoved_0_6_0_sign_in_of_another_account_makes_that_one_current() {
        let mut server = server_for(&[&KIM]).await;
        refresh_of(&mut server, &KIM, "rb", "rb").expect(1).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        current_copy(dir.path(), &LEO, Vec::new());
        let (service, _) = unmoved_service(&server.url(), dir.path(), "rb", true);
        service.boot().await;

        service.set_offline_mode(false);
        service.sync_once().await.unwrap();

        assert_eq!(service.status().username.as_deref(), Some("kim"));
        assert_eq!(service.auth.active_account().await.as_deref(), Some(KIM.id));
        assert_eq!(games(&service), [KIM.game]);
        assert_eq!(games_of(dir.path(), &LEO), [LEO.game]);
    }

    #[tokio::test]
    async fn a_call_right_after_going_online_uses_the_unmoved_sign_in() {
        let mut server = mockito::Server::new_async().await;
        let renewed = refresh_of(&mut server, &LEO, "ra0", "ra1").expect(1).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), Vec::new());
        let (service, _) = unmoved_service(&server.url(), dir.path(), "ra0", true);
        service.boot().await;
        service.set_offline_mode(false);

        // The window loads the friends before the background sync ran.
        let (access, _) = service.server_call(|auth, _| async move { auth.access().await }).await.unwrap();

        assert_eq!(access, "access-ra1");
        assert!(service.status().signed_in);
        renewed.assert_async().await;
    }

    #[tokio::test]
    async fn logout_before_the_unmoved_sign_in_is_used_still_asks() {
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), vec![session()]);
        let (service, store) = unmoved_service(OFFLINE, dir.path(), "ra0", true);
        service.boot().await;
        service.set_offline_mode(false);

        assert_eq!(service.logout(false, no_game).await.unwrap_err().0, UNSENT);

        assert!(service.status().signed_in);
        assert_eq!(store.0.names(), [LEGACY_NAME]);
    }

    #[tokio::test]
    async fn an_unreadable_store_changes_nothing_on_an_offline_switch() {
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        current_copy(dir.path(), &LEO, Vec::new());
        let auth = Auth::new(Api::new(reqwest::Client::new(), OFFLINE, "key"), Arc::new(UnreadableStore));
        let service = AccountService::new(auth, dir.path().to_path_buf(), true);

        let error = service.switch_account(KIM.id, no_game).await.unwrap_err();

        assert!(error.0.contains("Zugriff verweigert"), "{}", error.0);
        assert_still_on(&service, dir.path(), &LEO).await;
    }

    #[tokio::test]
    async fn login_needs_online() {
        let mut server = mockito::Server::new_async().await;
        let requests = expect_no_requests(&mut server).await;
        let dir = tempfile::tempdir().unwrap();
        let service = offline_service(&server.url(), &Arc::new(MemoryStore::default()), dir.path());

        let error = service.login(LEO.email, "geheim", no_game).await.unwrap_err();

        assert_eq!(error.0, SIGN_IN_NEEDS_ONLINE);
        assert!(!service.status().signed_in);
        assert_no_requests(&requests).await;
    }

    #[tokio::test]
    async fn going_online_syncs() {
        let mut server = server_for(&[]).await;
        refresh_of(&mut server, &LEO, "ra", "ra2").expect(1).create_async().await;
        let overview = server
            .mock("POST", "/rest/v1/rpc/launcher_overview")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"games":[]}"#)
            .expect(1)
            .create_async()
            .await;
        // The rest of a sync (the profile); the overview above is asked for first.
        mock_sync_of(&mut server, &LEO).await;
        let dir = tempfile::tempdir().unwrap();
        saved_account(dir.path(), Overview::default(), Vec::new());
        let service = offline_service(&server.url(), &store_with(&[&LEO]), dir.path());
        service.boot().await;

        let status = service.set_offline_mode(false);
        assert!(!status.offline_mode);
        // The background loop is woken at once.
        tokio::time::timeout(Duration::from_secs(1), service.wake.notified()).await.unwrap();
        service.sync_once().await.unwrap();

        overview.assert_async().await;
        assert!(service.status().online);
    }

    #[tokio::test]
    async fn switch_in_offline_mode_parks() {
        let mut server = mockito::Server::new_async().await;
        let requests = expect_no_requests(&mut server).await;
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        current_copy(dir.path(), &LEO, vec![session()]);
        let store = store_with(&[&LEO, &KIM]);
        let service = offline_service(&server.url(), &store, dir.path());
        service.boot().await;

        let status = service.switch_account(KIM.id, no_game).await.unwrap();

        assert_eq!(status.username.as_deref(), Some("kim"));
        assert!(status.offline_mode);
        assert_eq!(games(&service), [KIM.game]);
        assert_eq!(service.accounts(), [KIM.known(true, true, 0), LEO.known(false, true, 1)]);
        assert_eq!(service.auth.active_account().await.as_deref(), Some(KIM.id));
        assert_eq!(entry(&store, &KIM).as_deref(), Some("rb"));
        assert_no_requests(&requests).await;
    }

    #[tokio::test]
    async fn switch_in_offline_mode_to_an_account_without_sign_in_asks_for_the_password() {
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        current_copy(dir.path(), &LEO, Vec::new());
        let service = offline_service(OFFLINE, &store_with(&[&LEO]), dir.path());

        let error = service.switch_account(KIM.id, no_game).await.unwrap_err();

        assert_eq!(error.0, SIGN_IN_AGAIN);
        assert_still_on(&service, dir.path(), &LEO).await;
    }

    #[tokio::test]
    async fn logout_in_offline_mode_asks_and_tells_the_server_nothing() {
        let mut server = server_for(&[&LEO]).await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(MemoryStore::default());
        let service = service(&server.url(), &store, dir.path());
        // Signed in with a session in memory, then offline.
        service.login(LEO.email, "geheim", no_game).await.unwrap();
        service.set_offline_mode(true);
        server.reset();
        let requests = expect_no_requests(&mut server).await;
        service.record_play(LEO.game, Utc::now(), Duration::from_secs(60));

        assert_eq!(service.logout(false, no_game).await.unwrap_err().0, UNSENT);
        service.logout(true, no_game).await.unwrap();

        assert!(!service.status().signed_in);
        assert_eq!(entry(&store, &LEO), None);
        assert_no_requests(&requests).await;
    }

    #[tokio::test]
    async fn a_late_signed_out_answer_in_offline_mode_tells_the_server_nothing() {
        let mut server = server_for(&[&LEO]).await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(MemoryStore::default());
        let service = service(&server.url(), &store, dir.path());
        service.login(LEO.email, "geheim", no_game).await.unwrap();
        service.set_offline_mode(true);
        server.reset();
        let requests = expect_no_requests(&mut server).await;

        assert!(service.signed_out(LEO.id, service.turn.load(Ordering::SeqCst)).await);

        assert_eq!(entry(&store, &LEO), None);
        assert_no_requests(&requests).await;
    }

    #[tokio::test]
    async fn forgetting_in_offline_mode_tells_the_server_nothing() {
        let mut server = mockito::Server::new_async().await;
        let requests = expect_no_requests(&mut server).await;
        let dir = tempfile::tempdir().unwrap();
        sleeping_copy(dir.path(), &KIM, Vec::new());
        current_copy(dir.path(), &LEO, Vec::new());
        let store = store_with(&[&LEO, &KIM]);
        let service = offline_service(&server.url(), &store, dir.path());

        service.forget_account(KIM.id, false).await.unwrap();

        assert_eq!(entry(&store, &KIM), None);
        assert_no_requests(&requests).await;
    }

    #[test]
    fn offline_mode_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings { offline_mode: true, ..Settings::default() };
        crate::settings::save(dir.path(), &settings).unwrap();
        let saved = std::fs::read_to_string(dir.path().join(crate::settings::SETTINGS_FILE)).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(saved["offlineMode"], true);

        let restarted = crate::settings::load(dir.path());
        let auth = Auth::new(Api::new(reqwest::Client::new(), OFFLINE, "key"), Arc::new(MemoryStore::default()));
        let service = AccountService::new(auth, dir.path().to_path_buf(), restarted.offline_mode);

        let status = serde_json::to_value(service.status()).unwrap();
        assert_eq!(status["offlineMode"], true);
    }

    #[test]
    fn open_website_only_knows_three_pages() {
        assert_eq!(website_url("signup"), Some("https://www.gamenest.cc/signup"));
        assert_eq!(website_url("reset"), Some("https://www.gamenest.cc/reset"));
        assert_eq!(website_url("rules"), Some("https://www.gamenest.cc/legal/rules"));
        assert_eq!(website_url("https://evil.example"), None);
        assert_eq!(website_url(""), None);
    }
}
