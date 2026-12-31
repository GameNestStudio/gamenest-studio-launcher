//! Talks to the GameNest server (self-hosted Supabase): sign-in, token refresh, and the launcher
//! functions. Every failure becomes an `ApiError` whose text a player can read.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::{AppError, AppResult};

pub struct Api {
    http: reqwest::Client,
    base: String,
    key: String,
}

#[derive(Clone)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
    pub user_id: String,
    pub email: String,
}

/// Never prints the tokens themselves.
impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("user_id", &self.user_id)
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProfileRow {
    pub username: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// No answer from the GameNest server (also when a gateway in front of it answers instead).
    Offline,
    WrongPassword,
    NotConfirmed,
    TooManyTries,
    /// The saved sign-in is gone for good: sign in again.
    SignedOut,
    /// The access token was refused. The caller refreshes it and tries once more.
    Unauthorized,
    Server(String),
    /// A problem on this PC (e.g. the Windows Credential Manager), shown as it is.
    Local(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Offline => f.write_str("Keine Verbindung zum GameNest-Server."),
            Self::WrongPassword => f.write_str("E-Mail oder Passwort stimmt nicht."),
            Self::NotConfirmed => f.write_str(
                "Bitte bestätige zuerst deine E-Mail-Adresse. Den Link findest du in deinem Postfach.",
            ),
            Self::TooManyTries => {
                f.write_str("Zu viele Versuche. Warte einen Moment und versuch es dann noch einmal.")
            }
            Self::SignedOut => f.write_str("Du bist abgemeldet. Bitte melde dich neu an."),
            Self::Unauthorized => f.write_str("Deine Anmeldung ist abgelaufen. Bitte melde dich neu an."),
            Self::Server(message) => write!(f, "Serverfehler: {message}"),
            Self::Local(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ApiError {}

impl From<ApiError> for AppError {
    fn from(error: ApiError) -> Self {
        AppError::new(error.to_string())
    }
}

const NO_KEY: &str = "Dieser Launcher wurde ohne Server-Schlüssel gebaut. Anmelden geht damit nicht.";

/// Refresh answers that mean the saved sign-in is gone for good.
const DEAD_SIGN_IN: [&str; 4] =
    ["refresh_token_not_found", "refresh_token_already_used", "session_not_found", "session_expired"];

/// What a gateway (Envoy at home, Cloudflare later) answers when the server behind it is down.
const GATEWAY_DOWN: [u16; 12] = [502, 503, 504, 520, 521, 522, 523, 524, 525, 526, 527, 530];

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
    user: UserAnswer,
}

#[derive(Deserialize)]
struct UserAnswer {
    id: String,
    #[serde(default)]
    email: Option<String>,
}

/// The server's answer before it is judged.
struct Answer {
    status: reqwest::StatusCode,
    date: Option<String>,
    body: String,
}

impl Api {
    pub fn new(http: reqwest::Client, base: &str, key: &str) -> Self {
        Self { http, base: base.trim_end_matches('/').to_string(), key: key.to_string() }
    }

    /// The client for account calls. It never follows a redirect, which could carry the password
    /// to another host, and gives up after 10 s without a connection or 30 s in all.
    pub fn http_client() -> reqwest::Result<reqwest::Client> {
        reqwest::Client::builder()
            .user_agent(concat!("GameNestStudioLauncher/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
    }

    /// Server and key built in from `src-tauri/api.env` (see build.rs).
    pub fn from_build(http: reqwest::Client) -> AppResult<Self> {
        let key = env!("GAMENEST_PUBLISHABLE_KEY");
        if key.is_empty() {
            return Err(AppError::new(NO_KEY));
        }
        Ok(Self::new(http, env!("GAMENEST_API_URL"), key))
    }

    pub async fn sign_in(&self, email: &str, password: &str) -> Result<Tokens, ApiError> {
        self.token("password", json!({ "email": email, "password": password })).await
    }

    pub async fn refresh(&self, refresh_token: &str) -> Result<Tokens, ApiError> {
        self.token("refresh_token", json!({ "refresh_token": refresh_token })).await
    }

    /// Ends only this launcher's session; the website and the app stay signed in.
    pub async fn sign_out(&self, access: &str) -> Result<(), ApiError> {
        let request = self
            .http
            .post(format!("{}/auth/v1/logout?scope=local", self.base))
            .bearer_auth(access)
            // Signing out must not hang when the server is unreachable.
            .timeout(std::time::Duration::from_secs(5));
        self.send(request).await.map(|_| ())
    }

    /// The server's clock, from the `Date` header of its health check.
    pub async fn server_time(&self) -> Result<DateTime<Utc>, ApiError> {
        let answer = self.send(self.http.get(format!("{}/auth/v1/health", self.base))).await?;
        answer
            .date
            .as_deref()
            .and_then(|date| DateTime::parse_from_rfc2822(date).ok())
            .map(|date| date.with_timezone(&Utc))
            .ok_or_else(|| ApiError::Server("Die Antwort hat keine gültige Uhrzeit.".into()))
    }

    pub async fn rpc<T: DeserializeOwned>(&self, access: &str, name: &str, body: &Value) -> Result<T, ApiError> {
        let request = self.http.post(format!("{}/rest/v1/rpc/{name}", self.base)).bearer_auth(access).json(body);
        let answer = self.send(request).await?;
        // Functions without a result answer 204 and no body.
        let body = if answer.body.trim().is_empty() { "null" } else { answer.body.as_str() };
        parse(body)
    }

    pub async fn profile(&self, access: &str, user_id: &str) -> Result<ProfileRow, ApiError> {
        if !is_uuid(user_id) {
            return Err(ApiError::Server("Ungültige Konto-ID.".into()));
        }
        let url = format!("{}/rest/v1/profiles?select=username,created_at&id=eq.{user_id}", self.base);
        let answer = self.send(self.http.get(url).bearer_auth(access)).await?;
        let rows: Vec<ProfileRow> = parse(&answer.body)?;
        rows.into_iter().next().ok_or_else(|| ApiError::Server("Profil nicht gefunden.".into()))
    }

    async fn token(&self, grant: &str, body: Value) -> Result<Tokens, ApiError> {
        let request = self.http.post(format!("{}/auth/v1/token?grant_type={grant}", self.base)).json(&body);
        let answer = self.send(request).await?;
        let token: TokenAnswer = parse(&answer.body)?;
        Ok(Tokens {
            access_token: token.access_token,
            refresh_token: token.refresh_token,
            expires_in: token.expires_in,
            user_id: token.user.id,
            email: token.user.email.unwrap_or_default(),
        })
    }

    /// Sends with the key, reads the whole answer, and turns every non-success into an `ApiError`.
    async fn send(&self, request: reqwest::RequestBuilder) -> Result<Answer, ApiError> {
        if self.key.is_empty() {
            return Err(ApiError::Local(NO_KEY.into()));
        }
        let response = request.header("apikey", &self.key).send().await.map_err(network)?;
        let status = response.status();
        let date = response
            .headers()
            .get(reqwest::header::DATE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let body = response.text().await.map_err(network)?;
        let answer = Answer { status, date, body };
        if answer.status.is_success() {
            Ok(answer)
        } else {
            Err(failure(&answer))
        }
    }
}

/// No answer at all counts as offline; only a request we could not even build is our own fault.
fn network(error: reqwest::Error) -> ApiError {
    if error.is_builder() {
        ApiError::Server(error.to_string())
    } else {
        ApiError::Offline
    }
}

/// Auth answers carry `error_code` and `msg`, REST answers `code` and `message` (see table in the plan).
fn failure(answer: &Answer) -> ApiError {
    let status = answer.status.as_u16();
    if GATEWAY_DOWN.contains(&status) {
        return ApiError::Offline;
    }
    if status == 429 {
        return ApiError::TooManyTries;
    }
    let body: Value = serde_json::from_str(&answer.body).unwrap_or(Value::Null);
    let error_code = body["error_code"].as_str().unwrap_or("");
    let code = body["code"].as_str().unwrap_or("");
    match error_code {
        "invalid_credentials" => return ApiError::WrongPassword,
        "email_not_confirmed" => return ApiError::NotConfirmed,
        code if DEAD_SIGN_IN.contains(&code) => return ApiError::SignedOut,
        _ => {}
    }
    if status == 401 {
        return ApiError::Unauthorized;
    }
    // The account was deleted while the access token was still valid.
    if status == 409 && code == "23503" {
        return ApiError::SignedOut;
    }
    let message = ["msg", "message", "error_description", "error"]
        .iter()
        .find_map(|field| body[*field].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| format!("HTTP {status}"));
    ApiError::Server(message)
}

fn parse<T: DeserializeOwned>(body: &str) -> Result<T, ApiError> {
    serde_json::from_str(body).map_err(|error| ApiError::Server(format!("Unerwartete Antwort: {error}")))
}

pub(crate) fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use chrono::TimeZone;
    use mockito::Matcher;
    use serde_json::{json, Value};
    use std::collections::HashMap;

    const KEY: &str = "test-publishable-key";
    const USER: &str = "6f1c2c1e-1111-4222-8333-944455556666";

    fn api(base: &str) -> Api {
        Api::new(reqwest::Client::new(), base, KEY)
    }

    fn token_body(access: &str, refresh: &str) -> String {
        json!({
            "access_token": access,
            "token_type": "bearer",
            "expires_in": 3600,
            "expires_at": 1796551200,
            "refresh_token": refresh,
            "user": {"id": USER, "email": "spieler@example.test", "role": "authenticated"}
        })
        .to_string()
    }

    fn auth_error(code: u16, error_code: &str, msg: &str) -> String {
        json!({"code": code, "error_code": error_code, "msg": msg}).to_string()
    }

    fn rest_error(code: &str, message: &str) -> String {
        json!({"code": code, "details": null, "hint": null, "message": message}).to_string()
    }

    async fn sign_in_error(status: usize, body: String) -> ApiError {
        let mut server = mockito::Server::new_async().await;
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::Any)
            .with_status(status)
            .with_header("content-type", "application/json")
            .with_body(body)
            .create_async()
            .await;
        api(&server.url()).sign_in("spieler@example.test", "falsch").await.unwrap_err()
    }

    async fn rpc_error(status: usize, body: String) -> ApiError {
        let mut server = mockito::Server::new_async().await;
        server
            .mock("POST", "/rest/v1/rpc/launcher_overview")
            .with_status(status)
            .with_header("content-type", "application/json")
            .with_body(body)
            .create_async()
            .await;
        api(&server.url())
            .rpc::<Value>("access-1", "launcher_overview", &json!({}))
            .await
            .unwrap_err()
    }

    #[tokio::test]
    async fn sign_in_returns_tokens_and_user() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "password".into()))
            .match_header("apikey", KEY)
            .match_body(Matcher::Json(json!({"email": "spieler@example.test", "password": "geheim"})))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(token_body("access-1", "refresh-1"))
            .create_async()
            .await;

        let tokens = api(&server.url()).sign_in("spieler@example.test", "geheim").await.unwrap();

        mock.assert_async().await;
        assert_eq!(tokens.access_token, "access-1");
        assert_eq!(tokens.refresh_token, "refresh-1");
        assert_eq!(tokens.expires_in, 3600);
        assert_eq!(tokens.user_id, USER);
        assert_eq!(tokens.email, "spieler@example.test");
    }

    /// A redirect could carry the password to another host: account calls never follow one.
    #[tokio::test]
    async fn sign_in_does_not_follow_redirects() {
        let mut server = mockito::Server::new_async().await;
        let token = server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::Any)
            .with_status(307)
            .with_header("location", "/elsewhere")
            .create_async()
            .await;
        let elsewhere = server.mock("POST", "/elsewhere").expect(0).create_async().await;
        let api = Api::new(Api::http_client().unwrap(), &server.url(), KEY);

        let result = api.sign_in("spieler@example.test", "geheim").await;

        assert!(result.is_err(), "{result:?}");
        token.assert_async().await;
        elsewhere.assert_async().await;
    }

    #[tokio::test]
    async fn sign_in_wrong_password() {
        let err = sign_in_error(400, auth_error(400, "invalid_credentials", "Invalid login credentials")).await;
        assert_eq!(err, ApiError::WrongPassword);
    }

    #[tokio::test]
    async fn sign_in_unconfirmed_email() {
        let err = sign_in_error(400, auth_error(400, "email_not_confirmed", "Email not confirmed")).await;
        assert_eq!(err, ApiError::NotConfirmed);
    }

    #[tokio::test]
    async fn sign_in_rate_limited() {
        let err = sign_in_error(429, auth_error(429, "over_request_rate_limit", "Request rate limit reached")).await;
        assert_eq!(err, ApiError::TooManyTries);
    }

    #[tokio::test]
    async fn refresh_returns_new_tokens() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
            .match_header("apikey", KEY)
            .match_body(Matcher::Json(json!({"refresh_token": "refresh-1"})))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(token_body("access-2", "refresh-2"))
            .create_async()
            .await;

        let tokens = api(&server.url()).refresh("refresh-1").await.unwrap();

        mock.assert_async().await;
        assert_eq!(tokens.access_token, "access-2");
        assert_eq!(tokens.refresh_token, "refresh-2");
        assert_eq!(tokens.user_id, USER);
    }

    #[tokio::test]
    async fn refresh_with_dead_token_means_signed_out() {
        for code in ["refresh_token_not_found", "refresh_token_already_used", "session_not_found", "session_expired"] {
            let mut server = mockito::Server::new_async().await;
            let mock = server
                .mock("POST", "/auth/v1/token")
                .match_query(Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()))
                .match_body(Matcher::Json(json!({"refresh_token": "dead"})))
                .with_status(400)
                .with_header("content-type", "application/json")
                .with_body(auth_error(400, code, "Invalid Refresh Token"))
                .create_async()
                .await;

            let err = api(&server.url()).refresh("dead").await.unwrap_err();

            mock.assert_async().await;
            assert_eq!(err, ApiError::SignedOut, "{code}");
        }
    }

    #[tokio::test]
    async fn rpc_sends_bearer_and_parses() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/rest/v1/rpc/launcher_overview")
            .match_header("apikey", KEY)
            .match_header("authorization", "Bearer access-1")
            .match_body(Matcher::Json(json!({})))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"games":[]}"#)
            .create_async()
            .await;

        let value: Value = api(&server.url()).rpc("access-1", "launcher_overview", &json!({})).await.unwrap();

        mock.assert_async().await;
        assert_eq!(value, json!({"games": []}));
    }

    #[tokio::test]
    async fn rpc_without_answer_body_is_null() {
        // Functions that return void answer 204 without a body.
        let mut server = mockito::Server::new_async().await;
        server
            .mock("POST", "/rest/v1/rpc/launcher_add_to_library")
            .with_status(204)
            .create_async()
            .await;

        let value: Value = api(&server.url())
            .rpc("access-1", "launcher_add_to_library", &json!({"p_game_id": "twisty-turvy"}))
            .await
            .unwrap();

        assert_eq!(value, Value::Null);
    }

    #[tokio::test]
    async fn rpc_expired_token_is_unauthorized() {
        let err = rpc_error(401, rest_error("PGRST303", "JWT expired")).await;
        assert_eq!(err, ApiError::Unauthorized);
    }

    #[tokio::test]
    async fn rpc_deleted_account_is_signed_out() {
        let body = rest_error(
            "23503",
            "insert or update on table \"play_sessions\" violates foreign key constraint \"play_sessions_user_id_fkey\"",
        );
        let err = rpc_error(409, body).await;
        assert_eq!(err, ApiError::SignedOut);
    }

    #[tokio::test]
    async fn other_server_errors_carry_the_message() {
        let err = rpc_error(400, rest_error("22023", "batch_too_large")).await;
        assert_eq!(err, ApiError::Server("batch_too_large".into()));
        assert_eq!(err.to_string(), "Serverfehler: batch_too_large");
    }

    #[tokio::test]
    async fn gateway_error_is_offline() {
        // The gateway (or Cloudflare) answers, but the GameNest server behind it does not.
        for status in [502, 503, 504, 530] {
            let err = rpc_error(status, "<html>Bad Gateway</html>".into()).await;
            assert_eq!(err, ApiError::Offline, "{status}");
        }
    }

    #[tokio::test]
    async fn unreachable_server_is_offline() {
        let api = api("http://127.0.0.1:9");
        assert_eq!(api.sign_in("spieler@example.test", "geheim").await.unwrap_err(), ApiError::Offline);
        assert_eq!(
            api.rpc::<Value>("access-1", "launcher_overview", &json!({})).await.unwrap_err(),
            ApiError::Offline
        );
    }

    #[tokio::test]
    async fn server_time_reads_date_header() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("GET", "/auth/v1/health")
            .match_header("apikey", KEY)
            .with_status(200)
            .with_header("date", "Sun, 06 Dec 2026 10:00:00 GMT")
            .with_header("content-type", "application/json")
            .with_body(r#"{"version":"v2.199.0","name":"GoTrue"}"#)
            .create_async()
            .await;

        let time = api(&server.url()).server_time().await.unwrap();

        mock.assert_async().await;
        assert_eq!(time, Utc.with_ymd_and_hms(2026, 12, 6, 10, 0, 0).unwrap());
    }

    #[tokio::test]
    async fn sign_out_ends_only_this_session() {
        // scope=local: signing out of the launcher keeps the website and the app signed in.
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/auth/v1/logout")
            .match_query(Matcher::UrlEncoded("scope".into(), "local".into()))
            .match_header("apikey", KEY)
            .match_header("authorization", "Bearer access-1")
            .with_status(204)
            .create_async()
            .await;

        api(&server.url()).sign_out("access-1").await.unwrap();

        mock.assert_async().await;
    }

    #[tokio::test]
    async fn profile_reads_username_and_member_since() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("GET", "/rest/v1/profiles")
            .match_query(Matcher::AllOf(vec![
                Matcher::UrlEncoded("select".into(), "username,created_at".into()),
                Matcher::UrlEncoded("id".into(), format!("eq.{USER}")),
            ]))
            .match_header("apikey", KEY)
            .match_header("authorization", "Bearer access-1")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(json!([{"username": "leo", "created_at": "2026-03-01T12:00:00+00:00"}]).to_string())
            .create_async()
            .await;

        let profile = api(&server.url()).profile("access-1", USER).await.unwrap();

        mock.assert_async().await;
        assert_eq!(profile.username, "leo");
        assert_eq!(profile.created_at, "2026-03-01T12:00:00+00:00");
    }

    #[tokio::test]
    async fn profile_refuses_an_id_that_is_not_a_uuid() {
        // The id goes into the query string; anything else could change the query.
        let err = api("http://127.0.0.1:9").profile("access-1", "x&select=*").await.unwrap_err();
        assert!(matches!(err, ApiError::Server(_)), "{err:?}");
    }

    #[tokio::test]
    async fn missing_key_is_reported_before_sending() {
        // A development build without src-tauri/api.env still starts; signing in says why it fails.
        let api = Api::new(reqwest::Client::new(), "http://127.0.0.1:9", "");
        let err = api.sign_in("spieler@example.test", "geheim").await.unwrap_err();
        assert_eq!(
            err.to_string(),
            "Dieser Launcher wurde ohne Server-Schlüssel gebaut. Anmelden geht damit nicht."
        );
    }

    #[test]
    fn error_texts_are_german() {
        assert_eq!(ApiError::Offline.to_string(), "Keine Verbindung zum GameNest-Server.");
        assert_eq!(ApiError::WrongPassword.to_string(), "E-Mail oder Passwort stimmt nicht.");
        assert_eq!(
            ApiError::NotConfirmed.to_string(),
            "Bitte bestätige zuerst deine E-Mail-Adresse. Den Link findest du in deinem Postfach."
        );
        assert_eq!(
            ApiError::TooManyTries.to_string(),
            "Zu viele Versuche. Warte einen Moment und versuch es dann noch einmal."
        );
        assert_eq!(ApiError::SignedOut.to_string(), "Du bist abgemeldet. Bitte melde dich neu an.");
        assert_eq!(ApiError::Server("kaputt".into()).to_string(), "Serverfehler: kaputt");
        assert_eq!(ApiError::Local("Platte voll.".into()).to_string(), "Platte voll.");
        let app: crate::error::AppError = ApiError::WrongPassword.into();
        assert_eq!(app.0, "E-Mail oder Passwort stimmt nicht.");
    }

    /// The dev server and test account from `src-tauri/api.env` (scripts/dev-test-account.sh).
    pub(crate) fn live_env() -> HashMap<String, String> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/api.env");
        let text = std::fs::read_to_string(path).expect("src-tauri/api.env fehlt (scripts/dev-test-account.sh)");
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .filter_map(|line| line.split_once('='))
            .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
            .collect()
    }

    pub(crate) fn live_api() -> Api {
        let env = live_env();
        Api::new(reqwest::Client::new(), &env["GAMENEST_API_URL"], &env["GAMENEST_PUBLISHABLE_KEY"])
    }

    pub(crate) async fn live_sign_in(api: &Api) -> Tokens {
        let env = live_env();
        api.sign_in(&env["GAMENEST_TEST_EMAIL"], &env["GAMENEST_TEST_PASSWORD"]).await.unwrap()
    }

    #[tokio::test]
    #[ignore = "braucht den Server im Heimnetz und src-tauri/api.env"]
    async fn live_sign_in_and_overview() {
        let api = live_api();
        let tokens = live_sign_in(&api).await;
        let overview: Value = api.rpc(&tokens.access_token, "launcher_overview", &json!({})).await.unwrap();
        assert!(overview["games"].is_array(), "{overview}");
    }
}
