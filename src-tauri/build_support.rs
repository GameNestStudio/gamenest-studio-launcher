//! Checks for build.rs. A build script has no tests of its own, so the library's unit tests
//! include this file too (`lib.rs`, `#[cfg(test)]`).

/// The server the launcher is built against. A release build goes to players over the internet,
/// so the password may only travel over https; a development build may use the server in the
/// home network over http.
pub fn check_api_url(url: &str, release: bool) -> Result<(), String> {
    let https = url.len() > "https://".len()
        && url.get(.."https://".len()).is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"));
    if !release || https {
        return Ok(());
    }
    Err(format!(
        "GAMENEST_API_URL muss in einem Release-Bau mit https:// beginnen, ist aber „{url}“. \
         Den Server in src-tauri/api.env eintragen, siehe api.env.example."
    ))
}

#[cfg(test)]
mod tests {
    use super::check_api_url;

    #[test]
    fn release_refuses_http() {
        let err = check_api_url("http://192.168.0.10:8000", true).unwrap_err();
        assert!(err.contains("https://"), "{err}");
        assert!(err.contains("api.env.example"), "{err}");
    }

    #[test]
    fn release_accepts_https() {
        assert_eq!(check_api_url("https://api.gamenest.cc", true), Ok(()));
    }

    #[test]
    fn debug_accepts_http() {
        assert_eq!(check_api_url("http://192.168.0.10:8000", false), Ok(()));
    }

    #[test]
    fn release_refuses_empty() {
        assert!(check_api_url("", true).is_err());
    }
}
