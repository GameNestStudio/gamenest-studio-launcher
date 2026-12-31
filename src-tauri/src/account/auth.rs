//! Signing in and keeping the access token fresh. Every account has its refresh token in the
//! `SecretStore`, the access token lives only in memory. One account at a time is in the slot and
//! talks to the server; the others sleep with their saved token.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::api::{Api, ApiError, Tokens};
use super::secret::{token_name, SecretStore, LEGACY_NAME};
use crate::error::{AppError, AppResult};

/// Refresh the access token when less than this is left.
const REFRESH_MARGIN: Duration = Duration::from_secs(300);

const SAVE_FAILED: &str =
    "Die Anmeldung konnte in der Windows-Anmeldeinformationsverwaltung nicht gespeichert werden.";

const FORGET_ACTIVE: &str = "Das angemeldete Konto lässt sich so nicht entfernen.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub user_id: String,
    pub email: String,
}

struct Session {
    access: String,
    refresh: String,
    expires_at: Instant,
    user_id: String,
    email: String,
}

impl Session {
    fn new(tokens: Tokens) -> Self {
        Self {
            expires_at: Instant::now() + Duration::from_secs(tokens.expires_in),
            access: tokens.access_token,
            refresh: tokens.refresh_token,
            user_id: tokens.user_id,
            email: tokens.email,
        }
    }

    fn info(&self) -> SessionInfo {
        SessionInfo { user_id: self.user_id.clone(), email: self.email.clone() }
    }

    fn fresh(&self) -> bool {
        self.expires_at > Instant::now() + REFRESH_MARGIN
    }
}

/// The active account. Without a session: parked, or not renewed yet (no connection).
#[derive(Default)]
struct Slot {
    account: Option<String>,
    session: Option<Session>,
    /// Signed in with the 0.6.0 entry, which could not be moved: renewals keep it current.
    from_legacy: bool,
}

impl Slot {
    fn signed_in(session: Session) -> Self {
        Self { account: Some(session.user_id.clone()), session: Some(session), from_legacy: false }
    }

    fn parked(user_id: &str) -> Self {
        Self { account: Some(user_id.to_string()), session: None, from_legacy: false }
    }

    fn holds(&self, user_id: &str) -> bool {
        self.account.as_deref() == Some(user_id)
    }
}

pub struct Auth {
    api: Api,
    secrets: Arc<dyn SecretStore>,
    /// Held across every refresh: the server rotates the refresh token, so two refreshes at once
    /// would use the same token twice and sign the player out.
    slot: tokio::sync::Mutex<Slot>,
}

impl Auth {
    pub fn new(api: Api, secrets: Arc<dyn SecretStore>) -> Self {
        Self { api, secrets, slot: tokio::sync::Mutex::new(Slot::default()) }
    }

    pub fn api(&self) -> &Api {
        &self.api
    }

    /// Without a saved refresh token there is no sign-in: a failed save leaves the slot as it was.
    pub async fn sign_in(&self, email: &str, password: &str) -> Result<SessionInfo, ApiError> {
        let mut slot = self.slot.lock().await;
        let tokens = self.api.sign_in(email, password).await?;
        if self.secrets.save(&token_name(&tokens.user_id), &tokens.refresh_token).is_err() {
            return Err(ApiError::Local(SAVE_FAILED.into()));
        }
        if !slot.holds(&tokens.user_id) {
            self.save_leaving(&mut slot);
        }
        let signed_in = Session::new(tokens);
        let info = signed_in.info();
        *slot = Slot::signed_in(signed_in);
        Ok(info)
    }

    /// Signs `user_id` in with its saved refresh token. `None`: nothing saved. A dead token clears
    /// the entry (`SignedOut`); without a connection it stays for the next try (`Offline`).
    /// A session `user_id` already has stays: its token in memory is the newest one.
    pub async fn restore(&self, user_id: &str) -> Result<Option<SessionInfo>, ApiError> {
        let mut slot = self.slot.lock().await;
        if !slot.holds(user_id) {
            self.save_leaving(&mut slot);
            *slot = Slot::parked(user_id);
        } else if let Some(current) = &slot.session {
            return Ok(Some(current.info()));
        }
        let Some(refresh) = self.saved(&token_name(user_id))? else {
            slot.session = None;
            return Ok(None);
        };
        self.renew(&mut slot, &refresh).await?;
        Ok(slot.session.as_ref().map(Session::info))
    }

    /// Like `restore` for the entry of 0.6.0, whose account only the server's answer tells.
    pub async fn restore_legacy(&self) -> Result<Option<SessionInfo>, ApiError> {
        let mut slot = self.slot.lock().await;
        let Some(refresh) = self.saved(LEGACY_NAME)? else {
            return Ok(None);
        };
        match self.api.refresh(&refresh).await {
            Ok(tokens) => {
                // The old entry goes only once the account has its own. Else the new token goes
                // under the old name: the server rotated the old one.
                let from_legacy = self.secrets.save(&token_name(&tokens.user_id), &tokens.refresh_token).is_err();
                if from_legacy {
                    let _ = self.secrets.save(LEGACY_NAME, &tokens.refresh_token);
                } else {
                    let _ = self.secrets.clear(LEGACY_NAME);
                }
                if !slot.holds(&tokens.user_id) {
                    self.save_leaving(&mut slot);
                }
                let signed_in = Session::new(tokens);
                let info = signed_in.info();
                *slot = Slot { from_legacy, ..Slot::signed_in(signed_in) };
                Ok(Some(info))
            }
            Err(ApiError::SignedOut) => {
                let _ = self.secrets.clear(LEGACY_NAME);
                Err(ApiError::SignedOut)
            }
            Err(error) => Err(error),
        }
    }

