//! Sends the queue to the server and fetches the server's copy back.
//!
//! Only what the server answered for leaves the queue: a lost answer means everything stays and
//! goes again next time (the server takes session ids and unlocks twice without harm). What the
//! server refuses for good goes to `rejected.log` and is never sent again.

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::api::{ApiError, ProfileRow};
use super::auth::Auth;
use super::store::{LocalAccount, Overview, Pending, SessionKind};
use crate::error::AppResult;

/// The server takes at most this many entries per call.
const BATCH: usize = 500;
/// A PC clock further off than this gets its times corrected when sending.
const MAX_SKEW_SECONDS: i64 = 60;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub sent: usize,
    pub rejected: usize,
}

#[derive(Deserialize)]
struct SessionAnswer {
    accepted: Vec<String>,
    rejected: Vec<SessionRejected>,
}

#[derive(Deserialize)]
struct SessionRejected {
    id: Option<String>,
    reason: String,
}

#[derive(Deserialize)]
struct UnlockAnswer {
    accepted: usize,
    rejected: Vec<UnlockRejected>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnlockRejected {
    game_id: Option<String>,
    achievement_id: Option<String>,
    reason: String,
}

pub async fn sync(auth: &Auth, local: &Mutex<Option<LocalAccount>>) -> Result<SyncReport, ApiError> {
    sync_at(auth, local, Utc::now).await
}

/// `sync` with the PC clock passed in, so tests can pin it.
pub(crate) async fn sync_at(
    auth: &Auth,
    local: &Mutex<Option<LocalAccount>>,
    pc_now: impl Fn() -> DateTime<Utc>,
) -> Result<SyncReport, ApiError> {
    let Some((user_id, queue)) = snapshot(local) else {
        return Ok(SyncReport::default());
    };
    let mut report = SyncReport::default();

    // 1. PC clock minus server clock. The queue keeps the PC's times; only what is sent moves.
    let pc_time = pc_now();
    let skew = (pc_time - auth.api().server_time().await?).num_seconds();
    let shift = if skew.abs() > MAX_SKEW_SECONDS { TimeDelta::seconds(skew) } else { TimeDelta::zero() };

    // 2. Games added to the library.
    for item in &queue {
        let Pending::Add { game_id, .. } = item else { continue };
        let sent = std::slice::from_ref(item);
        match call::<Value>(auth, &user_id, "launcher_add_to_library", &json!({ "p_game_id": game_id })).await {
            Ok(_) => {
                report.sent += 1;
                update(local, &user_id, |account| account.remove_sent(sent))?;
            }
            // Never valid, so never sent again.
            Err(ApiError::Server(message)) if message == "invalid_game_id" => {
                report.rejected += 1;
                let line = format!("Spiel {game_id}: invalid_game_id");
                update(local, &user_id, |account| {
                    account.remove_sent(sent)?;
                    account.log_rejected(&[line])
                })?;
            }
            Err(error) => return Err(error),
        }
    }

    // 3. Play sessions.
    let sessions: Vec<Pending> = queue.iter().filter(|item| matches!(item, Pending::Session { .. })).cloned().collect();
    for batch in sessions.chunks(BATCH) {
        let body: Vec<Value> = batch
            .iter()
            .filter_map(|item| match item {
                Pending::Session { id, game_id, started_at, ended_at, kind } => Some(json!({
                    "id": id.to_string(),
                    "gameId": game_id,
                    "startedAt": shifted(started_at, shift),
                    "endedAt": shifted(ended_at, shift),
                    "kind": match kind { SessionKind::Play => "play", SessionKind::Import => "import" },
                })),
                _ => None,
            })
            .collect();
        let answer: SessionAnswer = call(auth, &user_id, "launcher_record_sessions", &json!({ "p_sessions": body })).await?;
        // Ids compared as UUIDs: the server may write them differently than we do.
        let accepted: HashSet<Uuid> = answer.accepted.iter().filter_map(|id| Uuid::parse_str(id).ok()).collect();
        report.sent += batch.iter().filter(|item| session_id(item).is_some_and(|id| accepted.contains(&id))).count();
        report.rejected += answer.rejected.len();
        let lines: Vec<String> = answer.rejected.iter().map(|rejected| session_line(batch, rejected)).collect();
        update(local, &user_id, |account| {
            account.remove_sent(batch)?;
            account.log_rejected(&lines)
        })?;
    }

    // 4. Achievements.
    let unlocks: Vec<Pending> = queue.iter().filter(|item| matches!(item, Pending::Unlock { .. })).cloned().collect();
    for batch in unlocks.chunks(BATCH) {
        let body: Vec<Value> = batch
            .iter()
            .filter_map(|item| match item {
                Pending::Unlock { game_id, achievement_id, unlocked_at } => Some(json!({
                    "gameId": game_id,
                    "achievementId": achievement_id,
                    "unlockedAt": shifted(unlocked_at, shift),
                })),
                _ => None,
            })
            .collect();
        let answer: UnlockAnswer = call(auth, &user_id, "launcher_unlock_achievements", &json!({ "p_unlocks": body })).await?;
        report.sent += answer.accepted;
        report.rejected += answer.rejected.len();
        let lines: Vec<String> = answer
            .rejected
            .iter()
            .map(|rejected| {
                format!(
                    "Erfolg {}/{}: {}",
                    rejected.game_id.as_deref().unwrap_or("?"),
                    rejected.achievement_id.as_deref().unwrap_or("?"),
                    rejected.reason
                )
            })
            .collect();
        update(local, &user_id, |account| {
            account.remove_sent(batch)?;
            account.log_rejected(&lines)
        })?;
    }

    // 5. The server's copy.
    let overview: Overview = call(auth, &user_id, "launcher_overview", &json!({})).await?;
    update(local, &user_id, |account| account.set_overview(overview))?;

    // 6. Name and "member since". Nice to have: only a lost account stops the sync here.
    match profile(auth, &user_id).await {
        Ok(profile) => update(local, &user_id, |account| account.set_profile(profile.username, profile.created_at))?,
        Err(ApiError::SignedOut) => return Err(ApiError::SignedOut),
        Err(_) => {}
    }

    Ok(report)
}

/// An rpc call for `user_id`; a refused access token is refreshed once and the call tried again.
pub(crate) async fn call<T: DeserializeOwned>(auth: &Auth, user_id: &str, name: &str, body: &Value) -> Result<T, ApiError> {
    let access = access_for(auth, user_id).await?;
    match auth.api().rpc(&access, name, body).await {
        Err(ApiError::Unauthorized) => {
            auth.force_refresh().await?;
            let access = access_for(auth, user_id).await?;
            auth.api().rpc(&access, name, body).await
        }
        answer => answer,
    }
}

async fn profile(auth: &Auth, user_id: &str) -> Result<ProfileRow, ApiError> {
    let access = access_for(auth, user_id).await?;
    match auth.api().profile(&access, user_id).await {
        Err(ApiError::Unauthorized) => {
            auth.force_refresh().await?;
            let access = access_for(auth, user_id).await?;
            auth.api().profile(&access, user_id).await
        }
        answer => answer,
    }
}

/// The access token, but only while `user_id` is the one signed in: the queue of one account
/// never goes out with another account's token.
pub(crate) async fn access_for(auth: &Auth, user_id: &str) -> Result<String, ApiError> {
    let (access, signed_in) = auth.access().await?;
    if signed_in == user_id {
        Ok(access)
    } else {
        Err(ApiError::SignedOut)
    }
}

fn lock(local: &Mutex<Option<LocalAccount>>) -> std::sync::MutexGuard<'_, Option<LocalAccount>> {
    local.lock().unwrap_or_else(PoisonError::into_inner)
}

