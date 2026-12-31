//! The shop catalog: which games and which software exist and which version is current.
//! Source: catalog/games.json in this repository, plus each entry's latest
//! GitHub release. The last good answer is cached so the launcher opens instantly and offline.
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::error::{AppError, AppResult};
use crate::icons;
use crate::state::{AppState, Installation, CATALOG_FILE};
use crate::storage::{check_id, now_iso, save_json};

pub const CATALOG_URL: &str =
    "https://raw.githubusercontent.com/GameNestStudio/gamenest-studio-launcher/main/catalog/games.json";

const GITHUB_API: &str = "https://api.github.com";

const PALETTES: [[&str; 2]; 5] = [
    ["#f472b6", "#fbbf24"],
    ["#38bdf8", "#818cf8"],
    ["#34d399", "#14b8a6"],
    ["#fb923c", "#f43f5e"],
    ["#a78bfa", "#22d3ee"],
];

#[derive(Deserialize)]
struct CatalogFile {
    games: Vec<SourceGame>,
    /// Read by hand, so that a broken list or entry costs only itself.
    #[serde(default)]
    software: serde_json::Value,
}

/// One entry of games.json. Fields after `description` are optional extras for the shop.
#[derive(Deserialize)]
struct SourceGame {
    id: String,
    name: String,
    repo: Option<String>,
    asset_prefix: Option<String>,
    asset_suffix: Option<String>,
    pack: Option<String>,
    #[serde(default)]
    description: String,
    tagline: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    palette: Option<[String; 2]>,
    status: Option<String>,
    /// The game wants the signed-in GameNest account when it starts.
    #[serde(default)]
    account: bool,
    /// The program in the download that starts it. Games without one are Godot packs.
    exe: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    workdir: Option<String>,
    /// The https address of its logo (a PNG). Taken as any value, so a wrong type costs only the logo.
    #[serde(default)]
    icon: serde_json::Value,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    body: Option<String>,
    published_at: Option<String>,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    size: u64,
    browser_download_url: String,
    /// "sha256:…"; GitHub works it out for every upload.
    digest: Option<String>,
}

/// The two areas of the shop. Software has no place in the account: no playtime, no library.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Game,
    Software,
}