    /// Gives the entry of 0.6.0 to the account it belongs to, without the network. Runs without
    /// the session lock, so only before anything else uses this `Auth` (at construction).
    pub fn adopt_legacy(&self, user_id: &str) -> AppResult<()> {
        let Some(token) = self.secrets.load(LEGACY_NAME)? else {
            return Ok(());
        };
        let name = token_name(user_id);
        if self.secrets.load(&name)?.is_none() {
            self.secrets.save(&name, &token)?;
        }
        self.secrets.clear(LEGACY_NAME)
    }

    /// Makes a sleeping account the active one. The slot stays as it is unless the server renewed
    /// the token; without a connection the account gets the slot anyway, without a session. The
    /// account that leaves the slot saves its token once more (see `save_leaving`).
    pub async fn switch(&self, user_id: &str) -> Result<SessionInfo, ApiError> {
        let mut slot = self.slot.lock().await;
        let name = token_name(user_id);
        // The active account's newest token is the one in memory, even if saving it failed.
        let refresh = match slot.session.as_ref().filter(|_| slot.holds(user_id)) {
            Some(current) => current.refresh.clone(),
            None => self.saved(&name)?.ok_or(ApiError::SignedOut)?,
        };
        match self.api.refresh(&refresh).await {
            Ok(tokens) => {
                let _ = self.secrets.save(&name, &tokens.refresh_token);
                if !slot.holds(user_id) {
                    self.save_leaving(&mut slot);
                }
                let signed_in = Session::new(tokens);
                let info = signed_in.info();
                *slot = Slot::signed_in(signed_in);
                Ok(info)
            }
            Err(ApiError::SignedOut) => {
                let _ = self.secrets.clear(&name);
                Err(ApiError::SignedOut)
            }
            Err(ApiError::Offline) => {
                self.save_leaving(&mut slot);
                *slot = Slot::parked(user_id);
                Err(ApiError::Offline)
            }
            Err(error) => Err(error),
        }
    }

    /// Makes `user_id` the active account without asking the server. A session in the slot saves
    /// its token once more before it goes (see `save_leaving`).
    pub async fn park(&self, user_id: &str) {
        let mut slot = self.slot.lock().await;
        self.save_leaving(&mut slot);
        *slot = Slot::parked(user_id);
    }

    /// Like `park`, while nothing else holds this `Auth` yet (at construction): the account whose
    /// copy is current, so the first `access()` renews from its saved entry.
    pub fn start_with(&mut self, user_id: &str) {
        *self.slot.get_mut() = Slot::parked(user_id);
    }

    /// Whether the entry of 0.6.0 is still there (it stays when moving it failed).
    pub fn has_legacy(&self) -> bool {
        matches!(self.secrets.load(LEGACY_NAME), Ok(Some(_)))
    }

    /// Removes a sleeping account's saved sign-in; `online`: ends its session on the server first,
    /// if it can.
    pub async fn forget(&self, user_id: &str, online: bool) -> AppResult<()> {
        let slot = self.slot.lock().await;
        if slot.holds(user_id) {
            return Err(AppError::new(FORGET_ACTIVE));
        }
        let name = token_name(user_id);
        if online {
            if let Ok(Some(refresh)) = self.secrets.load(&name) {
                if let Ok(tokens) = self.api.refresh(&refresh).await {
                    let _ = self.api.sign_out(&tokens.access_token).await;
                }
            }
        }
        self.secrets.clear(&name)
    }

    /// Also `true` when the store cannot be read: the account may well have a saved sign-in.
    pub fn has_token(&self, user_id: &str) -> bool {
        !matches!(self.secrets.load(&token_name(user_id)), Ok(None))
    }

    /// Like `has_token`, but says so when the store cannot be read.
    pub fn saved_sign_in(&self, user_id: &str) -> Result<bool, ApiError> {
        Ok(self.saved(&token_name(user_id))?.is_some())
    }

    /// Whether `user_id` is signed in with a session from this run.
    pub async fn has_session(&self, user_id: &str) -> bool {
        let slot = self.slot.lock().await;
        slot.holds(user_id) && slot.session.is_some()
    }

    pub async fn active_account(&self) -> Option<String> {
        self.slot.lock().await.account.clone()
    }

    /// (access token, account id), refreshed first when it runs out within five minutes.
    pub async fn access(&self) -> Result<(String, String), ApiError> {
        let mut slot = self.slot.lock().await;
        if let Some(current) = slot.session.as_ref().filter(|current| current.fresh()) {
            return Ok((current.access.clone(), current.user_id.clone()));
        }
        let refresh = self.refresh_token(&slot)?;
        self.renew(&mut slot, &refresh).await?;
        let current = slot.session.as_ref().ok_or(ApiError::SignedOut)?;
        Ok((current.access.clone(), current.user_id.clone()))
    }

    /// After the server refused the access token (401).
    pub async fn force_refresh(&self) -> Result<(), ApiError> {
        let mut slot = self.slot.lock().await;
        let refresh = self.refresh_token(&slot)?;
        self.renew(&mut slot, &refresh).await
    }