fn snapshot(local: &Mutex<Option<LocalAccount>>) -> Option<(String, Vec<Pending>)> {
    lock(local).as_ref().map(|account| (account.info.user_id.clone(), account.queue.clone()))
}

/// Changes the local copy, but only if the account that started this sync is still signed in.
/// Never called across an `await`: the lock is held only for the change itself.
fn update(
    local: &Mutex<Option<LocalAccount>>,
    user_id: &str,
    change: impl FnOnce(&mut LocalAccount) -> AppResult<()>,
) -> Result<(), ApiError> {
    match lock(local).as_mut() {
        Some(account) if account.info.user_id == user_id => {
            change(account).map_err(|error| ApiError::Local(error.to_string()))
        }
        _ => Err(ApiError::SignedOut),
    }
}

fn shifted(time: &str, shift: TimeDelta) -> String {
    if shift.is_zero() {
        return time.to_string();
    }
    match DateTime::parse_from_rfc3339(time) {
        Ok(time) => (time.with_timezone(&Utc) - shift).to_rfc3339_opts(SecondsFormat::Secs, true),
        Err(_) => time.to_string(),
    }
}

fn session_id(item: &Pending) -> Option<Uuid> {
    match item {
        Pending::Session { id, .. } => Some(*id),
        _ => None,
    }
}

