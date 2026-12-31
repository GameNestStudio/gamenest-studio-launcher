use serde::Serialize;

/// Error text that goes straight to the UI. German, because players read it.
/// Fixed codes let the UI tell a user decision apart from a failure.
#[derive(Debug)]
pub struct AppError(pub String);

pub const PAUSED: &str = "PAUSED";
pub const CANCELLED: &str = "CANCELLED";
/// Signing out would lose playtime that has not reached the server yet.
pub const UNSENT: &str = "UNSENT";
/// The chosen account's sign-in is gone; the window asks for the password.
pub const SIGN_IN_AGAIN: &str = "SIGN_IN_AGAIN";

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AppError {}

impl Serialize for AppError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl From<std::io::Error> for AppError {
    fn from(error: std::io::Error) -> Self {
        Self(format!("Dateifehler: {error}"))
    }
}

impl From<reqwest::Error> for AppError {
    fn from(error: reqwest::Error) -> Self {
        if error.is_connect() || error.is_timeout() {
            Self("Keine Verbindung zum Server. Prüf deine Internetverbindung.".into())
        } else {
            Self(format!("Netzwerkfehler: {error}"))
        }
    }
}

impl From<serde_json::Error> for AppError {
    fn from(error: serde_json::Error) -> Self {
        Self(format!("Ungültige Daten: {error}"))
    }
}

impl From<zip::result::ZipError> for AppError {
    fn from(error: zip::result::ZipError) -> Self {
        Self(format!("Archiv beschädigt: {error}"))
    }
}

impl From<tauri::Error> for AppError {
    fn from(error: tauri::Error) -> Self {
        Self(format!("Launcher-Fehler: {error}"))
    }
}

impl From<tokio::task::JoinError> for AppError {
    fn from(error: tokio::task::JoinError) -> Self {
        Self(format!("Interner Fehler: {error}"))
    }
}