    /// Ends the active session on the server if it can, and forgets its saved sign-in in any case,
    /// also the entry of 0.6.0 when it signed in with that one.
    pub async fn sign_out(&self) -> AppResult<()> {
        let mut slot = self.slot.lock().await;
        let Slot { account, session, from_legacy } = std::mem::take(&mut *slot);
        if let Some(current) = session {
            // Best effort: offline, the server session just stays unused.
            let _ = self.api.sign_out(&current.access).await;
        }
        if from_legacy {
            let _ = self.secrets.clear(LEGACY_NAME);
        }
        match account {
            Some(user_id) => self.secrets.clear(&token_name(&user_id)),
            None => Ok(()),
        }
    }

    fn saved(&self, name: &str) -> Result<Option<String>, ApiError> {
        self.secrets.load(name).map_err(|error| ApiError::Local(error.to_string()))
    }

    /// The refresh token in memory, or the saved one after a start without connection.
    fn refresh_token(&self, slot: &Slot) -> Result<String, ApiError> {
        match (&slot.session, &slot.account) {
            (Some(current), _) => Ok(current.refresh.clone()),
            (None, Some(user_id)) => self.saved(&token_name(user_id))?.ok_or(ApiError::SignedOut),
            (None, None) => Err(ApiError::SignedOut),
        }
    }

    /// Saves `refresh`, the newest token of the slot's account. If saving fails, this run keeps
    /// working and tries again when the account leaves the slot; if that fails too, the next start
    /// asks for the password. A sign-in from the 0.6.0 entry stays under the old name instead, like
    /// in `restore_legacy`: the server rotated the token saved there.
    fn save_newest(&self, slot: &mut Slot, refresh: &str) {
        let Some(user_id) = slot.account.as_deref() else { return };
        let saved = self.secrets.save(&token_name(user_id), refresh).is_ok();
        if slot.from_legacy {
            if saved {
                let _ = self.secrets.clear(LEGACY_NAME);
                slot.from_legacy = false;
            } else {
                let _ = self.secrets.save(LEGACY_NAME, refresh);
            }
        }
    }

    /// Before the slot's session goes: its token in memory is the newest, and saving it after the
    /// last renewal may have failed while the server rotated the saved one, so it is saved once
    /// more. Not when a new session of the same account takes the slot: its token is newer.
    fn save_leaving(&self, slot: &mut Slot) {
        if let Some(refresh) = slot.session.as_ref().map(|current| current.refresh.clone()) {
            self.save_newest(slot, &refresh);
        }
    }