fn session_line(batch: &[Pending], rejected: &SessionRejected) -> String {
    let id = rejected.id.as_deref().and_then(|id| Uuid::parse_str(id).ok());
    let item = batch.iter().find(|item| id.is_some() && session_id(item) == id);
    match item {
        Some(Pending::Session { id, game_id, started_at, ended_at, .. }) => {
            format!("Sitzung {id} {game_id} {started_at} bis {ended_at}: {}", rejected.reason)
        }
        _ => format!("Sitzung {}: {}", rejected.id.as_deref().unwrap_or("?"), rejected.reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::api::Api;
    use crate::account::secret::MemoryStore;
    use crate::account::store::{AccountInfo, SessionKind};
    use chrono::TimeZone;
    use mockito::{Matcher, Mock, ServerGuard};
    use serde_json::json;
    use std::sync::Arc;
    use uuid::Uuid;

    const USER: &str = "6f1c2c1e-1111-4222-8333-944455556666";

    fn token_body(access: &str, refresh: &str) -> String {
        json!({
            "access_token": access, "token_type": "bearer", "expires_in": 3600, "refresh_token": refresh,
            "user": {"id": USER, "email": "spieler@example.test"}
        })
        .to_string()
    }

    fn http_date(time: DateTime<Utc>) -> String {
        time.format("%a, %d %b %Y %H:%M:%S GMT").to_string()
    }

    fn session(game_id: &str, started_at: &str, ended_at: &str) -> Pending {
        Pending::Session {
            id: Uuid::new_v4(),
            game_id: game_id.into(),
            started_at: started_at.into(),
            ended_at: ended_at.into(),
            kind: SessionKind::Play,
        }
    }

    fn session_id(item: &Pending) -> Uuid {
        match item {
            Pending::Session { id, .. } => *id,
            other => panic!("{other:?}"),
        }
    }

    struct Setup {
        server: ServerGuard,
        auth: Auth,
        local: Arc<Mutex<Option<LocalAccount>>>,
        dir: tempfile::TempDir,
    }

    async fn setup(items: Vec<Pending>) -> Setup {
        let mut server = mockito::Server::new_async().await;
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "password".into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(token_body("access-1", "refresh-1"))
            .create_async()
            .await;
        let auth = Auth::new(Api::new(reqwest::Client::new(), &server.url(), "key"), Arc::new(MemoryStore::default()));
        auth.sign_in("spieler@example.test", "geheim").await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let info = AccountInfo { user_id: USER.into(), email: "spieler@example.test".into(), username: None, member_since: None };
        let mut account = LocalAccount::open(dir.path(), info).unwrap();
        account.push(items).unwrap();
        Setup { server, auth, local: Arc::new(Mutex::new(Some(account))), dir }
    }

    impl Setup {
        fn queue(&self) -> Vec<Pending> {
            self.local.lock().unwrap().as_ref().unwrap().queue.clone()
        }

        async fn mock_health(&mut self, server_now: DateTime<Utc>) -> Mock {
            self.server
                .mock("GET", "/auth/v1/health")
                .with_status(200)
                .with_header("date", &http_date(server_now))
                .with_body(r#"{"name":"GoTrue"}"#)
                .create_async()
                .await
        }

        async fn mock_rpc(&mut self, name: &str, status: usize, body: &str) -> Mock {
            self.server
                .mock("POST", format!("/rest/v1/rpc/{name}").as_str())
                .with_status(status)
                .with_header("content-type", "application/json")
                .with_body(body)
                .create_async()
                .await
        }

        async fn mock_overview_and_profile(&mut self, overview: &str) {
            self.mock_rpc("launcher_overview", 200, overview).await;
            self.server
                .mock("GET", "/rest/v1/profiles")
                .match_query(Matcher::Any)
                .with_status(200)
                .with_header("content-type", "application/json")
                .with_body(r#"[{"username":"leo","created_at":"2026-03-01T12:00:00+00:00"}]"#)
                .create_async()
                .await;
        }
    }

    const EMPTY_OVERVIEW: &str = r#"{"games":[]}"#;

    #[tokio::test]
    async fn sync_sends_queue_then_stores_overview() {
        let first = session("twisty-turvy", "2026-12-06T09:00:00Z", "2026-12-06T09:30:00Z");
        let second = session("twisty-turvy", "2026-12-06T10:00:00Z", "2026-12-06T10:30:00Z");
        let unlock = Pending::Unlock {
            game_id: "twisty-turvy".into(),
            achievement_id: "first-flip".into(),
            unlocked_at: "2026-12-06T09:10:00Z".into(),
        };
        let add = Pending::Add { game_id: "twisty-turvy".into(), at: "2026-12-06T08:00:00Z".into() };
        let mut s = setup(vec![add, first.clone(), second.clone(), unlock]).await;
        s.mock_health(Utc::now()).await;
        let added = s
            .server
            .mock("POST", "/rest/v1/rpc/launcher_add_to_library")
            .match_header("authorization", "Bearer access-1")
            .match_body(Matcher::Json(json!({"p_game_id": "twisty-turvy"})))
            .with_status(204)
            .create_async()
            .await;
        let (id1, id2) = (session_id(&first), session_id(&second));
        let recorded = s
            .server
            .mock("POST", "/rest/v1/rpc/launcher_record_sessions")
            .match_body(Matcher::Json(json!({"p_sessions": [
                {"id": id1.to_string(), "gameId": "twisty-turvy", "startedAt": "2026-12-06T09:00:00Z", "endedAt": "2026-12-06T09:30:00Z", "kind": "play"},
                {"id": id2.to_string(), "gameId": "twisty-turvy", "startedAt": "2026-12-06T10:00:00Z", "endedAt": "2026-12-06T10:30:00Z", "kind": "play"},
            ]})))
            .with_status(200)
            .with_header("content-type", "application/json")
            // The server may write ids in capitals: compared as UUIDs, not as text.
            .with_body(json!({"accepted": [id1.to_string().to_uppercase(), id2.to_string()], "rejected": []}).to_string())
            .create_async()
            .await;
        let unlocked = s
            .server
            .mock("POST", "/rest/v1/rpc/launcher_unlock_achievements")
            .match_body(Matcher::Json(json!({"p_unlocks": [
                {"gameId": "twisty-turvy", "achievementId": "first-flip", "unlockedAt": "2026-12-06T09:10:00Z"},
            ]})))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"accepted":1,"rejected":[]}"#)
            .create_async()
            .await;
        let overview = json!({"games": [{
            "gameId": "twisty-turvy", "addedAt": "2026-12-06T08:00:00+00:00", "playtimeSeconds": 3600,
            "lastPlayedAt": "2026-12-06T10:30:00+00:00", "unlocked": {"first-flip": "2026-12-06T09:10:00+00:00"}
        }]})
        .to_string();
        s.mock_overview_and_profile(&overview).await;

        let report = sync(&s.auth, &s.local).await.unwrap();

        added.assert_async().await;
        recorded.assert_async().await;
        unlocked.assert_async().await;
        assert_eq!(report, SyncReport { sent: 4, rejected: 0 });
        assert!(s.queue().is_empty());
        let again = LocalAccount::load_current(s.dir.path()).unwrap();
        assert!(again.queue.is_empty());
        assert_eq!(again.overview.games[0].playtime_seconds, 3600);
        assert_eq!(again.info.username.as_deref(), Some("leo"));
        assert_eq!(again.info.member_since.as_deref(), Some("2026-03-01T12:00:00+00:00"));
        assert_eq!(again.library()[0].playtime_minutes, 60.0);
    }

    #[tokio::test]
    async fn rejected_items_leave_queue_and_are_logged() {
        let item = session("twisty-turvy", "2026-12-06T09:00:00Z", "2026-12-06T09:30:00Z");
        let id = session_id(&item);
        let mut s = setup(vec![item]).await;
        s.mock_health(Utc::now()).await;
        let answer = json!({"accepted": [], "rejected": [{"id": id.to_string(), "reason": "in_future"}]}).to_string();
        s.mock_rpc("launcher_record_sessions", 200, &answer).await;
        s.mock_overview_and_profile(EMPTY_OVERVIEW).await;

        let report = sync(&s.auth, &s.local).await.unwrap();

        assert_eq!(report, SyncReport { sent: 0, rejected: 1 });
        assert!(s.queue().is_empty());
        let log = std::fs::read_to_string(s.dir.path().join("accounts").join(USER).join("rejected.log")).unwrap();
        assert_eq!(log.lines().count(), 1);
        assert!(log.contains(&id.to_string()) && log.contains("in_future"), "{log}");
    }

    #[tokio::test]
    async fn lost_answer_keeps_queue() {
        let items = vec![
            session("twisty-turvy", "2026-12-06T09:00:00Z", "2026-12-06T09:30:00Z"),
            session("twisty-turvy", "2026-12-06T10:00:00Z", "2026-12-06T10:30:00Z"),
        ];
        let mut s = setup(items.clone()).await;
        s.mock_health(Utc::now()).await;
        s.mock_rpc("launcher_record_sessions", 502, "<html>Bad Gateway</html>").await;

        let err = sync(&s.auth, &s.local).await.unwrap_err();

        assert_eq!(err, ApiError::Offline);
        assert_eq!(s.queue(), items);
        assert_eq!(LocalAccount::load_current(s.dir.path()).unwrap().queue, items);
    }

    #[tokio::test]
    async fn invalid_game_id_is_rejected_not_retried_forever() {
        let add = Pending::Add { game_id: "twisty-turvy".into(), at: "2026-12-06T08:00:00Z".into() };
        let mut s = setup(vec![add]).await;
        s.mock_health(Utc::now()).await;
        let body = json!({"code": "22023", "details": null, "hint": null, "message": "invalid_game_id"}).to_string();
        s.mock_rpc("launcher_add_to_library", 400, &body).await;
        s.mock_overview_and_profile(EMPTY_OVERVIEW).await;

        let report = sync(&s.auth, &s.local).await.unwrap();

        assert_eq!(report, SyncReport { sent: 0, rejected: 1 });
        assert!(s.queue().is_empty());
    }

    #[tokio::test]
    async fn batches_hold_at_most_500() {
        let items: Vec<Pending> = (0..1201)
            .map(|_| session("twisty-turvy", "2026-12-06T09:00:00Z", "2026-12-06T09:01:00Z"))
            .collect();
        let mut s = setup(items).await;
        s.mock_health(Utc::now()).await;
        let sizes = Arc::new(Mutex::new(Vec::new()));
        let seen = sizes.clone();
        s.server
            .mock("POST", "/rest/v1/rpc/launcher_record_sessions")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body_from_request(move |request| {
                let body: Value = serde_json::from_slice(request.body().unwrap()).unwrap();
                let ids: Vec<Value> = body["p_sessions"].as_array().unwrap().iter().map(|s| s["id"].clone()).collect();
                seen.lock().unwrap().push(ids.len());
                json!({"accepted": ids, "rejected": []}).to_string().into_bytes()
            })
            .expect(3)
            .create_async()
            .await;
        s.mock_overview_and_profile(EMPTY_OVERVIEW).await;

        let report = sync(&s.auth, &s.local).await.unwrap();

        assert_eq!(*sizes.lock().unwrap(), vec![500, 500, 201]);
        assert_eq!(report.sent, 1201);
        assert!(s.queue().is_empty());
    }

    #[tokio::test]
    async fn clock_ahead_is_corrected() {
        // The PC clock runs two hours ahead of the server.
        let pc_now = Utc.with_ymd_and_hms(2026, 12, 6, 12, 0, 0).unwrap();
        let item = session("twisty-turvy", "2026-12-06T11:00:00Z", "2026-12-06T11:30:00Z");
        let unlock = Pending::Unlock {
            game_id: "twisty-turvy".into(),
            achievement_id: "first-flip".into(),
            unlocked_at: "2026-12-06T11:45:00Z".into(),
        };
        let id = session_id(&item);
        let mut s = setup(vec![item.clone(), unlock.clone()]).await;
        s.mock_health(Utc.with_ymd_and_hms(2026, 12, 6, 10, 0, 0).unwrap()).await;
        let recorded = s
            .server
            .mock("POST", "/rest/v1/rpc/launcher_record_sessions")
            .match_body(Matcher::Json(json!({"p_sessions": [
                {"id": id.to_string(), "gameId": "twisty-turvy", "startedAt": "2026-12-06T09:00:00Z", "endedAt": "2026-12-06T09:30:00Z", "kind": "play"},
            ]})))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(json!({"accepted": [id.to_string()], "rejected": []}).to_string())
            .create_async()
            .await;
        let unlocked = s
            .server
            .mock("POST", "/rest/v1/rpc/launcher_unlock_achievements")
            .match_body(Matcher::Json(json!({"p_unlocks": [
                {"gameId": "twisty-turvy", "achievementId": "first-flip", "unlockedAt": "2026-12-06T09:45:00Z"},
            ]})))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"accepted":1,"rejected":[]}"#)
            .create_async()
            .await;
        s.mock_overview_and_profile(EMPTY_OVERVIEW).await;

        sync_at(&s.auth, &s.local, || pc_now).await.unwrap();

        recorded.assert_async().await;
        unlocked.assert_async().await;
        assert!(s.queue().is_empty());
    }

    #[tokio::test]
    async fn small_clock_difference_is_left_alone() {
        let pc_now = Utc.with_ymd_and_hms(2026, 12, 6, 12, 0, 0).unwrap();
        let item = session("twisty-turvy", "2026-12-06T11:00:00Z", "2026-12-06T11:30:00Z");
        let id = session_id(&item);
        let mut s = setup(vec![item]).await;
        s.mock_health(Utc.with_ymd_and_hms(2026, 12, 6, 11, 59, 10).unwrap()).await; // 50 s
        let recorded = s
            .server
            .mock("POST", "/rest/v1/rpc/launcher_record_sessions")
            .match_body(Matcher::PartialJson(json!({"p_sessions": [{"startedAt": "2026-12-06T11:00:00Z"}]})))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(json!({"accepted": [id.to_string()], "rejected": []}).to_string())
            .create_async()
            .await;
        s.mock_overview_and_profile(EMPTY_OVERVIEW).await;

        sync_at(&s.auth, &s.local, || pc_now).await.unwrap();

        recorded.assert_async().await;
    }

    #[tokio::test]
    async fn expired_access_token_refreshes_and_retries_once() {
        let mut s = setup(Vec::new()).await;
        s.mock_health(Utc::now()).await;
        let refresh = s
            .server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .match_body(Matcher::Json(json!({"refresh_token": "refresh-1"})))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(token_body("access-2", "refresh-2"))
            .expect(1)
            .create_async()
            .await;
        let refused = s
            .server
            .mock("POST", "/rest/v1/rpc/launcher_overview")
            .match_header("authorization", "Bearer access-1")
            .with_status(401)
            .with_header("content-type", "application/json")
            .with_body(r#"{"code":"PGRST303","details":null,"hint":null,"message":"JWT expired"}"#)
            .expect(1)
            .create_async()
            .await;
        let accepted = s
            .server
            .mock("POST", "/rest/v1/rpc/launcher_overview")
            .match_header("authorization", "Bearer access-2")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(EMPTY_OVERVIEW)
            .expect(1)
            .create_async()
            .await;
        s.server
            .mock("GET", "/rest/v1/profiles")
            .match_query(Matcher::Any)
            .match_header("authorization", "Bearer access-2")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"[{"username":"leo","created_at":"2026-03-01T12:00:00+00:00"}]"#)
            .create_async()
            .await;

        sync(&s.auth, &s.local).await.unwrap();

        refresh.assert_async().await;
        refused.assert_async().await;
        accepted.assert_async().await;
    }

    #[tokio::test]
    async fn items_added_during_sync_stay_queued() {
        let sent = session("twisty-turvy", "2026-12-06T09:00:00Z", "2026-12-06T09:30:00Z");
        let id = session_id(&sent);
        let mut s = setup(vec![sent]).await;
        s.mock_health(Utc::now()).await;
        // A game ends while the queue is on its way.
        let late = session("twisty-turvy", "2026-12-06T10:00:00Z", "2026-12-06T10:30:00Z");
        let (local, late_item) = (s.local.clone(), late.clone());
        s.server
            .mock("POST", "/rest/v1/rpc/launcher_record_sessions")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body_from_request(move |_| {
                local.lock().unwrap().as_mut().unwrap().push(vec![late_item.clone()]).unwrap();
                json!({"accepted": [id.to_string()], "rejected": []}).to_string().into_bytes()
            })
            .expect(1)
            .create_async()
            .await;
        s.mock_overview_and_profile(EMPTY_OVERVIEW).await;

        let report = sync(&s.auth, &s.local).await.unwrap();

        assert_eq!(report.sent, 1);
        assert_eq!(s.queue(), vec![late.clone()]);
        assert_eq!(LocalAccount::load_current(s.dir.path()).unwrap().queue, vec![late]);
    }

    #[tokio::test]
    async fn signing_out_during_sync_stops_it() {
        let mut s = setup(vec![session("twisty-turvy", "2026-12-06T09:00:00Z", "2026-12-06T09:30:00Z")]).await;
        s.mock_health(Utc::now()).await;
        let local = s.local.clone();
        s.server
            .mock("POST", "/rest/v1/rpc/launcher_record_sessions")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body_from_request(move |_| {
                *local.lock().unwrap() = None;
                br#"{"accepted":[],"rejected":[]}"#.to_vec()
            })
            .create_async()
            .await;

        assert_eq!(sync(&s.auth, &s.local).await.unwrap_err(), ApiError::SignedOut);
        assert!(s.local.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn queue_of_another_account_is_never_sent() {
        // The copy belongs to someone other than the signed-in session, as after a switch mid-sync.
        let mut s = setup(Vec::new()).await;
        let other = AccountInfo {
            user_id: "0a2b3c4d-5555-4666-8777-988899990000".into(),
            email: "andere@example.test".into(),
            username: None,
            member_since: None,
        };
        let mut account = LocalAccount::open(s.dir.path(), other).unwrap();
        account
            .push(vec![
                Pending::Add { game_id: "twisty-turvy".into(), at: "2026-12-06T08:00:00Z".into() },
                session("twisty-turvy", "2026-12-06T09:00:00Z", "2026-12-06T09:30:00Z"),
            ])
            .unwrap();
        let items = account.queue.clone();
        *s.local.lock().unwrap() = Some(account);
        s.mock_health(Utc::now()).await;
        let added = s.server.mock("POST", "/rest/v1/rpc/launcher_add_to_library").with_status(204).expect(0).create_async().await;
        let recorded = s.server.mock("POST", "/rest/v1/rpc/launcher_record_sessions").with_status(200).expect(0).create_async().await;
        s.mock_overview_and_profile(EMPTY_OVERVIEW).await;

        let err = sync(&s.auth, &s.local).await.unwrap_err();

        assert_eq!(err, ApiError::SignedOut);
        added.assert_async().await;
        recorded.assert_async().await;
        assert_eq!(s.queue(), items);
    }

    #[tokio::test]
    #[ignore = "braucht den Server im Heimnetz und src-tauri/api.env"]
    async fn live_round_trip() {
        use crate::account::api::tests::{live_api, live_env};
        use crate::account::store::play_sessions;

        let env = live_env();
        let auth = Auth::new(live_api(), Arc::new(MemoryStore::default()));
        let signed_in = auth.sign_in(&env["GAMENEST_TEST_EMAIL"], &env["GAMENEST_TEST_PASSWORD"]).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let info = AccountInfo { user_id: signed_in.user_id, email: signed_in.email, username: None, member_since: None };
        let mut account = LocalAccount::open(dir.path(), info).unwrap();
        let game_id = format!("devtest-{}", &Uuid::new_v4().simple().to_string()[..12]);
        let started_at = Utc::now() - chrono::Duration::seconds(120);
        account.push(play_sessions(&game_id, started_at, std::time::Duration::from_secs(60))).unwrap();
        let local = Mutex::new(Some(account));

        let report = sync(&auth, &local).await.unwrap();

        assert_eq!(report, SyncReport { sent: 1, rejected: 0 });
        let guard = local.lock().unwrap();
        let account = guard.as_ref().unwrap();
        assert!(account.queue.is_empty());
        let game = account.overview.games.iter().find(|game| game.game_id == game_id).expect("game on the server");
        assert_eq!(game.playtime_seconds, 60);
        assert_eq!(account.info.username.as_deref(), Some("launcher_dev"));
    }
}
