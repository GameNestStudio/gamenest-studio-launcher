//! Profiles and friends: the server calls behind the profile page and their error texts.
//!
//! The window never talks to the server. Each call here goes through `sync::call`, which
//! refreshes a refused access token once. The `check_*` helpers validate what the window sends
//! before any request goes out.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::api::{is_uuid, ApiError};
use super::auth::Auth;
use super::sync::call;
use crate::error::{AppError, AppResult};

/// Fewer characters than this never reach the server when searching for players.
const MIN_SEARCH: usize = 3;
/// Longest username the server accepts.
const MAX_USERNAME: usize = 20;

const NO_SUCH_PLAYER: &str = "Diesen Spieler gibt es nicht.";
const FAILED: &str = "Das hat nicht geklappt.";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub user_id: String,
    pub username: String,
    pub avatar_version: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameTime {
    pub game_id: String,
    pub playtime_seconds: i64,
    pub last_played_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentAchievement {
    pub game_id: String,
    pub achievement_id: String,
    pub unlocked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AchievementSummary {
    pub total: i64,
    pub per_game: BTreeMap<String, i64>,
    pub recent: Vec<RecentAchievement>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileDetails {
    pub games: Vec<GameTime>,
    pub playtime_seconds: i64,
    pub achievements: AchievementSummary,
    pub friends: Vec<Person>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileView {
    pub user_id: String,
    pub username: String,
    pub member_since: String,
    pub avatar_version: Option<i64>,
    pub banner_version: Option<i64>,
    pub relation: String,
    pub visibility: Option<String>,
    pub hidden: Option<String>,
    pub details: Option<ProfileDetails>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendsOverview {
    pub me: Person,
    pub friends: Vec<Person>,
    pub incoming: Vec<Person>,
    pub outgoing: Vec<Person>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    #[serde(flatten)]
    pub person: Person,
    pub relation: String,
}

/// An image ready for the window; only ever sent to the window, never to the server.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileImage {
    pub data_url: String,
    pub version: i64,
}

#[derive(Deserialize)]
struct ImageAnswer {
    format: String,
    data: String,
    version: i64,
}

pub(crate) fn check_username(name: &str) -> AppResult<()> {
    let valid = (3..=20).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if valid {
        Ok(())
    } else {
        Err(AppError::new(NO_SUCH_PLAYER))
    }
}

pub(crate) fn check_user_id(id: &str) -> AppResult<()> {
    if is_uuid(id) {
        Ok(())
    } else {
        Err(AppError::new(NO_SUCH_PLAYER))
    }
}

pub(crate) fn check_kind(kind: &str) -> AppResult<&'static str> {
    match kind {
        "avatar" => Ok("avatar"),
        "banner" => Ok("banner"),
        _ => Err(AppError::new(FAILED)),
    }
}

pub(crate) fn check_visibility(value: &str) -> AppResult<&'static str> {
    match value {
        "everyone" => Ok("everyone"),
        "friends" => Ok("friends"),
        "private" => Ok("private"),
        _ => Err(AppError::new(FAILED)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FriendAction {
    Request,
    Accept,
    Decline,
    Cancel,
    Remove,
}

impl FriendAction {
    pub(crate) fn parse(text: &str) -> AppResult<Self> {
        match text {
            "request" => Ok(Self::Request),
            "accept" => Ok(Self::Accept),
            "decline" => Ok(Self::Decline),
            "cancel" => Ok(Self::Cancel),
            "remove" => Ok(Self::Remove),
            _ => Err(AppError::new(FAILED)),
        }
    }

    pub(crate) fn rpc_name(&self) -> &'static str {
        match self {
            Self::Request => "friend_request",
            Self::Accept => "friend_accept",
            Self::Decline => "friend_decline",
            Self::Cancel => "friend_cancel",
            Self::Remove => "friend_remove",
        }
    }
}

/// The text a player reads for a refused social call; anything else keeps the `ApiError` text.
pub(crate) fn social_error(error: ApiError) -> AppError {
    let text = match &error {
        ApiError::Server(code) => match code.as_str() {
            "not_found" | "invalid_username" => NO_SUCH_PLAYER,
            "cannot_add_self" => "Das bist du selbst.",
            "already_friends" => "Ihr seid schon befreundet.",
            "already_requested" => "Die Anfrage ist schon unterwegs.",
            "limit_reached" => "Das Limit ist erreicht. Versuch es später wieder.",
            "invalid_image" => "Das Bild ließ sich nicht verwenden.",
            "image_too_large" => "Das Bild ist zu groß.",
            "invalid_visibility" | "invalid_kind" => FAILED,
            _ => return error.into(),
        },
        _ => return error.into(),
    };
    AppError::new(text)
}

pub(crate) async fn profile_view(auth: &Auth, user_id: &str, username: &str) -> Result<ProfileView, ApiError> {
    call(auth, user_id, "profile_view", &json!({ "p_username": username })).await
}

pub(crate) async fn set_visibility(auth: &Auth, user_id: &str, value: &str) -> Result<(), ApiError> {
    call(auth, user_id, "profile_set_visibility", &json!({ "p_value": value })).await
}

/// Sends the (already shrunk, base64) image; answers the new version.
pub(crate) async fn set_image(auth: &Auth, user_id: &str, kind: &str, data: &str) -> Result<i64, ApiError> {
    call(auth, user_id, "profile_set_image", &json!({ "p_kind": kind, "p_data": data })).await
}

pub(crate) async fn remove_image(auth: &Auth, user_id: &str, kind: &str) -> Result<(), ApiError> {
    call(auth, user_id, "profile_remove_image", &json!({ "p_kind": kind })).await
}

pub(crate) async fn image(auth: &Auth, user_id: &str, owner_id: &str, kind: &str) -> Result<Option<ProfileImage>, ApiError> {
    let answer: Option<ImageAnswer> =
        call(auth, user_id, "profile_image", &json!({ "p_user_id": owner_id, "p_kind": kind })).await?;
    let Some(answer) = answer else { return Ok(None) };
    let mime = match answer.format.as_str() {
        "webp" => "image/webp",
        "jpeg" => "image/jpeg",
        _ => return Err(ApiError::Server("invalid_image".into())),
    };
    Ok(Some(ProfileImage { data_url: format!("data:{mime};base64,{}", answer.data), version: answer.version }))
}

/// The server answers `me: null` when the account was deleted while the token was still valid.
#[derive(Deserialize)]
struct RawOverview {
    me: Option<Person>,
    friends: Vec<Person>,
    incoming: Vec<Person>,
    outgoing: Vec<Person>,
}

pub(crate) async fn friends_overview(auth: &Auth, user_id: &str) -> Result<FriendsOverview, ApiError> {
    let raw: RawOverview = call(auth, user_id, "friends_overview", &json!({})).await?;
    let me = raw.me.ok_or(ApiError::SignedOut)?;
    Ok(FriendsOverview { me, friends: raw.friends, incoming: raw.incoming, outgoing: raw.outgoing })
}

pub(crate) async fn search(auth: &Auth, user_id: &str, query: &str) -> Result<Vec<SearchHit>, ApiError> {
    let query = query.trim();
    let length = query.chars().count();
    // Same rule as the server: a query that cannot start a username finds nobody.
    if !(MIN_SEARCH..=MAX_USERNAME).contains(&length) || !query.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Ok(Vec::new());
    }
    call(auth, user_id, "friends_search", &json!({ "p_query": query })).await
}

/// `Request` answers the new relation (`outgoing` or `friend`); the others answer `None`.
/// What the player wanted already holds in these cases, so they count as done: asking again
/// for a request that is out or a friendship that exists, and declining, cancelling or
/// removing what is already gone.
pub(crate) async fn friend_action(
    auth: &Auth,
    user_id: &str,
    username: &str,
    action: FriendAction,
) -> Result<Option<String>, ApiError> {
    let body = json!({ "p_username": username });
    let answer = match action {
        FriendAction::Request => call::<String>(auth, user_id, action.rpc_name(), &body).await.map(Some),
        _ => call::<Value>(auth, user_id, action.rpc_name(), &body).await.map(|_| None),
    };
    match (action, answer) {
        (FriendAction::Request, Err(ApiError::Server(message))) if message == "already_requested" => {
            Ok(Some("outgoing".into()))
        }
        (FriendAction::Request, Err(ApiError::Server(message))) if message == "already_friends" => {
            Ok(Some("friend".into()))
        }
        (FriendAction::Decline | FriendAction::Cancel | FriendAction::Remove, Err(ApiError::Server(message)))
            if message == "not_found" =>
        {
            Ok(None)
        }
        (_, answer) => answer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::api::Api;
    use crate::account::secret::MemoryStore;
    use mockito::{Matcher, ServerGuard};
    use serde_json::json;
    use std::sync::Arc;

    const USER: &str = "6f1c2c1e-1111-4222-8333-944455556666";

    async fn setup() -> (ServerGuard, Auth) {
        let mut server = mockito::Server::new_async().await;
        let body = json!({
            "access_token": "access-1", "token_type": "bearer", "expires_in": 3600, "refresh_token": "refresh-1",
            "user": {"id": USER, "email": "spieler@example.test"}
        })
        .to_string();
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "password".into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(body)
            .create_async()
            .await;
        let auth = Auth::new(Api::new(reqwest::Client::new(), &server.url(), "key"), Arc::new(MemoryStore::default()));
        auth.sign_in("spieler@example.test", "geheim").await.unwrap();
        (server, auth)
    }

    fn rpc(server: &mut ServerGuard, name: &str, body: Value) -> mockito::Mock {
        server
            .mock("POST", format!("/rest/v1/rpc/{name}").as_str())
            .match_header("authorization", "Bearer access-1")
            .match_body(Matcher::Json(body))
    }

    #[tokio::test]
    async fn profile_view_reads_relation_and_details() {
        let (mut server, auth) = setup().await;
        let answer = json!({
            "userId": "u1", "username": "Anna16", "memberSince": "2026-03-01T12:00:00+00:00",
            "avatarVersion": 3, "bannerVersion": null, "relation": "friend", "visibility": "friends", "hidden": null,
            "details": {
                "games": [{"gameId": "twisty-turvy", "playtimeSeconds": 3600, "lastPlayedAt": null}],
                "playtimeSeconds": 3600,
                "achievements": {"total": 1, "perGame": {"twisty-turvy": 1}, "recent": [
                    {"gameId": "twisty-turvy", "achievementId": "first-flip", "unlockedAt": "2026-12-06T09:10:00+00:00"}]},
                "friends": [{"userId": "u2", "username": "ben16", "avatarVersion": null}]
            }
        });
        let mock = rpc(&mut server, "profile_view", json!({"p_username": "Anna16"}))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(answer.to_string())
            .create_async()
            .await;

        let view = profile_view(&auth, USER, "Anna16").await.unwrap();

        mock.assert_async().await;
        assert_eq!(view.relation, "friend");
        assert_eq!(view.details.unwrap().playtime_seconds, 3600);
    }

    #[tokio::test]
    async fn already_requested_counts_as_outgoing() {
        let (mut server, auth) = setup().await;
        rpc(&mut server, "friend_request", json!({"p_username": "ben16"}))
            .with_status(409)
            .with_header("content-type", "application/json")
            .with_body(r#"{"code":"23505","message":"already_requested"}"#)
            .create_async()
            .await;

        let result = friend_action(&auth, USER, "ben16", FriendAction::Request).await;

        assert_eq!(result, Ok(Some("outgoing".to_string())));
    }

    #[tokio::test]
    async fn already_friends_counts_as_friend() {
        let (mut server, auth) = setup().await;
        rpc(&mut server, "friend_request", json!({"p_username": "ben16"}))
            .with_status(409)
            .with_header("content-type", "application/json")
            .with_body(r#"{"code":"23505","message":"already_friends"}"#)
            .create_async()
            .await;

        let result = friend_action(&auth, USER, "ben16", FriendAction::Request).await;

        assert_eq!(result, Ok(Some("friend".to_string())));
    }

    #[tokio::test]
    async fn request_returns_the_servers_answer_and_others_none() {
        let (mut server, auth) = setup().await;
        rpc(&mut server, "friend_request", json!({"p_username": "ben16"}))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#""friend""#)
            .create_async()
            .await;
        let accept = rpc(&mut server, "friend_accept", json!({"p_username": "ben16"})).with_status(204).create_async().await;

        assert_eq!(friend_action(&auth, USER, "ben16", FriendAction::Request).await, Ok(Some("friend".to_string())));
        assert_eq!(friend_action(&auth, USER, "ben16", FriendAction::Accept).await, Ok(None));
        accept.assert_async().await;
    }

    #[tokio::test]
    async fn already_gone_counts_as_done_for_decline_cancel_remove_only() {
        let (mut server, auth) = setup().await;
        for name in ["friend_decline", "friend_cancel", "friend_remove", "friend_accept"] {
            rpc(&mut server, name, json!({"p_username": "ben16"}))
                .with_status(500)
                .with_header("content-type", "application/json")
                .with_body(r#"{"code":"P0002","message":"not_found"}"#)
                .create_async()
                .await;
        }

        for action in [FriendAction::Decline, FriendAction::Cancel, FriendAction::Remove] {
            assert_eq!(friend_action(&auth, USER, "ben16", action).await, Ok(None), "{action:?}");
        }
        assert_eq!(
            friend_action(&auth, USER, "ben16", FriendAction::Accept).await,
            Err(ApiError::Server("not_found".into()))
        );
    }

    #[tokio::test]
    async fn image_becomes_a_data_url() {
        let (mut server, auth) = setup().await;
        rpc(&mut server, "profile_image", json!({"p_user_id": USER, "p_kind": "avatar"}))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"format":"jpeg","data":"AQID","version":5}"#)
            .create_async()
            .await;

        let image = image(&auth, USER, USER, "avatar").await.unwrap().unwrap();

        assert_eq!(image.data_url, "data:image/jpeg;base64,AQID");
        assert_eq!(image.version, 5);
    }

    #[tokio::test]
    async fn image_null_and_unknown_format() {
        let (mut server, auth) = setup().await;
        rpc(&mut server, "profile_image", json!({"p_user_id": USER, "p_kind": "avatar"}))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body("null")
            .create_async()
            .await;
        rpc(&mut server, "profile_image", json!({"p_user_id": USER, "p_kind": "banner"}))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"format":"gif","data":"AQID","version":1}"#)
            .create_async()
            .await;

        assert_eq!(image(&auth, USER, USER, "avatar").await.unwrap().map(|i| i.version), None);
        assert_eq!(image(&auth, USER, USER, "banner").await.unwrap_err(), ApiError::Server("invalid_image".into()));
    }

    #[tokio::test]
    async fn short_search_makes_no_request_and_long_one_is_trimmed() {
        let (mut server, auth) = setup().await;
        let none = rpc(&mut server, "friends_search", json!({"p_query": "be"})).expect(0).create_async().await;
        let some = rpc(&mut server, "friends_search", json!({"p_query": "ben"}))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"[{"userId":"u2","username":"ben16","avatarVersion":null,"relation":"none"}]"#)
            .create_async()
            .await;

        assert!(search(&auth, USER, " be ").await.unwrap().is_empty());
        let hits = search(&auth, USER, " ben ").await.unwrap();

        none.assert_async().await;
        some.assert_async().await;
        assert_eq!(hits[0].person.username, "ben16");
        assert_eq!(hits[0].relation, "none");
    }

    #[tokio::test]
    async fn search_query_that_cannot_be_a_username_makes_no_request() {
        let (mut server, auth) = setup().await;
        let too_long = "a".repeat(21);
        let long_body = json!({"p_query": too_long});
        let none_long = rpc(&mut server, "friends_search", long_body).expect(0).create_async().await;
        let none_chars = rpc(&mut server, "friends_search", json!({"p_query": "ben%"})).expect(0).create_async().await;
        let none_space = rpc(&mut server, "friends_search", json!({"p_query": "be n"})).expect(0).create_async().await;

        assert!(search(&auth, USER, &too_long).await.unwrap().is_empty());
        assert!(search(&auth, USER, "ben%").await.unwrap().is_empty());
        assert!(search(&auth, USER, "be n").await.unwrap().is_empty());

        none_long.assert_async().await;
        none_chars.assert_async().await;
        none_space.assert_async().await;
    }

    #[tokio::test]
    async fn overview_reads_people_and_missing_me_means_signed_out() {
        let (mut server, auth) = setup().await;
        let person = json!({"userId": "u1", "username": "leo", "avatarVersion": null});
        let ok = rpc(&mut server, "friends_overview", json!({}))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(json!({"me": person, "friends": [person], "incoming": [], "outgoing": []}).to_string())
            .create_async()
            .await;
        let overview = friends_overview(&auth, USER).await.unwrap();
        assert_eq!((overview.me.username.as_str(), overview.friends.len()), ("leo", 1));
        ok.remove_async().await;
        rpc(&mut server, "friends_overview", json!({}))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"me": null, "friends": [], "incoming": [], "outgoing": []}"#)
            .create_async()
            .await;

        assert_eq!(friends_overview(&auth, USER).await.unwrap_err(), ApiError::SignedOut);
    }

    #[tokio::test]
    async fn void_calls_send_their_parameters() {
        let (mut server, auth) = setup().await;
        let vis = rpc(&mut server, "profile_set_visibility", json!({"p_value": "friends"})).with_status(204).create_async().await;
        let del = rpc(&mut server, "profile_remove_image", json!({"p_kind": "banner"})).with_status(204).create_async().await;
        let set = rpc(&mut server, "profile_set_image", json!({"p_kind": "avatar", "p_data": "AQID"}))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body("7")
            .create_async()
            .await;

        set_visibility(&auth, USER, "friends").await.unwrap();
        remove_image(&auth, USER, "banner").await.unwrap();
        assert_eq!(set_image(&auth, USER, "avatar", "AQID").await.unwrap(), 7);

        vis.assert_async().await;
        del.assert_async().await;
        set.assert_async().await;
    }

    #[test]
    fn error_texts() {
        let text = |code: &str| social_error(ApiError::Server(code.into())).0;
        assert_eq!(text("limit_reached"), "Das Limit ist erreicht. Versuch es später wieder.");
        assert_eq!(text("not_found"), "Diesen Spieler gibt es nicht.");
        assert_eq!(text("invalid_username"), "Diesen Spieler gibt es nicht.");
        assert_eq!(text("cannot_add_self"), "Das bist du selbst.");
        assert_eq!(text("already_friends"), "Ihr seid schon befreundet.");
        assert_eq!(text("already_requested"), "Die Anfrage ist schon unterwegs.");
        assert_eq!(text("invalid_image"), "Das Bild ließ sich nicht verwenden.");
        assert_eq!(text("image_too_large"), "Das Bild ist zu groß.");
        assert_eq!(text("invalid_visibility"), "Das hat nicht geklappt.");
        assert_eq!(text("invalid_kind"), "Das hat nicht geklappt.");
        assert_eq!(text("irgendwas"), "Serverfehler: irgendwas");
        assert_eq!(social_error(ApiError::Offline).0, "Keine Verbindung zum GameNest-Server.");
    }

    #[test]
    fn inputs_are_checked() {
        assert!(check_username("Anna_16").is_ok());
        assert!(check_username("a b").is_err());
        assert!(check_username("ab").is_err());
        assert!(check_username(&"a".repeat(21)).is_err());
        assert_eq!(check_username("a b").unwrap_err().0, "Diesen Spieler gibt es nicht.");
        assert_eq!(check_kind("avatar").unwrap(), "avatar");
        assert_eq!(check_kind("banner").unwrap(), "banner");
        assert_eq!(check_kind("cover").unwrap_err().0, "Das hat nicht geklappt.");
        assert_eq!(check_visibility("friends").unwrap(), "friends");
        assert!(check_visibility("public").is_err());
        assert!(FriendAction::parse("block").is_err());
        assert_eq!(FriendAction::parse("remove").unwrap().rpc_name(), "friend_remove");
        assert_eq!(FriendAction::parse("request").unwrap().rpc_name(), "friend_request");
        assert!(check_user_id(USER).is_ok());
        assert_eq!(check_user_id("x&y").unwrap_err().0, "Diesen Spieler gibt es nicht.");
    }
}