    /// Swaps the active account's refresh token for new tokens and saves the new one at once.
    async fn renew(&self, slot: &mut Slot, refresh: &str) -> Result<(), ApiError> {
        let name = token_name(slot.account.as_deref().ok_or(ApiError::SignedOut)?);
        match self.api.refresh(refresh).await {
            Ok(tokens) => {
                self.save_newest(slot, &tokens.refresh_token);
                slot.session = Some(Session::new(tokens));
                Ok(())
            }
            Err(ApiError::SignedOut) => {
                slot.session = None;
                let _ = self.secrets.clear(&name);
                if slot.from_legacy {
                    let _ = self.secrets.clear(LEGACY_NAME);
                }
                Err(ApiError::SignedOut)
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::secret::{token_name, FlakyStore, LegacyOnlyStore, MemoryStore, NoSaveStore, UnreadableStore, LEGACY_NAME};
    use mockito::{Matcher, Mock, ServerGuard};
    use serde_json::json;

    const USER: &str = "6f1c2c1e-1111-4222-8333-944455556666";
    const USER_B: &str = "7a2d3d2f-2222-4333-9444-a55566667777";
    const OFFLINE: &str = "http://127.0.0.1:9";

    fn token_body(access: &str, refresh: &str, expires_in: u64) -> String {
        token_body_of(USER, access, refresh, expires_in)
    }

    fn token_body_of(user: &str, access: &str, refresh: &str, expires_in: u64) -> String {
        json!({
            "access_token": access,
            "token_type": "bearer",
            "expires_in": expires_in,
            "refresh_token": refresh,
            "user": {"id": user, "email": "spieler@example.test"}
        })
        .to_string()
    }

    fn auth_with(base: &str, store: &Arc<MemoryStore>) -> Auth {
        Auth::new(Api::new(reqwest::Client::new(), base, "key"), store.clone())
    }

    async fn mock_sign_in(server: &mut ServerGuard, expires_in: u64) -> Mock {
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "password".into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(token_body("access-1", "refresh-1", expires_in))
            .create_async()
            .await
    }

    /// Answers the refresh of `from` with the new refresh token `to` (and `access-<to>`).
    async fn mock_refresh(server: &mut ServerGuard, from: &str, to: &str, times: usize) -> Mock {
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .match_body(Matcher::Json(json!({ "refresh_token": from })))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(token_body(&format!("access-{to}"), to, 3600))
            .expect(times)
            .create_async()
            .await
    }

    #[tokio::test]
    async fn sign_in_saves_refresh_token_in_store() {
        let mut server = mockito::Server::new_async().await;
        mock_sign_in(&mut server, 3600).await;
        let store = Arc::new(MemoryStore::default());
        let auth = auth_with(&server.url(), &store);

        let info = auth.sign_in("spieler@example.test", "geheim").await.unwrap();

        assert_eq!(info, SessionInfo { user_id: USER.into(), email: "spieler@example.test".into() });
        assert_eq!(store.load(&token_name(USER)).unwrap().as_deref(), Some("refresh-1"));
        assert!(auth.has_token(USER));
        assert_eq!(auth.access().await.unwrap(), ("access-1".to_string(), USER.to_string()));
    }

    #[tokio::test]
    async fn failed_sign_in_saves_nothing() {
        let mut server = mockito::Server::new_async().await;
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::Any)
            .with_status(400)
            .with_header("content-type", "application/json")
            .with_body(r#"{"code":400,"error_code":"invalid_credentials","msg":"Invalid login credentials"}"#)
            .create_async()
            .await;
        let store = Arc::new(MemoryStore::default());
        let auth = auth_with(&server.url(), &store);

        let err = auth.sign_in("spieler@example.test", "falsch").await.unwrap_err();

        assert_eq!(err, ApiError::WrongPassword);
        assert_eq!(store.load(&token_name(USER)).unwrap(), None);
        assert!(!auth.has_token(USER));
    }

    #[tokio::test]
    async fn access_refreshes_shortly_before_expiry_and_saves_new_token() {
        let mut server = mockito::Server::new_async().await;
        mock_sign_in(&mut server, 60).await;
        let refresh = mock_refresh(&mut server, "refresh-1", "refresh-2", 1).await;
        let store = Arc::new(MemoryStore::default());
        let auth = auth_with(&server.url(), &store);
        auth.sign_in("spieler@example.test", "geheim").await.unwrap();

        let first = auth.access().await.unwrap(); // 60 s left: refresh
        let second = auth.access().await.unwrap(); // fresh now: no second refresh

        refresh.assert_async().await;
        assert_eq!(first, ("access-refresh-2".to_string(), USER.to_string()));
        assert_eq!(second, first);
        assert_eq!(store.load(&token_name(USER)).unwrap().as_deref(), Some("refresh-2"));
    }

    #[tokio::test]
    async fn parallel_access_refreshes_once() {
        // The server rotates the refresh token: a second refresh with the old one would sign the
        // player out everywhere.
        let mut server = mockito::Server::new_async().await;
        mock_sign_in(&mut server, 60).await;
        let refresh = mock_refresh(&mut server, "refresh-1", "refresh-2", 1).await;
        let store = Arc::new(MemoryStore::default());
        let auth = auth_with(&server.url(), &store);
        auth.sign_in("spieler@example.test", "geheim").await.unwrap();

        let (a, b) = tokio::join!(auth.access(), auth.access());

        refresh.assert_async().await;
        assert_eq!(a.unwrap(), b.unwrap());
        assert_eq!(store.load(&token_name(USER)).unwrap().as_deref(), Some("refresh-2"));
    }

    #[tokio::test]
    async fn force_refresh_renews_even_a_fresh_token() {
        let mut server = mockito::Server::new_async().await;
        mock_sign_in(&mut server, 3600).await;
        let refresh = mock_refresh(&mut server, "refresh-1", "refresh-2", 1).await;
        let store = Arc::new(MemoryStore::default());
        let auth = auth_with(&server.url(), &store);
        auth.sign_in("spieler@example.test", "geheim").await.unwrap();

        auth.force_refresh().await.unwrap();

        refresh.assert_async().await;
        assert_eq!(auth.access().await.unwrap().0, "access-refresh-2");
        assert_eq!(store.load(&token_name(USER)).unwrap().as_deref(), Some("refresh-2"));
    }

    #[tokio::test]
    async fn restore_signs_in_with_saved_token() {
        let mut server = mockito::Server::new_async().await;
        let refresh = mock_refresh(&mut server, "refresh-1", "refresh-2", 1).await;
        let store = Arc::new(MemoryStore::with(&token_name(USER), "refresh-1"));
        let auth = auth_with(&server.url(), &store);

        let info = auth.restore(USER).await.unwrap();

        refresh.assert_async().await;
        assert_eq!(info, Some(SessionInfo { user_id: USER.into(), email: "spieler@example.test".into() }));
        assert_eq!(store.load(&token_name(USER)).unwrap().as_deref(), Some("refresh-2"));
        assert_eq!(auth.access().await.unwrap().0, "access-refresh-2");
    }

    #[tokio::test]
    async fn restore_without_saved_login_is_none() {
        let store = Arc::new(MemoryStore::default());
        let auth = auth_with(OFFLINE, &store);

        assert_eq!(auth.restore(USER).await.unwrap(), None);
        assert!(!auth.has_token(USER));
    }

    #[tokio::test]
    async fn restore_with_dead_token_clears_store() {
        let mut server = mockito::Server::new_async().await;
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::Any)
            .with_status(400)
            .with_header("content-type", "application/json")
            .with_body(r#"{"code":400,"error_code":"refresh_token_already_used","msg":"Invalid Refresh Token"}"#)
            .create_async()
            .await;
        let store = Arc::new(MemoryStore::with(&token_name(USER), "refresh-old"));
        let auth = auth_with(&server.url(), &store);

        assert_eq!(auth.restore(USER).await.unwrap_err(), ApiError::SignedOut);

        assert_eq!(store.load(&token_name(USER)).unwrap(), None);
        assert!(!auth.has_token(USER));
        assert_eq!(auth.access().await.unwrap_err(), ApiError::SignedOut);
    }

    #[tokio::test]
    async fn restore_offline_keeps_store() {
        let store = Arc::new(MemoryStore::with(&token_name(USER), "refresh-1"));
        let auth = auth_with(OFFLINE, &store);

        assert_eq!(auth.restore(USER).await.unwrap_err(), ApiError::Offline);

        assert_eq!(store.load(&token_name(USER)).unwrap().as_deref(), Some("refresh-1"));
        assert!(auth.has_token(USER));
        // Still offline later: access says so, and the saved login stays.
        assert_eq!(auth.access().await.unwrap_err(), ApiError::Offline);
        assert_eq!(store.load(&token_name(USER)).unwrap().as_deref(), Some("refresh-1"));
    }

    #[tokio::test]
    async fn sign_out_clears_store_even_offline() {
        let store = Arc::new(MemoryStore::with(&token_name(USER), "refresh-1"));
        let auth = auth_with(OFFLINE, &store);
        auth.park(USER).await;

        auth.sign_out().await.unwrap();

        assert_eq!(store.load(&token_name(USER)).unwrap(), None);
        assert!(!auth.has_token(USER));
    }

    #[tokio::test]
    async fn sign_out_ends_the_session_on_the_server() {
        let mut server = mockito::Server::new_async().await;
        mock_sign_in(&mut server, 3600).await;
        let logout = server
            .mock("POST", "/auth/v1/logout")
            .match_query(Matcher::Any)
            .match_header("authorization", "Bearer access-1")
            .with_status(204)
            .create_async()
            .await;
        let store = Arc::new(MemoryStore::default());
        let auth = auth_with(&server.url(), &store);
        auth.sign_in("spieler@example.test", "geheim").await.unwrap();

        auth.sign_out().await.unwrap();

        logout.assert_async().await;
        assert_eq!(store.load(&token_name(USER)).unwrap(), None);
        assert_eq!(auth.access().await.unwrap_err(), ApiError::SignedOut);
    }

    #[tokio::test]
    async fn sign_in_with_broken_store_fails_cleanly() {
        let mut server = mockito::Server::new_async().await;
        mock_sign_in(&mut server, 3600).await;
        let auth = Auth::new(Api::new(reqwest::Client::new(), &server.url(), "key"), Arc::new(NoSaveStore::default()));

        let err = auth.sign_in("spieler@example.test", "geheim").await.unwrap_err();

        assert_eq!(
            err.to_string(),
            "Die Anmeldung konnte in der Windows-Anmeldeinformationsverwaltung nicht gespeichert werden."
        );
        assert_eq!(auth.access().await.unwrap_err(), ApiError::SignedOut);
    }

    async fn mock_sign_in_as(server: &mut ServerGuard, email: &str, user: &str, access: &str, refresh: &str) -> Mock {
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "password".into()))
            .match_body(Matcher::PartialJson(json!({ "email": email })))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(token_body_of(user, access, refresh, 3600))
            .create_async()
            .await
    }

    /// A signed in (access-a, ra), B sleeping with the saved token rb.
    async fn a_active_b_saved(server: &mut ServerGuard) -> (Arc<MemoryStore>, Auth) {
        mock_sign_in_as(server, "a@example.test", USER, "access-a", "ra").await;
        let store = Arc::new(MemoryStore::with(&token_name(USER_B), "rb"));
        let auth = auth_with(&server.url(), &store);
        auth.sign_in("a@example.test", "geheim").await.unwrap();
        (store, auth)
    }

    fn entry(store: &MemoryStore, user: &str) -> Option<String> {
        store.load(&token_name(user)).unwrap()
    }

    #[tokio::test]
    async fn sign_in_saves_under_the_account() {
        let mut server = mockito::Server::new_async().await;
        mock_sign_in(&mut server, 3600).await;
        let store = Arc::new(MemoryStore::default());
        let auth = auth_with(&server.url(), &store);

        auth.sign_in("spieler@example.test", "geheim").await.unwrap();

        assert_eq!(store.names(), [format!("refresh-token:{USER}")]);
        assert_eq!(auth.active_account().await.as_deref(), Some(USER));
    }

    #[tokio::test]
    async fn a_second_sign_in_keeps_the_first_token() {
        let mut server = mockito::Server::new_async().await;
        mock_sign_in_as(&mut server, "a@example.test", USER, "access-a", "ra").await;
        mock_sign_in_as(&mut server, "b@example.test", USER_B, "access-b", "rb").await;
        let store = Arc::new(MemoryStore::default());
        let auth = auth_with(&server.url(), &store);

        auth.sign_in("a@example.test", "geheim").await.unwrap();
        auth.sign_in("b@example.test", "geheim").await.unwrap();

        assert_eq!(entry(&store, USER).as_deref(), Some("ra"));
        assert_eq!(entry(&store, USER_B).as_deref(), Some("rb"));
        assert_eq!(auth.active_account().await.as_deref(), Some(USER_B));
        assert_eq!(auth.access().await.unwrap(), ("access-b".to_string(), USER_B.to_string()));
    }

    #[tokio::test]
    async fn switch_renews_the_other_account() {
        let mut server = mockito::Server::new_async().await;
        let (store, auth) = a_active_b_saved(&mut server).await;
        let refresh = server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .match_body(Matcher::Json(json!({ "refresh_token": "rb" })))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(token_body_of(USER_B, "access-b", "rb2", 3600))
            .expect(1)
            .create_async()
            .await;

        let info = auth.switch(USER_B).await.unwrap();

        refresh.assert_async().await;
        assert_eq!(info.user_id, USER_B);
        assert_eq!(entry(&store, USER_B).as_deref(), Some("rb2"));
        assert_eq!(entry(&store, USER).as_deref(), Some("ra"));
        assert_eq!(auth.access().await.unwrap(), ("access-b".to_string(), USER_B.to_string()));
    }

    #[tokio::test]
    async fn switch_to_a_dead_token_keeps_the_current_one() {
        let mut server = mockito::Server::new_async().await;
        let (store, auth) = a_active_b_saved(&mut server).await;
        let refresh = server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .with_status(400)
            .with_header("content-type", "application/json")
            .with_body(r#"{"code":400,"error_code":"refresh_token_not_found","msg":"Invalid Refresh Token"}"#)
            .expect(1)
            .create_async()
            .await;

        assert_eq!(auth.switch(USER_B).await.unwrap_err(), ApiError::SignedOut);

        assert_eq!(entry(&store, USER_B), None);
        assert_eq!(entry(&store, USER).as_deref(), Some("ra"));
        assert_eq!(auth.active_account().await.as_deref(), Some(USER));
        assert_eq!(auth.access().await.unwrap(), ("access-a".to_string(), USER.to_string()));
        refresh.assert_async().await; // A's access needed no request
    }

    #[tokio::test]
    async fn switch_without_a_saved_token_changes_nothing() {
        let mut server = mockito::Server::new_async().await;
        mock_sign_in(&mut server, 3600).await;
        let store = Arc::new(MemoryStore::default());
        let auth = auth_with(&server.url(), &store);
        auth.sign_in("spieler@example.test", "geheim").await.unwrap();

        assert_eq!(auth.switch(USER_B).await.unwrap_err(), ApiError::SignedOut);

        assert_eq!(auth.active_account().await.as_deref(), Some(USER));
        assert_eq!(auth.access().await.unwrap().0, "access-1");
    }

    #[tokio::test]
    async fn switch_without_network_parks_the_account() {
        let store = Arc::new(MemoryStore::with(&token_name(USER_B), "rb"));
        let auth = auth_with(OFFLINE, &store);
        auth.park(USER).await;

        assert_eq!(auth.switch(USER_B).await.unwrap_err(), ApiError::Offline);

        assert_eq!(auth.active_account().await.as_deref(), Some(USER_B));
        assert_eq!(entry(&store, USER_B).as_deref(), Some("rb"));
    }

    #[tokio::test]
    async fn an_unreadable_store_changes_nothing_on_switch() {
        let auth = Auth::new(Api::new(reqwest::Client::new(), OFFLINE, "key"), Arc::new(UnreadableStore));
        auth.park(USER).await;

        let err = auth.switch(USER_B).await.unwrap_err();

        assert!(err.to_string().contains("Zugriff verweigert"), "{err}");
        assert_eq!(auth.active_account().await.as_deref(), Some(USER));
        assert!(auth.has_token(USER_B));
    }

    #[tokio::test]
    async fn a_renewal_that_cannot_save_the_account_entry_keeps_the_old_one_current() {
        let mut server = mockito::Server::new_async().await;
        for (from, to) in [("r0", "r1"), ("r1", "r2")] {
            server
                .mock("POST", "/auth/v1/token")
                .match_query(Matcher::Any)
                .match_body(Matcher::Json(json!({"refresh_token": from})))
                .with_status(200)
                .with_header("content-type", "application/json")
                .with_body(token_body("access", to, 3600))
                .create_async()
                .await;
        }
        let store = Arc::new(LegacyOnlyStore(MemoryStore::with(LEGACY_NAME, "r0")));
        let auth = Auth::new(Api::new(reqwest::Client::new(), &server.url(), "key"), store.clone());
        auth.restore_legacy().await.unwrap();

        auth.force_refresh().await.unwrap();

        assert_eq!(store.0.names(), [LEGACY_NAME]);
        assert_eq!(store.0.load(LEGACY_NAME).unwrap().as_deref(), Some("r2"));
    }

    #[test]
    fn adopt_legacy_moves_the_old_entry() {
        let store = Arc::new(MemoryStore::with(LEGACY_NAME, "r0"));
        let auth = auth_with(OFFLINE, &store);

        auth.adopt_legacy(USER).unwrap();

        assert_eq!(store.names(), [token_name(USER)]);
        assert_eq!(entry(&store, USER).as_deref(), Some("r0"));
    }

    #[test]
    fn adopt_legacy_keeps_it_when_saving_fails() {
        let store = Arc::new(NoSaveStore(MemoryStore::with(LEGACY_NAME, "r0")));
        let auth = Auth::new(Api::new(reqwest::Client::new(), OFFLINE, "key"), store.clone());

        assert!(auth.adopt_legacy(USER).is_err());

        assert_eq!(store.0.names(), [LEGACY_NAME]);
    }

    #[test]
    fn adopt_legacy_with_both_drops_the_old_one() {
        let store = Arc::new(MemoryStore::with(LEGACY_NAME, "r0"));
        store.save(&token_name(USER), "r1").unwrap();
        let auth = auth_with(OFFLINE, &store);

        auth.adopt_legacy(USER).unwrap();

        assert_eq!(store.names(), [token_name(USER)]);
        assert_eq!(entry(&store, USER).as_deref(), Some("r1"));
    }

    #[tokio::test]
    async fn restore_legacy_learns_the_account() {
        let mut server = mockito::Server::new_async().await;
        let refresh = mock_refresh(&mut server, "r0", "r1", 1).await;
        let store = Arc::new(MemoryStore::with(LEGACY_NAME, "r0"));
        let auth = auth_with(&server.url(), &store);

        let info = auth.restore_legacy().await.unwrap();

        refresh.assert_async().await;
        assert_eq!(info.map(|info| info.user_id).as_deref(), Some(USER));
        assert_eq!(store.names(), [token_name(USER)]);
        assert_eq!(entry(&store, USER).as_deref(), Some("r1"));
        assert_eq!(auth.active_account().await.as_deref(), Some(USER));
        assert_eq!(auth.access().await.unwrap().0, "access-r1");
    }

    #[tokio::test]
    async fn restore_legacy_keeps_the_old_entry_when_saving_fails() {
        let mut server = mockito::Server::new_async().await;
        mock_refresh(&mut server, "r0", "r1", 1).await;
        let store = Arc::new(NoSaveStore(MemoryStore::with(LEGACY_NAME, "r0")));
        let auth = Auth::new(Api::new(reqwest::Client::new(), &server.url(), "key"), store.clone());

        assert!(auth.restore_legacy().await.unwrap().is_some());

        assert_eq!(store.0.names(), [LEGACY_NAME]);
    }

    #[tokio::test]
    async fn forget_signs_the_sleeping_account_out() {
        let mut server = mockito::Server::new_async().await;
        let (store, auth) = a_active_b_saved(&mut server).await;
        let refresh = mock_refresh(&mut server, "rb", "rb2", 1).await;
        let logout = server
            .mock("POST", "/auth/v1/logout")
            .match_query(Matcher::Any)
            .match_header("authorization", "Bearer access-rb2")
            .with_status(204)
            .expect(1)
            .create_async()
            .await;

        auth.forget(USER_B, true).await.unwrap();

        refresh.assert_async().await;
        logout.assert_async().await;
        assert_eq!(store.names(), [token_name(USER)]);
        assert!(auth.forget(USER, true).await.is_err());
        assert_eq!(entry(&store, USER).as_deref(), Some("ra"));
        assert_eq!(auth.access().await.unwrap().0, "access-a");
    }

    #[tokio::test]
    async fn restore_legacy_keeps_the_new_token_under_the_old_name_when_saving_fails() {
        let mut server = mockito::Server::new_async().await;
        mock_refresh(&mut server, "r0", "r1", 1).await;
        let store = Arc::new(LegacyOnlyStore(MemoryStore::with(LEGACY_NAME, "r0")));
        let auth = Auth::new(Api::new(reqwest::Client::new(), &server.url(), "key"), store.clone());

        assert!(auth.restore_legacy().await.unwrap().is_some());

        // The server rotated r0: keeping it would lose the sign-in at the next start.
        assert_eq!(store.0.names(), [LEGACY_NAME]);
        assert_eq!(store.0.load(LEGACY_NAME).unwrap().as_deref(), Some("r1"));
    }

    #[tokio::test]
    async fn restore_keeps_a_live_session() {
        let mut server = mockito::Server::new_async().await;
        mock_sign_in(&mut server, 3600).await;
        let refresh = server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .expect(0)
            .create_async()
            .await;
        let store = Arc::new(MemoryStore::default());
        let auth = auth_with(&server.url(), &store);
        auth.sign_in("spieler@example.test", "geheim").await.unwrap();

        let info = auth.restore(USER).await.unwrap();

        refresh.assert_async().await;
        assert_eq!(info.map(|info| info.user_id).as_deref(), Some(USER));
        assert_eq!(auth.access().await.unwrap().0, "access-1");
        assert_eq!(entry(&store, USER).as_deref(), Some("refresh-1"));
    }

    #[tokio::test]
    async fn sign_out_keeps_the_sleeping_entry() {
        let mut server = mockito::Server::new_async().await;
        let (store, auth) = a_active_b_saved(&mut server).await;

        auth.sign_out().await.unwrap();

        assert_eq!(entry(&store, USER), None);
        assert_eq!(entry(&store, USER_B).as_deref(), Some("rb"));
    }

    #[tokio::test]
    async fn a_dead_renew_keeps_the_sleeping_entry() {
        let mut server = mockito::Server::new_async().await;
        let (store, auth) = a_active_b_saved(&mut server).await;
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .match_body(Matcher::Json(json!({ "refresh_token": "ra" })))
            .with_status(400)
            .with_header("content-type", "application/json")
            .with_body(r#"{"code":400,"error_code":"refresh_token_not_found","msg":"Invalid Refresh Token"}"#)
            .expect(1)
            .create_async()
            .await;

        assert_eq!(auth.force_refresh().await.unwrap_err(), ApiError::SignedOut);

        assert_eq!(entry(&store, USER), None);
        assert_eq!(entry(&store, USER_B).as_deref(), Some("rb"));
    }

    #[tokio::test]
    async fn start_with_names_the_account_before_anything_ran() {
        let mut server = mockito::Server::new_async().await;
        let refresh = mock_refresh(&mut server, "refresh-1", "refresh-2", 1).await;
        let store = Arc::new(MemoryStore::with(&token_name(USER), "refresh-1"));
        let mut auth = auth_with(&server.url(), &store);

        auth.start_with(USER);

        assert_eq!(auth.active_account().await.as_deref(), Some(USER));
        assert_eq!(auth.access().await.unwrap(), ("access-refresh-2".to_string(), USER.to_string()));
        refresh.assert_async().await;
    }

    #[test]
    fn has_legacy_sees_the_old_entry() {
        let store = Arc::new(MemoryStore::with(LEGACY_NAME, "r0"));
        let auth = auth_with(OFFLINE, &store);
        assert!(auth.has_legacy());

        auth.adopt_legacy(USER).unwrap();

        assert!(!auth.has_legacy());
        let unreadable = Auth::new(Api::new(reqwest::Client::new(), OFFLINE, "key"), Arc::new(UnreadableStore));
        assert!(!unreadable.has_legacy());
    }

    /// Answers the refresh of `user`'s token `from` with the new refresh token `to`.
    async fn mock_refresh_of(server: &mut ServerGuard, user: &str, from: &str, to: &str, times: usize) -> Mock {
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .match_body(Matcher::Json(json!({ "refresh_token": from })))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(token_body_of(user, &format!("access-{to}"), to, 3600))
            .expect(times)
            .create_async()
            .await
    }

    /// A signed in with the password (ra), B sleeping with rb, then A renewed to ra2 while the
    /// Credential Manager refused to save: it still holds ra, which the server has used up.
    async fn a_renewed_unsaved(server: &mut ServerGuard) -> (Arc<FlakyStore>, Auth) {
        mock_sign_in_as(server, "a@example.test", USER, "access-a", "ra").await;
        let store = Arc::new(FlakyStore::default());
        store.store.save(&token_name(USER_B), "rb").unwrap();
        let auth = Auth::new(Api::new(reqwest::Client::new(), &server.url(), "key"), store.clone());
        auth.sign_in("a@example.test", "geheim").await.unwrap();
        mock_refresh_of(server, USER, "ra", "ra2", 1).await;
        store.refuse_saves.store(true, std::sync::atomic::Ordering::SeqCst);
        auth.force_refresh().await.unwrap();
        store.refuse_saves.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(entry(&store.store, USER).as_deref(), Some("ra"));
        (store, auth)
    }

    #[tokio::test]
    async fn a_renewal_that_could_not_be_saved_survives_switching_away_and_back() {
        let mut server = mockito::Server::new_async().await;
        let (store, auth) = a_renewed_unsaved(&mut server).await;
        mock_refresh_of(&mut server, USER_B, "rb", "rb2", 1).await;
        let back = mock_refresh_of(&mut server, USER, "ra2", "ra3", 1).await;
        let used_up = server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .match_body(Matcher::Json(json!({ "refresh_token": "ra" })))
            .with_status(400)
            .with_header("content-type", "application/json")
            .with_body(r#"{"code":400,"error_code":"refresh_token_already_used","msg":"Invalid Refresh Token"}"#)
            .expect(0)
            .create_async()
            .await;

        auth.switch(USER_B).await.unwrap();
        assert_eq!(entry(&store.store, USER).as_deref(), Some("ra2"));
        let info = auth.switch(USER).await.unwrap();

        back.assert_async().await;
        used_up.assert_async().await;
        assert_eq!(info.user_id, USER);
        assert_eq!(entry(&store.store, USER).as_deref(), Some("ra3"));
        assert_eq!(entry(&store.store, USER_B).as_deref(), Some("rb2"));
        assert_eq!(auth.access().await.unwrap(), ("access-ra3".to_string(), USER.to_string()));
    }

    #[tokio::test]
    async fn a_sign_in_or_park_saves_the_leaving_token_once_more() {
        let mut server = mockito::Server::new_async().await;
        let (store, auth) = a_renewed_unsaved(&mut server).await;
        mock_sign_in_as(&mut server, "b@example.test", USER_B, "access-b", "rb-new").await;

        auth.sign_in("b@example.test", "geheim").await.unwrap();

        assert_eq!(entry(&store.store, USER).as_deref(), Some("ra2"));

        // The same for B, whose renewal could not be saved either, when A gets the slot back.
        mock_refresh_of(&mut server, USER_B, "rb-new", "rb2", 1).await;
        store.refuse_saves.store(true, std::sync::atomic::Ordering::SeqCst);
        auth.force_refresh().await.unwrap();
        store.refuse_saves.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(entry(&store.store, USER_B).as_deref(), Some("rb-new"));

        auth.park(USER).await;

        assert_eq!(entry(&store.store, USER_B).as_deref(), Some("rb2"));
        assert_eq!(entry(&store.store, USER).as_deref(), Some("ra2"));
    }

    #[tokio::test]
    async fn sign_out_clears_the_0_6_0_entry_it_signed_in_with() {
        let mut server = mockito::Server::new_async().await;
        mock_refresh(&mut server, "r0", "r1", 1).await;
        let store = Arc::new(LegacyOnlyStore(MemoryStore::with(LEGACY_NAME, "r0")));
        let auth = Auth::new(Api::new(reqwest::Client::new(), &server.url(), "key"), store.clone());
        auth.restore_legacy().await.unwrap();
        assert_eq!(store.0.names(), [LEGACY_NAME]);

        auth.sign_out().await.unwrap();

        // Else the next start would sign the player in again with it.
        assert!(store.0.names().is_empty());
    }

    #[tokio::test]
    async fn forget_offline_only_clears() {
        let mut server = mockito::Server::new_async().await;
        let request = server.mock("POST", Matcher::Any).expect(0).create_async().await;
        let store = Arc::new(MemoryStore::with(&token_name(USER_B), "rb"));
        let auth = auth_with(&server.url(), &store);

        auth.forget(USER_B, false).await.unwrap();

        request.assert_async().await;
        assert!(store.names().is_empty());
        assert!(!auth.has_token(USER_B));
    }
}
