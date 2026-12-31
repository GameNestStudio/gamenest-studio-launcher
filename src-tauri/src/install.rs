//! Install and update: download the zip (or the bare program), check it against GitHub's
//! checksum, unpack it next to the old version, for Godot packs make sure the matching Godot
//! program is there, then swap the folders in one step.
//! Save games are not touched as long as the game keeps them in the player's AppData.
use std::fs::File;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use sha2::Sha256;
use tauri::{AppHandle, Emitter, State};

use crate::catalog::{CatalogEntry, Kind, Program};
use crate::download::{download, CANCEL, PAUSE, RUN};
use crate::error::{AppError, AppResult};
use crate::processes::running_in;
use crate::runtime::{ensure_runtime, pack_engine_version};
use crate::state::{AppState, Installation, Start};
use crate::storage::{check_id, check_relative, hash_file, now_iso, Paths};

const CLOSE_GAME_FIRST: &str = "Beende zuerst das Spiel.";

const RENAME_TRIES: u32 = 10;
const RENAME_PAUSE: Duration = Duration::from_millis(if cfg!(test) { 10 } else { 200 });

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Progress<'a> {
    game_id: &'a str,
    phase: &'a str,
    done_bytes: u64,
    total_bytes: u64,
    bytes_per_second: f64,
}

#[tauri::command]
pub fn get_installs(state: State<'_, AppState>) -> Vec<Installation> {
    state.installs.lock().unwrap().clone()
}

#[tauri::command]
pub async fn install_game(
    app: AppHandle,
    state: State<'_, AppState>,
    game_id: String,
) -> AppResult<Installation> {
    check_id(&game_id)?;
    let entry = state
        .catalog
        .lock()
        .unwrap()
        .entries
        .iter()
        .find(|entry| entry.game.id == game_id)
        .cloned()
        .ok_or_else(|| AppError::new("Das gibt es nicht im Shop."))?;
    let url = entry.asset_url.clone().ok_or_else(|| AppError::new("Dafür gibt es noch keinen Download."))?;
    refuse_while_open(&state, entry.game.kind, &game_id, &entry.game.name)?;

    let flag = {
        let mut jobs = state.jobs.lock().unwrap();
        if jobs.contains_key(&game_id) {
            return Err(AppError::new("Das wird schon heruntergeladen."));
        }
        let flag = Arc::new(AtomicU8::new(RUN));
        jobs.insert(game_id.clone(), flag.clone());
        flag
    };

    let result = run_install(&app, &state, &entry, &url, &flag).await;
    state.jobs.lock().unwrap().remove(&game_id);

    match &result {
        Err(error) if error.0 == crate::error::CANCELLED => {
            let _ = std::fs::remove_file(part_path(&state.paths, &entry));
        }
        _ => {}
    }
    result
}

async fn run_install(
    app: &AppHandle,
    state: &AppState,
    entry: &CatalogEntry,
    url: &str,
    flag: &AtomicU8,
) -> AppResult<Installation> {
    let paths = &state.paths;
    let (game_id, kind) = (entry.game.id.as_str(), entry.game.kind);
    tokio::fs::create_dir_all(paths.downloads()).await?;
    tokio::fs::create_dir_all(paths.items(kind)).await?;

    let emit = |phase: &str, done: u64, total: u64, speed: f64| {
        let _ = app.emit(
            "install-progress",
            Progress { game_id, phase, done_bytes: done, total_bytes: total, bytes_per_second: speed },
        );
    };

    // 1. The download
    let part = part_path(paths, entry);
    download(&state.http, url, &part, flag, |d, t, s| emit("game", d, t, s)).await?;

    // 2. Check it and unpack it next to the current install
    emit("unpack", 0, 1, 0.0);
    let staging = paths.items(kind).join(format!(".staging-{game_id}"));
    let unpacked = tokio::task::spawn_blocking({
        let (part, staging, entry) = (part.clone(), staging.clone(), entry.clone());
        move || prepare_files(&part, &staging, &entry)
    })
    .await??;

    // 3. Matching Godot program (only for packs, and only downloaded the first time)
    let start = match unpacked {
        Unpacked::Pack(pack_file) => {
            let runtime = pack_engine_version(&staging.join(&pack_file))?;
            ensure_runtime(&state.http, paths, &runtime, flag, |d, t, s| emit("runtime", d, t, s)).await?;
            Start::Godot { pack_file, runtime }
        }
        Unpacked::Program(program) => Start::Program(program),
    };

    // 4. Swap folders, keep the old one until the new one is in place. The download may have
    // taken long enough to start the old version.
    refuse_while_open(state, kind, game_id, &entry.game.name)?;
    let target = paths.item_dir(kind, game_id);
    let old = paths.items(kind).join(format!(".old-{game_id}"));
    tokio::task::spawn_blocking(move || swap(&staging, &target, &old)).await??;
    let _ = tokio::fs::remove_file(&part).await;

    let installation = Installation {
        game_id: game_id.to_string(),
        version: entry.game.version.clone(),
        installed_at: now_iso(),
        kind,
        start,
    };
    {
        let mut installs = state.installs.lock().unwrap();
        installs.retain(|install| install.game_id != game_id);
        installs.push(installation.clone());
    }
    state.save_installs()?;
    emit("done", 1, 1, 0.0);
    Ok(installation)
}

