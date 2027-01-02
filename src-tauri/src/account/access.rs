//! Access to the games: whether the player asked for it, and asking.
//!
//! The server keeps one request per account and answers its state as text (`none` or `requested`).

use serde_json::json;

use super::api::ApiError;
use super::auth::Auth;
use super::sync::call;

pub(crate) async fn games_access(auth: &Auth, user_id: &str) -> Result<String, ApiError> {
    call(auth, user_id, "launcher_games_access", &json!({})).await
}

/// Asking twice is harmless; answers the new state.
pub(crate) async fn request_games_access(auth: &Auth, user_id: &str) -> Result<String, ApiError> {
    call(auth, user_id, "launcher_request_games_access", &json!({})).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::api::Api;
    use crate::account::secret::MemoryStore;
    use mockito::{Matcher, Mock, ServerGuard};
    use std::sync::Arc;

    const USER: &str = "6f1c2c1e-1111-4222-8333-944455556666";

    async fn setup() -> (ServerGuard, Auth) {
        let mut server = mockito::Server::new_async().await;
        let body = json!({
            "access_token": "access-1", "token_type": "bearer", "expires_in": 3600, "refresh_token": "refresh-1",
            "user": {"id": USER, "email": "spieler@example.test"}
        });
        server
            .mock("POST", "/auth/v1/token")
            .match_query(Matcher::UrlEncoded("grant_type".into(), "password".into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(body.to_string())
            .create_async()
            .await;
        let auth = Auth::new(Api::new(reqwest::Client::new(), &server.url(), "key"), Arc::new(MemoryStore::default()));
        auth.sign_in("spieler@example.test", "geheim").await.unwrap();
        (server, auth)
    }

    async fn answer(server: &mut ServerGuard, name: &str, status: usize, body: &str) -> Mock {
        server
            .mock("POST", format!("/rest/v1/rpc/{name}").as_str())
            .match_header("authorization", "Bearer access-1")
            .match_body(Matcher::Json(json!({})))
            .with_status(status)
            .with_header("content-type", "application/json")
            .with_body(body)
            .create_async()
            .await
    }

    #[tokio::test]
    async fn reads_the_state() {
        let (mut server, auth) = setup().await;
        let mock = answer(&mut server, "launcher_games_access", 200, r#""none""#).await;

        assert_eq!(games_access(&auth, USER).await, Ok("none".to_string()));
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn asks_for_access() {
        let (mut server, auth) = setup().await;
        let mock = answer(&mut server, "launcher_request_games_access", 200, r#""requested""#).await;

        assert_eq!(request_games_access(&auth, USER).await, Ok("requested".to_string()));
        mock.assert_async().await;
    }
}
