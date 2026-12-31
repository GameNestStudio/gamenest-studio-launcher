//! Logos of shop entries. The list names the https address of a PNG; the launcher keeps a copy,
//! so the picture is there at once and without a network.
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tauri::State;

use crate::catalog::CatalogCache;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::storage::check_id;

/// The largest logo the launcher takes.
pub const MAX_BYTES: usize = 1024 * 1024;
/// How long a kept copy counts before the launcher looks for a newer picture.
pub const FRESH_FOR: Duration = Duration::from_secs(24 * 3600);

const MAX_URL_CHARS: usize = 500;
const TIMEOUT: Duration = Duration::from_secs(20);
/// What every PNG starts with.
const PNG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// The client for logos. It asks https addresses only, from the first one to the last redirect.
pub fn client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(concat!("GameNestStudioLauncher/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .build()
}

/// A logo and whether its copy is due for renewal.
pub struct Loaded {
    pub bytes: Vec<u8>,
    /// The kept copy is older than allowed: it serves now, and `renew` fetches a new one for the next time.
    pub stale: bool,
}

/// The logo address from the list, if it is one the launcher will load: https and nothing else.
pub fn checked_url(raw: Option<&str>) -> Option<String> {
    let url = raw?.trim();
    let host_and_path = url.strip_prefix("https://")?;
    let plain = !url.chars().any(|c| c.is_whitespace() || c.is_control());
    (!host_and_path.is_empty() && plain && url.chars().count() <= MAX_URL_CHARS).then(|| url.to_string())
}

/// The logo address of `id` as the list last gave it.
pub fn url_of(cache: &CatalogCache, id: &str) -> Option<String> {
    cache.entries.iter().find(|entry| entry.game.id == id)?.game.icon.clone()
}

/// The logo of a game or a program as PNG bytes. The window only names the entry: the address
/// always comes from the list.
#[tauri::command]
pub async fn get_item_icon(state: State<'_, AppState>, game_id: String) -> AppResult<tauri::ipc::Response> {
    let url = url_of(&state.catalog.lock().unwrap(), &game_id);
    let url = url.ok_or_else(|| AppError::new("Dieser Eintrag hat kein Logo."))?;
    let dir = state.paths.icons();
    let loaded = load(&state.icon_http, &dir, &game_id, &url, FRESH_FOR).await?;
    if loaded.stale {
        // This start already has its picture; the new one is for the next.
        let http = state.icon_http.clone();
        tauri::async_runtime::spawn(async move {
            let _ = renew(&http, &dir, &game_id, &url).await;
        });
    }
    Ok(tauri::ipc::Response::new(loaded.bytes))
}

/// Where the copy of a logo lives. The address is part of the name, so a new address is a new
/// file; ids have no dot, so `<id>.` never matches another id's files.
pub fn cache_file(dir: &Path, id: &str, url: &str) -> PathBuf {
    let hash: String = Sha256::digest(url.as_bytes()).iter().take(8).map(|byte| format!("{byte:02x}")).collect();
    dir.join(format!("{id}.{hash}.png"))
}

/// The logo of `id`. A kept copy serves at once and without the network, however old it is;
/// `stale` says when it is older than `fresh_for`. Only without a copy is the logo downloaded here.
pub async fn load(http: &reqwest::Client, dir: &Path, id: &str, url: &str, fresh_for: Duration) -> AppResult<Loaded> {
    check_id(id)?;
    let file = cache_file(dir, id, url);
    if let Some(bytes) = fs::read(&file).ok().filter(|bytes| is_logo(bytes)) {
        let age = fs::metadata(&file).and_then(|meta| meta.modified()).ok().and_then(|time| time.elapsed().ok());
        return Ok(Loaded { bytes, stale: !age.is_some_and(|age| age < fresh_for) });
    }
    Ok(Loaded { bytes: renew(http, dir, id, url).await?, stale: false })
}

/// Downloads the logo and keeps it. A download that fails leaves the kept copy as it is.
pub async fn renew(http: &reqwest::Client, dir: &Path, id: &str, url: &str) -> AppResult<Vec<u8>> {
    check_id(id)?;
    let bytes = download(http, url).await?;
    // A picture that cannot be kept is still a picture.
    let _ = keep(dir, id, &cache_file(dir, id, url), &bytes);
    Ok(bytes)
}

fn is_logo(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_BYTES && bytes.starts_with(&PNG)
}

async fn download(http: &reqwest::Client, url: &str) -> AppResult<Vec<u8>> {
    let refused = || AppError::new("Logo konnte nicht geladen werden.");
    // That no hop leaves https is the client's rule (`client`).
    let response = http.get(url).timeout(TIMEOUT).send().await?.error_for_status()?;
    if response.content_length().is_some_and(|length| length > MAX_BYTES as u64) {
        return Err(refused());
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        bytes.extend_from_slice(&chunk?);
        if bytes.len() > MAX_BYTES {
            return Err(refused());
        }
    }
    if is_logo(&bytes) {
        Ok(bytes)
    } else {
        Err(refused())
    }
}

/// Writes the copy (temp file first) and removes the copies of this id's earlier addresses.
fn keep(dir: &Path, id: &str, file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = file.with_extension("png.tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, file)?;
    let own = format!("{id}.");
    for entry in fs::read_dir(dir)?.flatten() {
        let name = entry.file_name();
        let other = Some(name.as_os_str()) != file.file_name();
        if other && name.to_str().is_some_and(|name| name.starts_with(&own) && name.ends_with(".png")) {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    fn png(rest: &[u8]) -> Vec<u8> {
        [PNG.as_slice(), rest].concat()
    }

    fn files_in(dir: &Path) -> Vec<PathBuf> {
        let mut files: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
        files.sort();
        files
    }

    async fn get(server: &mockito::ServerGuard, dir: &Path, id: &str, path: &str, fresh_for: Duration) -> AppResult<Loaded> {
        load(&reqwest::Client::new(), dir, id, &format!("{}{path}", server.url()), fresh_for).await
    }

    #[test]
    fn only_https_addresses_count() {
        assert_eq!(checked_url(Some(" https://a.test/i.png ")).as_deref(), Some("https://a.test/i.png"));
        let long = format!("https://a.test/{}", "x".repeat(501 - "https://a.test/".len()));
        assert_eq!(long.len(), 501);
        for bad in [
            None,
            Some(""),
            Some("https://"),
            Some("http://a.test/i.png"),
            Some("file:///c:/i.png"),
            Some("data:image/png;base64,AAAA"),
            Some("https://a.test/i i.png"),
            Some(long.as_str()),
        ] {
            assert_eq!(checked_url(bad), None, "{bad:?}");
        }
        assert!(checked_url(Some(&long[..500])).is_some());
    }

    #[tokio::test]
    async fn a_logo_is_downloaded_once_and_then_kept() {
        let mut server = mockito::Server::new_async().await;
        let mock = server.mock("GET", "/i.png").with_body(png(b"1")).expect(1).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..2 {
            let loaded = get(&server, dir.path(), "nestclick", "/i.png", HOUR).await.unwrap();
            assert_eq!(loaded.bytes, png(b"1"));
            assert!(!loaded.stale);
        }
        mock.assert_async().await;
        assert!(cache_file(dir.path(), "nestclick", &format!("{}/i.png", server.url())).is_file());
    }

    #[tokio::test]
    async fn an_old_copy_serves_at_once_and_is_renewed_for_the_next_time() {
        let mut server = mockito::Server::new_async().await;
        let first = server.mock("GET", "/i.png").with_body(png(b"1")).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        get(&server, dir.path(), "nestclick", "/i.png", HOUR).await.unwrap();
        first.remove_async().await;

        // Older than allowed: the picture is there without a single request.
        let silent = server.mock("GET", "/i.png").expect(0).create_async().await;
        let old = get(&server, dir.path(), "nestclick", "/i.png", Duration::ZERO).await.unwrap();
        assert_eq!(old.bytes, png(b"1"));
        assert!(old.stale);
        silent.assert_async().await;
        silent.remove_async().await;

        server.mock("GET", "/i.png").with_body(png(b"2")).create_async().await;
        let url = format!("{}/i.png", server.url());
        assert_eq!(renew(&reqwest::Client::new(), dir.path(), "nestclick", &url).await.unwrap(), png(b"2"));
        let new = get(&server, dir.path(), "nestclick", "/i.png", HOUR).await.unwrap();
        assert_eq!(new.bytes, png(b"2"));
        assert!(!new.stale);
        assert_eq!(files_in(dir.path()).len(), 1);
    }

    #[tokio::test]
    async fn a_failed_renewal_keeps_the_old_copy() {
        let mut server = mockito::Server::new_async().await;
        let first = server.mock("GET", "/i.png").with_body(png(b"1")).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        get(&server, dir.path(), "nestclick", "/i.png", HOUR).await.unwrap();
        first.remove_async().await;
        for (status, body) in [(500, ""), (200, "<html>")] {
            let mock = server.mock("GET", "/i.png").with_status(status).with_body(body).create_async().await;
            let url = format!("{}/i.png", server.url());
            assert!(renew(&reqwest::Client::new(), dir.path(), "nestclick", &url).await.is_err());
            assert_eq!(get(&server, dir.path(), "nestclick", "/i.png", HOUR).await.unwrap().bytes, png(b"1"));
            mock.remove_async().await;
        }
    }

    #[tokio::test]
    async fn the_launchers_client_asks_no_address_that_is_not_https() {
        let mut server = mockito::Server::new_async().await;
        let mock = server.mock("GET", "/i.png").with_body(png(b"1")).expect(0).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        let url = format!("{}/i.png", server.url());
        assert!(url.starts_with("http://"));
        assert!(load(&client().unwrap(), dir.path(), "nestclick", &url, HOUR).await.is_err());
        mock.assert_async().await;
        assert!(files_in(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn without_a_copy_a_failed_download_is_an_error() {
        let mut server = mockito::Server::new_async().await;
        server.mock("GET", "/i.png").with_status(500).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        assert!(get(&server, dir.path(), "nestclick", "/i.png", HOUR).await.is_err());
        assert!(files_in(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn what_is_not_a_png_is_refused() {
        let mut server = mockito::Server::new_async().await;
        server.mock("GET", "/i.png").with_body("<html>").create_async().await;
        let dir = tempfile::tempdir().unwrap();
        assert!(get(&server, dir.path(), "nestclick", "/i.png", HOUR).await.is_err());
        assert!(files_in(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn too_large_is_refused() {
        let mut server = mockito::Server::new_async().await;
        server.mock("GET", "/i.png").with_body(png(&vec![0; MAX_BYTES])).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        assert!(get(&server, dir.path(), "nestclick", "/i.png", HOUR).await.is_err());
        assert!(files_in(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn too_large_without_a_length_is_refused() {
        let mut server = mockito::Server::new_async().await;
        let body = png(&vec![0; MAX_BYTES]);
        server.mock("GET", "/i.png").with_chunked_body(move |writer| writer.write_all(&body)).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        assert!(get(&server, dir.path(), "nestclick", "/i.png", HOUR).await.is_err());
        assert!(files_in(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn the_largest_allowed_logo_is_kept() {
        let mut server = mockito::Server::new_async().await;
        let body = png(&vec![0; MAX_BYTES - PNG.len()]);
        server.mock("GET", "/i.png").with_body(&body).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(get(&server, dir.path(), "nestclick", "/i.png", HOUR).await.unwrap().bytes.len(), MAX_BYTES);
    }

    #[tokio::test]
    async fn a_damaged_copy_is_fetched_again() {
        let mut server = mockito::Server::new_async().await;
        server.mock("GET", "/i.png").with_body(png(b"1")).create_async().await;
        let dir = tempfile::tempdir().unwrap();
        fs::write(cache_file(dir.path(), "nestclick", &format!("{}/i.png", server.url())), "kaputt").unwrap();
        assert_eq!(get(&server, dir.path(), "nestclick", "/i.png", HOUR).await.unwrap().bytes, png(b"1"));
    }

    #[tokio::test]
    async fn a_new_address_replaces_the_old_copy_of_that_id_only() {
        let mut server = mockito::Server::new_async().await;
        for path in ["/a.png", "/p.png", "/b.png"] {
            server.mock("GET", path).with_body(png(path.as_bytes())).create_async().await;
        }
        let dir = tempfile::tempdir().unwrap();
        get(&server, dir.path(), "nestclick", "/a.png", HOUR).await.unwrap();
        get(&server, dir.path(), "nestclick-pro", "/p.png", HOUR).await.unwrap();
        assert_eq!(get(&server, dir.path(), "nestclick", "/b.png", HOUR).await.unwrap().bytes, png(b"/b.png"));
        let url = |path: &str| format!("{}{path}", server.url());
        let mut expected =
            vec![cache_file(dir.path(), "nestclick", &url("/b.png")), cache_file(dir.path(), "nestclick-pro", &url("/p.png"))];
        expected.sort();
        assert_eq!(files_in(dir.path()), expected);
    }

    #[tokio::test]
    async fn an_id_that_is_no_id_is_refused() {
        let server = mockito::Server::new_async().await;
        let dir = tempfile::tempdir().unwrap();
        assert!(get(&server, dir.path(), "../fremd", "/i.png", HOUR).await.is_err());
        let url = format!("{}/i.png", server.url());
        assert!(renew(&reqwest::Client::new(), dir.path(), "../fremd", &url).await.is_err());
    }

    #[test]
    fn the_address_comes_from_the_list() {
        let entry = |id: &str, icon: Option<&str>| {
            let json = serde_json::json!({
                "game": {
                    "id": id, "name": id, "tagline": "", "description": "", "status": "available", "version": "v1",
                    "sizeBytes": 1, "tags": [], "palette": ["#000", "#fff"], "achievements": [], "releaseNotes": [],
                    "icon": icon,
                },
                "asset_url": null, "pack": null,
            });
            serde_json::from_value::<crate::catalog::CatalogEntry>(json).unwrap()
        };
        let url = "https://a.test/i.png";
        let cache = CatalogCache { fetched_at: None, entries: vec![entry("nestclick", Some(url)), entry("spiel", None)] };
        assert_eq!(url_of(&cache, "nestclick").as_deref(), Some(url));
        assert_eq!(url_of(&cache, "spiel"), None);
        assert_eq!(url_of(&cache, "fremd"), None);
    }
}