/// No update and no uninstall under a running game or program.
fn refuse_while_open(state: &AppState, kind: Kind, id: &str, name: &str) -> AppResult<()> {
    if state.running.lock().unwrap().as_ref().is_some_and(|running| running.game_id == id) {
        return Err(AppError::new(CLOSE_GAME_FIRST));
    }
    ensure_closed(&state.paths.item_dir(kind, id), kind, name)
}

/// What a checked and unpacked download starts with; the Godot version is still open.
#[derive(Debug, PartialEq)]
enum Unpacked {
    Pack(String),
    Program(Program),
}

/// Checks the download and lays its files out in a fresh staging folder.
fn prepare_files(part: &Path, staging: &Path, entry: &CatalogEntry) -> AppResult<Unpacked> {
    // Godot packs run inside the signed Godot program; anything else runs as it comes.
    verify(part, entry.sha256.as_deref(), entry.program.is_some())?;
    if staging.exists() {
        std::fs::remove_dir_all(staging)?;
    }
    std::fs::create_dir_all(staging)?;
    let Some(declared) = &entry.program else {
        let names = unpack(part, staging)?;
        let pack = match entry.pack.as_deref() {
            Some(wanted) => find_file(&names, wanted),
            None => names.iter().map(String::as_str).find(|name| name.ends_with(".pck")),
        };
        let pack = pack.ok_or_else(|| AppError::new("Im Download fehlt die Spieldatei (.pck)."))?;
        return Ok(Unpacked::Pack(pack.to_string()));
    };
    let names = if entry.single_exe {
        check_relative(&declared.exe)?;
        let exe = staging.join(&declared.exe);
        std::fs::create_dir_all(exe.parent().unwrap_or(staging))?;
        std::fs::copy(part, &exe)?;
        vec![slashed(&declared.exe)]
    } else {
        unpack(part, staging)?
    };
    let program = resolve_program(&names, declared)?;
    if let Some(workdir) = &program.workdir {
        std::fs::create_dir_all(staging.join(workdir))?;
    }
    Ok(Unpacked::Program(program))
}

/// Compares the download with the checksum from GitHub. A wrong one is deleted, so the next try
/// loads it again instead of resuming it.
fn verify(part: &Path, sha256: Option<&str>, required: bool) -> AppResult<()> {
    match sha256 {
        Some(expected) if hash_file::<Sha256>(part)? == expected => Ok(()),
        Some(_) => {
            std::fs::remove_file(part)?;
            Err(AppError::new("Der Download ist beschädigt (Prüfsumme falsch). Bitte erneut versuchen."))
        }
        None if required => {
            Err(AppError::new("Für diesen Download gibt es keine Prüfsumme. Er wird deshalb nicht installiert."))
        }
        None => Ok(()),
    }
}

/// Unpacks into `staging` and returns the names of the files, relative to it, with `/`.
fn unpack(archive: &Path, staging: &Path) -> AppResult<Vec<String>> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(archive)?))?;
    let mut names = Vec::new();
    for index in 0..zip.len() {
        let mut item = zip.by_index(index)?;
        // enclosed_name() rejects "../" paths, so an archive can't write outside the game folder.
        let Some(relative) = item.enclosed_name() else { continue };
        let out = staging.join(&relative);
        if item.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        io::copy(&mut item, &mut File::create(&out)?)?;
        names.push(slashed(&relative.to_string_lossy()));
    }
    Ok(names)
}