/// How something that is not a Godot pack starts. Paths are relative to its folder.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Program {
    pub exe: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Without one it starts in the folder of `exe`.
    #[serde(default)]
    pub workdir: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Achievement {
    pub id: String,
    pub name: String,
    pub description: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseNote {
    pub version: String,
    pub date: String,
    pub title: Option<String>,
    pub items: Vec<String>,
}

/// A game or a program as the UI sees it.
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CatalogGame {
    pub id: String,
    #[serde(default)]
    pub kind: Kind,
    pub name: String,
    pub tagline: String,
    pub description: String,
    pub status: String,
    pub version: String,
    pub size_bytes: u64,
    pub tags: Vec<String>,
    pub palette: [String; 2],
    pub achievements: Vec<Achievement>,
    pub release_notes: Vec<ReleaseNote>,
    /// The launcher hands the GameNest sign-in to this game at start (`"account": true`).
    #[serde(default)]
    pub account: bool,
    /// The https address of its logo. The window asks `get_item_icon` for the picture itself.
    #[serde(default)]
    pub icon: Option<String>,
}

/// A game plus what the installer needs, kept out of the UI payload.
#[derive(Serialize, Deserialize, Clone)]
pub struct CatalogEntry {
    pub game: CatalogGame,
    pub asset_url: Option<String>,
    pub pack: Option<String>,
    /// Set for everything that is not a Godot pack.
    #[serde(default)]
    pub program: Option<Program>,
    /// SHA-256 of the download, 64 lowercase hex digits.
    #[serde(default)]
    pub sha256: Option<String>,
    /// The download is the program itself, not a zip.
    #[serde(default)]
    pub single_exe: bool,
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct CatalogCache {
    pub fetched_at: Option<String>,
    pub entries: Vec<CatalogEntry>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogView {
    games: Vec<CatalogGame>,
    software: Vec<CatalogGame>,
    offline: bool,
    fetched_at: Option<String>,
    error: Option<String>,
}

/// `refresh = false` answers from the cache (instant start), `true` asks GitHub.
#[tauri::command]
pub async fn get_catalog(state: State<'_, AppState>, refresh: bool) -> AppResult<CatalogView> {
    let cached = state.catalog.lock().unwrap().clone();
    if !refresh && !cached.entries.is_empty() {
        return Ok(view(&cached, false, None));
    }
    match fetch(&state.http, CATALOG_URL, GITHUB_API, &cached.entries).await {
        Ok(mut entries) => {
            keep_installed(&mut entries, &cached.entries, &state.installs.lock().unwrap());
            let fresh = CatalogCache { fetched_at: Some(now_iso()), entries };
            save_json(&state.paths.file(CATALOG_FILE), &fresh)?;
            *state.catalog.lock().unwrap() = fresh.clone();
            Ok(view(&fresh, false, None))
        }
        Err(error) if !cached.entries.is_empty() => Ok(view(&cached, true, Some(error.0))),
        Err(error) => Err(error),
    }
}

/// Installed software stays known when the list no longer has it: the launcher is the only place
/// to start and to remove it.
fn keep_installed(entries: &mut Vec<CatalogEntry>, cached: &[CatalogEntry], installs: &[Installation]) {
    for last in cached.iter().filter(|entry| entry.game.kind == Kind::Software) {
        let id = &last.game.id;
        let installed = installs.iter().any(|install| install.game_id == *id && install.kind == Kind::Software);
        if installed && !entries.iter().any(|entry| entry.game.id == *id) {
            entries.push(last.clone());
        }
    }
}

fn view(cache: &CatalogCache, offline: bool, error: Option<String>) -> CatalogView {
    let of = |kind| cache.entries.iter().map(|entry| &entry.game).filter(|game| game.kind == kind).cloned().collect();
    CatalogView {
        games: of(Kind::Game),
        software: of(Kind::Software),
        offline,
        fetched_at: cache.fetched_at.clone(),
        error,
    }
}

pub(crate) async fn fetch(
    http: &reqwest::Client,
    catalog_url: &str,
    api: &str,
    cached: &[CatalogEntry],
) -> AppResult<Vec<CatalogEntry>> {
    let file: CatalogFile = http.get(catalog_url).send().await?.error_for_status()?.json().await?;
    let mut entries: Vec<CatalogEntry> = Vec::new();
    for source in file.games {
        if check_id(&source.id).is_err() {
            continue;
        }
        entries.push(build_entry(http, api, source, Kind::Game).await?);
    }
    // Software never costs the players their games: what cannot be read is left out, what cannot
    // be loaded stays as it was last time.
    for value in file.software.as_array().into_iter().flatten() {
        let Ok(source) = SourceGame::deserialize(value) else { continue };
        let taken = entries.iter().any(|entry| entry.game.id == source.id);
        if taken || source.exe.is_none() || check_id(&source.id).is_err() {
            continue;
        }
        let id = source.id.clone();
        let last = || cached.iter().find(|entry| entry.game.id == id && entry.game.kind == Kind::Software).cloned();
        entries.extend(build_entry(http, api, source, Kind::Software).await.ok().or_else(last));
    }
    Ok(entries)
}

async fn build_entry(http: &reqwest::Client, api: &str, source: SourceGame, kind: Kind) -> AppResult<CatalogEntry> {
    let palette = source.palette.clone().unwrap_or_else(|| default_palette(&source.id));
    let tagline = source.tagline.clone().unwrap_or_else(|| first_phrase(&source.description));
    let program = source.exe.map(|exe| Program { exe, args: source.args, workdir: source.workdir });
    let mut entry = CatalogEntry {
        game: CatalogGame {
            id: source.id,
            kind,
            name: source.name,
            tagline,
            description: source.description,
            status: source.status.unwrap_or_else(|| "available".into()),
            version: String::new(),
            size_bytes: 0,
            tags: source.tags,
            palette,
            achievements: Vec::new(),
            release_notes: Vec::new(),
            account: source.account && kind == Kind::Game,
            icon: icons::checked_url(source.icon.as_str()),
        },
        asset_url: None,
        pack: source.pack,
        program,
        sha256: None,
        single_exe: false,
    };

    let Some(repo) = source.repo.as_deref().filter(|_| entry.game.status == "available") else {
        entry.game.status = "coming-soon".into();
        return Ok(entry);
    };

    let url = format!("{api}/repos/{repo}/releases/latest");
    let release: GhRelease = http
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()
        .map_err(|e| AppError::new(format!("Release von {} nicht gefunden: {e}", entry.game.name)))?
        .json()
        .await?;

    let prefix = source.asset_prefix.as_deref().unwrap_or("");
    let suffix = source.asset_suffix.as_deref();
    let exe_name = entry.program.as_ref().map(|program| file_name(&program.exe).to_string());
    let wanted = |name: &str| match (suffix, kind, &exe_name) {
        // Software is usually the bare program, under its own name.
        (None, Kind::Software, Some(exe)) => name == exe,
        _ => name.starts_with(prefix) && name.ends_with(suffix.unwrap_or(".zip")),
    };
    let asset = release
        .assets
        .iter()
        .find(|asset| wanted(&asset.name))
        .filter(|asset| asset.browser_download_url.starts_with("https://"));

    let date = release.published_at.as_deref().unwrap_or("").chars().take(10).collect::<String>();
    entry.game.version = release.tag_name.clone();
    entry.game.release_notes = vec![parse_notes(release.body.as_deref().unwrap_or(""), &release.tag_name, &date)];
    match asset {
        Some(asset) => {
            entry.game.size_bytes = asset.size;
            entry.asset_url = Some(asset.browser_download_url.clone());
            entry.sha256 = sha256_of(asset.digest.as_deref());
            entry.single_exe = asset.name.to_ascii_lowercase().ends_with(".exe");
        }
        // Installed software must stay startable, so its last known state serves better.
        None if kind == Kind::Software => {
            return Err(AppError::new(format!("Im Release von {} fehlt die Datei.", entry.game.name)));
        }
        None => entry.game.status = "coming-soon".into(),
    }
    Ok(entry)
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The checksum from GitHub's "sha256:…", or nothing when it is anything else.
fn sha256_of(digest: Option<&str>) -> Option<String> {
    let hex = digest?.strip_prefix("sha256:")?.to_ascii_lowercase();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

fn parse_notes(body: &str, version: &str, date: &str) -> ReleaseNote {
    let mut title = None;
    let mut items = Vec::new();
    for line in body.lines() {
        let line = line.trim();
        // Below a line NestClick repeats everything in English.
        if line == "---" {
            break;
        }
        if let Some(heading) = line.strip_prefix("## ").or_else(|| line.strip_prefix("# ")) {
            if title.is_none() {
                title = Some(clean_markdown(heading));
            }
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            items.push(clean_markdown(item));
        }
    }
    ReleaseNote { version: version.into(), date: date.into(), title, items }
}

fn clean_markdown(text: &str) -> String {
    text.replace("**", "").replace('`', "").trim().to_string()
}

fn first_phrase(description: &str) -> String {
    let end = description.find([':', '.']).unwrap_or(description.len());
    let phrase = description[..end].trim();
    if phrase.is_empty() {
        String::new()
    } else {
        format!("{phrase}.")
    }
}

fn default_palette(id: &str) -> [String; 2] {
    let hash = id.bytes().fold(7u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
    let pick = PALETTES[(hash as usize) % PALETTES.len()];
    [pick[0].to_string(), pick[1].to_string()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Start;

    async fn entry_from(json: &str) -> CatalogEntry {
        let source: SourceGame = serde_json::from_str(json).unwrap();
        build_entry(&reqwest::Client::new(), "http://127.0.0.1:9", source, Kind::Game).await.unwrap()
    }

    #[tokio::test]
    async fn account_flag_comes_from_the_catalog() {
        let entry = entry_from(r#"{"id":"spiel-a","name":"A","status":"coming-soon","account":true}"#).await;
        assert!(entry.game.account);
    }

    #[tokio::test]
    async fn account_flag_defaults_to_false() {
        let entry = entry_from(r#"{"id":"spiel-b","name":"B","status":"coming-soon"}"#).await;
        assert!(!entry.game.account);
    }

    #[test]
    fn old_cache_without_account_still_loads() {
        let game: CatalogGame = serde_json::from_str(
            r##"{"id":"x","name":"X","tagline":"","description":"","status":"available","version":"","sizeBytes":0,"tags":[],"palette":["#000","#fff"],"achievements":[],"releaseNotes":[]}"##,
        )
        .unwrap();
        assert!(!game.account);
    }

    const SHA: &str = "296edda6a4c11377513dcae8f77f89c365fa2bd127021691bca634918b11a5c0";

    /// GitHub and the list in one: `list` as games.json, each release under its repo.
    async fn github(list: &str, releases: &[(&str, usize, &str)]) -> mockito::ServerGuard {
        let mut server = mockito::Server::new_async().await;
        server.mock("GET", "/games.json").with_body(list).create_async().await;
        for (repo, status, body) in releases {
            let path = format!("/repos/{repo}/releases/latest");
            server.mock("GET", path.as_str()).with_status(*status).with_body(body).create_async().await;
        }
        server
    }

    fn release(files: &[&str]) -> String {
        let assets: Vec<_> = files
            .iter()
            .map(|name| {
                serde_json::json!({
                    "name": name, "size": 5, "digest": format!("sha256:{SHA}"),
                    "browser_download_url": format!("https://example.test/{name}"),
                })
            })
            .collect();
        serde_json::json!({"tag_name": "v1", "body": "- neu", "published_at": "2026-12-28T15:30:58Z", "assets": assets})
            .to_string()
    }

    async fn entries(server: &mockito::ServerGuard, cached: &[CatalogEntry]) -> AppResult<Vec<CatalogEntry>> {
        fetch(&reqwest::Client::new(), &format!("{}/games.json", server.url()), &server.url(), cached).await
    }

    fn ids(entries: &[CatalogEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.game.id.as_str()).collect()
    }

    const NESTCLICK: &str = r#"{"id":"nestclick","name":"NestClick","repo":"a/nestclick","exe":"nestclick.exe","account":true}"#;
    const PACK_GAME: &str = r#"{"id":"spiel","name":"Spiel","repo":"a/spiel","pack":"a.pck"}"#;

    fn list(games: &str, software: &str) -> String {
        format!(r#"{{"games":[{games}],"software":[{software}]}}"#)
    }

    #[tokio::test]
    async fn program_fields_and_checksum_reach_the_entry() {
        let game = r#"{"id":"spiel","name":"Spiel","repo":"a/spiel","exe":"Spiel.exe","args":["-windowed"],"workdir":"daten"}"#;
        let server = github(&list(game, ""), &[("a/spiel", 200, &release(&["spiel.zip"]))]).await;
        let found = entries(&server, &[]).await.unwrap();
        assert_eq!(
            found[0].program,
            Some(Program { exe: "Spiel.exe".into(), args: vec!["-windowed".into()], workdir: Some("daten".into()) })
        );
        assert_eq!(found[0].sha256.as_deref(), Some(SHA));
        assert!(!found[0].single_exe);
        assert_eq!(found[0].game.kind, Kind::Game);
    }

    #[tokio::test]
    async fn game_without_exe_stays_a_godot_pack() {
        let server = github(&list(PACK_GAME, ""), &[("a/spiel", 200, &release(&["spiel.zip"]))]).await;
        let found = entries(&server, &[]).await.unwrap();
        assert!(found[0].program.is_none());
        assert_eq!(found[0].pack.as_deref(), Some("a.pck"));
    }

    #[tokio::test]
    async fn a_game_can_be_one_single_program() {
        let game = r#"{"id":"spiel","name":"Spiel","repo":"a/spiel","exe":"Spiel.exe","asset_suffix":".exe"}"#;
        let server = github(&list(game, ""), &[("a/spiel", 200, &release(&["spiel-v1.exe"]))]).await;
        assert!(entries(&server, &[]).await.unwrap()[0].single_exe);
    }

    #[tokio::test]
    async fn software_picks_the_file_named_like_its_exe() {
        let files = release(&["nestclick.exe.sha256", "alt-nestclick.exe", "nestclick.exe"]);
        let server = github(&list("", NESTCLICK), &[("a/nestclick", 200, &files)]).await;
        let found = entries(&server, &[]).await.unwrap();
        assert_eq!(found[0].asset_url.as_deref(), Some("https://example.test/nestclick.exe"));
        assert!(found[0].single_exe);
        assert_eq!(found[0].game.kind, Kind::Software);
        assert!(!found[0].game.account, "software never gets the sign-in");
    }

    #[tokio::test]
    async fn broken_software_never_blocks_the_games() {
        let software = format!(r#"{{"id":5}},{{"id":"ohne-exe","name":"X","repo":"a/x"}},{NESTCLICK}"#);
        let answers = [("a/spiel", 200, release(&["spiel.zip"])), ("a/nestclick", 404, "{}".into())];
        let answers: Vec<_> = answers.iter().map(|(repo, status, body)| (*repo, *status, body.as_str())).collect();
        let server = github(&list(PACK_GAME, &software), &answers).await;
        assert_eq!(ids(&entries(&server, &[]).await.unwrap()), ["spiel"]);

        // The last known state stays when there is one.
        let good = github(&list("", NESTCLICK), &[("a/nestclick", 200, &release(&["nestclick.exe"]))]).await;
        let cached = entries(&good, &[]).await.unwrap();
        let found = entries(&server, &cached).await.unwrap();
        assert_eq!(ids(&found), ["spiel", "nestclick"]);
        assert_eq!(found[1].game.version, "v1");
    }

    /// NestClick's file was called klickwerk.exe until v0.5.0.
    #[tokio::test]
    async fn software_release_without_its_file_keeps_the_last_state() {
        let good = github(&list("", NESTCLICK), &[("a/nestclick", 200, &release(&["nestclick.exe"]))]).await;
        let cached = entries(&good, &[]).await.unwrap();
        let renamed = github(&list("", NESTCLICK), &[("a/nestclick", 200, &release(&["klickwerk.exe"]))]).await;
        let found = entries(&renamed, &cached).await.unwrap();
        assert_eq!(found[0].game.status, "available");
        assert_eq!(found[0].asset_url.as_deref(), Some("https://example.test/nestclick.exe"));
        assert!(entries(&renamed, &[]).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn software_that_is_no_list_costs_no_games() {
        for software in ["null", "{}", "5"] {
            let list = format!(r#"{{"games":[{PACK_GAME}],"software":{software}}}"#);
            let server = github(&list, &[("a/spiel", 200, &release(&["spiel.zip"]))]).await;
            assert_eq!(entries(&server, &[]).await.map(|found| found.len()).ok(), Some(1), "{software}");
        }
    }

    #[test]
    fn installed_software_stays_when_the_list_drops_it() {
        let entry = |id: &str, kind| {
            let mut entry: CatalogEntry = serde_json::from_str(OLD_ENTRY).unwrap();
            entry.game.id = id.into();
            entry.game.kind = kind;
            entry
        };
        let install = |id: &str, kind| Installation {
            game_id: id.into(),
            version: "v1".into(),
            installed_at: String::new(),
            kind,
            start: Start::Program(Program { exe: "x.exe".into(), args: Vec::new(), workdir: None }),
        };
        let cached = ["a", "b", "c", "d"].map(|id| entry(id, Kind::Software));
        let installs = ["a", "b", "d"].map(|id| install(id, Kind::Software));
        // "a" is gone, "b" still there, "c" was never installed, "d" is a game now.
        let mut fresh = vec![entry("b", Kind::Software), entry("d", Kind::Game)];
        keep_installed(&mut fresh, &cached, &installs);
        assert_eq!(ids(&fresh), ["b", "d", "a"]);

        // A game that left the shop leaves it as before.
        let mut fresh = Vec::new();
        keep_installed(&mut fresh, &[entry("e", Kind::Game)], &[install("e", Kind::Game)]);
        assert!(fresh.is_empty());
    }

    #[tokio::test]
    async fn broken_game_release_still_fails_the_refresh() {
        let server = github(&list(PACK_GAME, ""), &[("a/spiel", 404, "{}")]).await;
        assert!(entries(&server, &[]).await.is_err());
    }

    #[tokio::test]
    async fn software_cannot_take_a_games_id() {
        let software = r#"{"id":"spiel","name":"Falsch","repo":"a/spiel","exe":"x.exe"}"#;
        let server = github(&list(PACK_GAME, software), &[("a/spiel", 200, &release(&["spiel.zip", "x.exe"]))]).await;
        let found = entries(&server, &[]).await.unwrap();
        assert_eq!(ids(&found), ["spiel"]);
        assert_eq!(found[0].game.kind, Kind::Game);
    }

    #[test]
    fn only_a_whole_sha256_counts() {
        assert_eq!(sha256_of(Some(&format!("sha256:{}", SHA.to_uppercase()))).as_deref(), Some(SHA));
        assert_eq!(sha256_of(Some("sha512:abc")), None);
        assert_eq!(sha256_of(Some("sha256:abc")), None);
        assert_eq!(sha256_of(None), None);
    }

    #[test]
    fn notes_stop_at_the_line() {
        assert_eq!(parse_notes("- a\n\n---\n\n- b", "v1", "").items, ["a"]);
    }

    #[test]
    fn view_keeps_games_and_software_apart() {
        let mut game: CatalogEntry = serde_json::from_str(OLD_ENTRY).unwrap();
        let mut entries = vec![game.clone()];
        game.game.id = "nestclick".into();
        game.game.kind = Kind::Software;
        entries.push(game);
        let view = view(&CatalogCache { fetched_at: None, entries }, false, None);
        assert_eq!(view.games.iter().map(|game| game.id.as_str()).collect::<Vec<_>>(), ["x"]);
        assert_eq!(view.software.iter().map(|game| game.id.as_str()).collect::<Vec<_>>(), ["nestclick"]);
    }

    /// An entry as version 0.4.0 wrote it into catalog-cache.json.
    const OLD_ENTRY: &str = r##"{"game":{"id":"x","name":"X","tagline":"","description":"","status":"available","version":"v1","sizeBytes":1,"tags":[],"palette":["#000","#fff"],"achievements":[],"releaseNotes":[],"account":true},"asset_url":"https://example.test/x.zip","pack":"x.pck"}"##;

    #[test]
    fn old_cache_without_new_fields_still_loads() {
        let entry: CatalogEntry = serde_json::from_str(OLD_ENTRY).unwrap();
        assert_eq!(entry.game.kind, Kind::Game);
        assert!(entry.program.is_none());
        assert!(entry.sha256.is_none());
        assert!(entry.game.icon.is_none());
    }

    #[tokio::test]
    async fn the_logo_address_reaches_the_entry() {
        let entry =
            entry_from(r#"{"id":"a","name":"A","status":"coming-soon","icon":"https://a.test/i.png"}"#).await;
        assert_eq!(entry.game.icon.as_deref(), Some("https://a.test/i.png"));
    }

    #[tokio::test]
    async fn a_logo_that_is_no_https_address_is_left_out() {
        let entry = entry_from(r#"{"id":"a","name":"A","status":"coming-soon","icon":"http://a.test/i.png"}"#).await;
        assert!(entry.game.icon.is_none());
    }

    #[tokio::test]
    async fn a_logo_that_is_no_text_costs_nothing() {
        let game = r#"{"id":"spiel","name":"Spiel","repo":"a/spiel","pack":"a.pck","icon":5}"#;
        let software = NESTCLICK.replace(r#""account":true"#, r#""icon":{"x":1}"#);
        let answers = [("a/spiel", 200, release(&["spiel.zip"])), ("a/nestclick", 200, release(&["nestclick.exe"]))];
        let answers: Vec<_> = answers.iter().map(|(repo, status, body)| (*repo, *status, body.as_str())).collect();
        let server = github(&list(game, &software), &answers).await;
        let found = entries(&server, &[]).await.unwrap();
        assert_eq!(ids(&found), ["spiel", "nestclick"]);
        assert!(found.iter().all(|entry| entry.game.icon.is_none()));
    }
}