/// `path` with `/` between its parts and without "." in between.
fn slashed(path: &str) -> String {
    path.split(['/', '\\']).filter(|part| !part.is_empty() && *part != ".").collect::<Vec<_>>().join("/")
}

/// The file `wanted`, also when everything in the download sits in one more folder. Of several,
/// the uppermost: Unreal puts a small starter on top and the game of the same name further down.
fn find_file<'a>(names: &'a [String], wanted: &str) -> Option<&'a str> {
    let wanted = slashed(wanted).to_lowercase();
    let below = format!("/{wanted}");
    names
        .iter()
        .filter(|name| {
            let name = name.to_lowercase();
            name == wanted || name.ends_with(&below)
        })
        .min_by_key(|name| name.matches('/').count())
        .map(String::as_str)
}

/// The start as the list declares it, with the paths the download really has.
fn resolve_program(names: &[String], declared: &Program) -> AppResult<Program> {
    check_relative(&declared.exe)?;
    let missing = || AppError::new(format!("Im Download fehlt die Startdatei ({}).", declared.exe));
    let exe = find_file(names, &declared.exe)
        .filter(|name| name.to_lowercase().ends_with(".exe"))
        .ok_or_else(missing)?;
    let workdir = match &declared.workdir {
        Some(workdir) => {
            check_relative(workdir)?;
            // The declared paths count from the folder everything sits in.
            let extra = exe.split('/').count() - slashed(&declared.exe).split('/').count();
            let top = exe.split('/').take(extra).collect::<Vec<_>>().join("/");
            Some(slashed(&format!("{top}/{workdir}")))
        }
        None => None,
    };
    Ok(Program { exe: exe.to_string(), args: declared.args.clone(), workdir })
}

/// Puts `staging` in the place of `target`. When that fails, the old version is back in place.
fn swap(staging: &Path, target: &Path, old: &Path) -> AppResult<()> {
    if old.exists() {
        std::fs::remove_dir_all(old)?;
    }
    let had_old = target.exists();
    if had_old {
        rename_patiently(target, old)?;
    }
    if let Err(error) = rename_patiently(staging, target) {
        if had_old {
            rename_patiently(old, target)?;
        }
        return Err(error.into());
    }
    // The new version is in place; a leftover goes with the next update.
    let _ = std::fs::remove_dir_all(old);
    Ok(())
}

/// Windows refuses to rename a folder while a file in it is open, and virus scanners look into
/// fresh programs for a moment.
fn rename_patiently(from: &Path, to: &Path) -> io::Result<()> {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    let mut tries = 1;
    loop {
        match std::fs::rename(from, to) {
            Err(error)
                if tries < RENAME_TRIES
                    && matches!(error.raw_os_error(), Some(ACCESS_DENIED | SHARING_VIOLATION)) =>
            {
                tries += 1;
                std::thread::sleep(RENAME_PAUSE);
            }
            result => return result,
        }
    }
}

/// Refused while a program from the folder runs, even one the launcher did not start.
pub fn ensure_closed(dir: &Path, kind: Kind, name: &str) -> AppResult<()> {
    if running_in(dir).is_empty() {
        return Ok(());
    }
    Err(AppError::new(match kind {
        Kind::Game => CLOSE_GAME_FIRST.to_string(),
        Kind::Software => format!(
            "Beende zuerst {name}. Läuft es im Hintergrund, findest du es unten rechts neben der Uhr."
        ),
    }))
}

fn part_path(paths: &Paths, entry: &CatalogEntry) -> PathBuf {
    let safe_version: String = entry
        .game
        .version
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .collect();
    let ending = if entry.single_exe { "exe" } else { "zip" };
    paths.downloads().join(format!("{}-{safe_version}.{ending}.part", entry.game.id))
}

#[tauri::command]
pub fn pause_install(state: State<'_, AppState>, game_id: String) {
    if let Some(flag) = state.jobs.lock().unwrap().get(&game_id) {
        flag.store(PAUSE, Ordering::Relaxed);
    }
}

/// Stops a running download, or throws away a paused one.
#[tauri::command]
pub fn cancel_install(state: State<'_, AppState>, game_id: String) -> AppResult<()> {
    check_id(&game_id)?;
    if let Some(flag) = state.jobs.lock().unwrap().get(&game_id) {
        flag.store(CANCEL, Ordering::Relaxed);
        return Ok(());
    }
    let prefix = format!("{game_id}-");
    if let Ok(dir) = std::fs::read_dir(state.paths.downloads()) {
        for file in dir.flatten() {
            let name = file.file_name().to_string_lossy().to_string();
            if name.starts_with(&prefix) && name.ends_with(".part") {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn uninstall_game(state: State<'_, AppState>, game_id: String) -> AppResult<()> {
    check_id(&game_id)?;
    let kind = state
        .installs
        .lock()
        .unwrap()
        .iter()
        .find(|install| install.game_id == game_id)
        .map(|install| install.kind)
        .unwrap_or_default();
    refuse_while_open(&state, kind, &game_id, &state.name_of(&game_id))?;
    let dir = state.paths.item_dir(kind, &game_id);
    tokio::task::spawn_blocking(move || {
        if dir.exists() {
            std::fs::remove_dir_all(dir)
        } else {
            Ok(())
        }
    })
    .await??;
    state.installs.lock().unwrap().retain(|install| install.game_id != game_id);
    state.save_installs()
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::processes::testing::{helper_in, sleeper};

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    fn program(exe: &str, workdir: Option<&str>) -> Program {
        Program { exe: exe.into(), args: vec!["-w".into()], workdir: workdir.map(Into::into) }
    }

    fn entry(more: serde_json::Value) -> CatalogEntry {
        let mut entry = serde_json::json!({
            "game": {"id": "s", "name": "S", "tagline": "", "description": "", "status": "available",
                     "version": "v1", "sizeBytes": 1, "tags": [], "palette": ["#000", "#fff"],
                     "achievements": [], "releaseNotes": []},
            "asset_url": null, "pack": null,
        });
        entry.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(entry).unwrap()
    }

    /// A download with these files, its checksum and a place to unpack it.
    struct Download {
        _dir: tempfile::TempDir,
        part: PathBuf,
        staging: PathBuf,
        sha256: String,
    }

    fn zipped(files: &[&str]) -> Download {
        let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        for file in files {
            zip.start_file(*file, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(file.as_bytes()).unwrap();
        }
        plain(&zip.finish().unwrap().into_inner())
    }

    fn plain(bytes: &[u8]) -> Download {
        let dir = tempfile::tempdir().unwrap();
        let (part, staging) = (dir.path().join("s-v1.part"), dir.path().join(".staging-s"));
        std::fs::write(&part, bytes).unwrap();
        let sha256 = hash_file::<Sha256>(&part).unwrap();
        Download { _dir: dir, part, staging, sha256 }
    }

    impl Download {
        fn prepare(&self, entry: &CatalogEntry) -> Result<Unpacked, String> {
            prepare_files(&self.part, &self.staging, entry).map_err(|error| error.0)
        }
    }

    #[test]
    fn checksums_are_plain_sha256() {
        assert_eq!(plain(b"abc").sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn finds_the_upper_of_two_equal_names() {
        // Unreal: a small starter on top, the game of the same name further down.
        assert_eq!(find_file(&names(&["S/Binaries/Win64/S.exe", "S.exe"]), "S.exe"), Some("S.exe"));
        assert_eq!(find_file(&names(&["T/S/Binaries/Win64/S.exe", "T/S.exe"]), "s.EXE"), Some("T/S.exe"));
        assert_eq!(find_file(&names(&["T/bin/S.exe"]), r"bin\S.exe"), Some("T/bin/S.exe"));
        assert_eq!(find_file(&names(&["AltS.exe"]), "S.exe"), None);
    }

    #[test]
    fn workdir_follows_a_top_folder() {
        let files = names(&["T/bin/S.exe", "T/daten/x"]);
        assert_eq!(resolve_program(&files, &program("bin/S.exe", Some("daten"))).unwrap(), program("T/bin/S.exe", Some("T/daten")));
        assert_eq!(resolve_program(&files, &program("bin/S.exe", Some("."))).unwrap(), program("T/bin/S.exe", Some("T")));
        assert_eq!(resolve_program(&files, &program("bin/S.exe", None)).unwrap(), program("T/bin/S.exe", None));
    }

    #[test]
    fn only_programs_inside_the_folder_can_start() {
        let files = names(&["S.exe", "S.bat"]);
        assert!(resolve_program(&files, &program("../S.exe", None)).is_err());
        assert!(resolve_program(&files, &program("S.exe", Some("../.."))).is_err());
        assert!(resolve_program(&files, &program("S.bat", None)).is_err());
    }

    #[test]
    fn unpacks_a_game_of_any_engine() {
        let download = zipped(&["T/S.exe", "T/S_Data/level0"]);
        let entry = entry(serde_json::json!({"program": program("S.exe", Some("leer")), "sha256": download.sha256}));
        assert_eq!(download.prepare(&entry), Ok(Unpacked::Program(program("T/S.exe", Some("T/leer")))));
        assert_eq!(std::fs::read(download.staging.join("T/S_Data/level0")).unwrap(), b"T/S_Data/level0");
        assert!(download.staging.join("T/leer").is_dir(), "a working folder is there even when the zip has none");
    }

    #[test]
    fn a_bare_program_gets_its_name() {
        let download = plain(b"MZ programm");
        let entry = entry(serde_json::json!({"program": {"exe": "nestclick.exe"}, "sha256": download.sha256, "single_exe": true}));
        assert!(matches!(download.prepare(&entry), Ok(Unpacked::Program(program)) if program.exe == "nestclick.exe"));
        assert_eq!(std::fs::read(download.staging.join("nestclick.exe")).unwrap(), b"MZ programm");
    }

    #[test]
    fn pack_without_checksum_is_fine() {
        let named = entry(serde_json::json!({"pack": "a.pck"}));
        assert_eq!(zipped(&["x/b.pck", "x/a.pck"]).prepare(&named), Ok(Unpacked::Pack("x/a.pck".into())));
        let unnamed = entry(serde_json::json!({}));
        assert_eq!(zipped(&["x/b.pck", "x/a.pck"]).prepare(&unnamed), Ok(Unpacked::Pack("x/b.pck".into())));
        assert_eq!(zipped(&["x"]).prepare(&unnamed), Err("Im Download fehlt die Spieldatei (.pck).".into()));
    }

    #[test]
    fn program_without_checksum_is_refused() {
        let error = zipped(&["S.exe"]).prepare(&entry(serde_json::json!({"program": {"exe": "S.exe"}})));
        assert_eq!(error, Err("Für diesen Download gibt es keine Prüfsumme. Er wird deshalb nicht installiert.".into()));
    }

    #[test]
    fn wrong_checksum_deletes_the_download() {
        for more in [serde_json::json!({"program": {"exe": "S.exe"}}), serde_json::json!({"pack": "a.pck"})] {
            let download = zipped(&["S.exe", "a.pck"]);
            let mut entry = entry(more);
            entry.sha256 = Some("0".repeat(64));
            let error = download.prepare(&entry);
            assert_eq!(error, Err("Der Download ist beschädigt (Prüfsumme falsch). Bitte erneut versuchen.".into()));
            assert!(!download.part.exists(), "the next try loads it again");
            assert!(!download.staging.exists());
        }
    }

    #[test]
    fn missing_exe_is_named() {
        let download = zipped(&["Anders.exe"]);
        let entry = entry(serde_json::json!({"program": {"exe": "S.exe"}, "sha256": download.sha256}));
        assert_eq!(download.prepare(&entry), Err("Im Download fehlt die Startdatei (S.exe).".into()));
    }

    /// The entry for games.json as the design has it, against the real release. NestClick is
    /// only put in its place, not started.
    #[tokio::test]
    #[ignore = "lädt NestClick von GitHub"]
    async fn nestclick_installs_from_github() {
        let list = serde_json::json!({"games": [], "software": [{
            "id": "nestclick",
            "name": "NestClick",
            "repo": "GameNestStudio/nestclick",
            "exe": "nestclick.exe",
            "tagline": "Klicks und Tasten, die sich von allein drücken.",
            "description": "Auto-Klicker, Makro-Rekorder, Bilderkennung, Skripte und Anti-AFK in einer App. Du nimmst einmal auf, was du ständig wiederholst, und NestClick macht es für dich.",
            "tags": ["Quelloffen", "Deutsch und Englisch"],
            "palette": ["#d81f2f", "#ff918b"],
        }]});
        let mut server = mockito::Server::new_async().await;
        server.mock("GET", "/games.json").with_body(list.to_string()).create_async().await;
        let http = reqwest::Client::builder().user_agent("GameNestStudioLauncher/test").build().unwrap();
        let url = format!("{}/games.json", server.url());
        let entries = crate::catalog::fetch(&http, &url, "https://api.github.com", &[]).await.unwrap();
        let [entry] = entries.as_slice() else { panic!("one entry, not {}", entries.len()) };
        assert_eq!(entry.game.status, "available");

        let root = tempfile::tempdir().unwrap();
        let paths = Paths::at(root.path().to_path_buf());
        std::fs::create_dir_all(paths.downloads()).unwrap();
        let part = part_path(&paths, entry);
        let url = entry.asset_url.as_deref().unwrap();
        download(&http, url, &part, &AtomicU8::new(RUN), |_, _, _| {}).await.unwrap();
        let items = paths.items(Kind::Software);
        let start = prepare_files(&part, &items.join(".staging-nestclick"), entry).unwrap();
        assert_eq!(start, Unpacked::Program(Program { exe: "nestclick.exe".into(), args: Vec::new(), workdir: None }));
        let target = paths.item_dir(Kind::Software, "nestclick");
        swap(&items.join(".staging-nestclick"), &target, &items.join(".old-nestclick")).unwrap();

        let file = std::fs::read(target.join("nestclick.exe")).unwrap();
        assert_eq!(&file[..2], b"MZ");
        assert_eq!(file.len() as u64, entry.game.size_bytes);
    }

    #[test]
    fn swap_replaces_the_old_game() {
        let root = tempfile::tempdir().unwrap();
        let [staging, target, old] = [".staging-s", "s", ".old-s"].map(|name| root.path().join(name));
        for _ in 0..2 {
            std::fs::create_dir_all(&staging).unwrap();
            std::fs::write(staging.join("neu.txt"), "").unwrap();
            swap(&staging, &target, &old).unwrap();
            assert!(target.join("neu.txt").exists());
            assert!(!old.exists() && !staging.exists());
        }
    }

    /// A virus scanner holds a file open: Windows then refuses to rename the folder around it.
    /// (A running program alone does not stop that; `refuse_while_open` looks for those.)
    #[test]
    fn failed_swap_keeps_the_old_game() {
        let root = tempfile::tempdir().unwrap();
        let [staging, target, old] = [".staging-s", "s", ".old-s"].map(|name| root.path().join(name));
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(staging.join("neu.txt"), "").unwrap();
        std::fs::write(target.join("alt.txt"), "").unwrap();

        for held in [staging.join("neu.txt"), target.join("alt.txt")] {
            let file = File::open(&held).unwrap();
            assert!(swap(&staging, &target, &old).is_err(), "{held:?}");
            assert!(target.join("alt.txt").exists(), "{held:?}");
            drop(file);
        }
        swap(&staging, &target, &old).unwrap();
        assert!(target.join("neu.txt").exists());
        assert!(!target.join("alt.txt").exists());
    }

    #[test]
    fn open_software_is_named_before_an_update() {
        let dir = tempfile::tempdir().unwrap();
        assert!(ensure_closed(dir.path(), Kind::Software, "NestClick").is_ok());
        let mut open = sleeper(&helper_in(dir.path(), "nestclick.exe"), 10_000).spawn().unwrap();
        let software = ensure_closed(dir.path(), Kind::Software, "NestClick").unwrap_err().0;
        let game = ensure_closed(dir.path(), Kind::Game, "Spiel").unwrap_err().0;
        open.kill().unwrap();
        open.wait().unwrap();
        assert_eq!(software, "Beende zuerst NestClick. Läuft es im Hintergrund, findest du es unten rechts neben der Uhr.");
        assert_eq!(game, "Beende zuerst das Spiel.");
    }
}
