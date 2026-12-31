//! Starting a game: run its program, or the signed Godot program with the game's pack, hide the
//! launcher while playing, and count the playtime when the game closes.
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::account::service::SIGN_IN_FIRST;
use crate::catalog::{Kind, Program};
use crate::error::{AppError, AppResult};
use crate::processes::{running_in, stop_all_in};
use crate::runtime::runtime_exe;
use crate::state::{AppState, Installation, LibraryEntry, Start};
use crate::storage::{check_id, Paths};

/// How long the launcher waits for the real game after the program it started has ended.
const HANDOVER: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(500);

pub struct RunningGame {
    pub game_id: String,
    /// When it began by the clock; the playtime is measured by the session.
    started_utc: DateTime<Utc>,
    session: Session,
}

/// One run of a game: the program the launcher started and those from its folder that take over.
#[derive(Clone)]
struct Session {
    started: Instant,
    child: Arc<Mutex<Child>>,
    /// The game's folder; `None` for Godot packs, which run in the one Godot program.
    folder: Option<PathBuf>,
    /// The player ended it: nothing takes over any more.
    stopping: Arc<AtomicBool>,
}

impl Session {
    fn start(prepared: &Prepared, env: Vec<(&'static str, String)>) -> io::Result<Self> {
        let child = prepared.command().envs(env).spawn()?;
        Ok(Self {
            started: Instant::now(),
            child: Arc::new(Mutex::new(child)),
            folder: prepared.folder.clone(),
            stopping: Arc::default(),
        })
    }

    /// Blocks until the game has ended and returns how long it ran.
    fn wait(&self, handover: Duration, poll: Duration) -> Duration {
        wait_for_end(
            self.started,
            || matches!(self.child.lock().unwrap().try_wait(), Ok(None)),
            || self.folder.as_deref().is_some_and(|folder| !running_in(folder).is_empty()),
            || match self.folder {
                Some(_) if !self.stopping.load(Ordering::Acquire) => handover,
                _ => Duration::ZERO,
            },
            poll,
        )
    }

    /// Ends every program of the game.
    fn stop(&self) -> io::Result<()> {
        self.stopping.store(true, Ordering::Release);
        match &self.folder {
            Some(folder) => stop_all_in(folder),
            None => self.child.lock().unwrap().kill(),
        }
    }
}

/// Returns the time from `started` until nothing of the game ran any more. When it looks over,
/// another program gets `handover` to take over; that wait does not count.
fn wait_for_end(
    started: Instant,
    mut child_alive: impl FnMut() -> bool,
    mut others_alive: impl FnMut() -> bool,
    handover: impl Fn() -> Duration,
    poll: Duration,
) -> Duration {
    let mut ended: Option<Instant> = None;
    loop {
        std::thread::sleep(poll);
        if child_alive() || others_alive() {
            ended = None;
            continue;
        }
        let since = *ended.get_or_insert_with(Instant::now);
        if since.elapsed() >= handover() {
            return since - started;
        }
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RunningInfo {
    game_id: String,
    started_at: String,
    elapsed_seconds: f64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct GameExited {
    game_id: String,
    seconds: f64,
    entry: Option<LibraryEntry>,
}

#[tauri::command]
pub fn running_game(state: State<'_, AppState>) -> Option<RunningInfo> {
    state.running.lock().unwrap().as_ref().map(info)
}

/// One start at a time. A start takes the slot before its first check and keeps it until the
/// game runs (from then on `AppState::running` says so) or the start fails; dropping the
/// [`LaunchReservation`] gives it back, on every early return too. Without it, a double click
/// while the token is fetched would start the game twice.
#[derive(Default)]
pub struct LaunchSlot(AtomicBool);

impl LaunchSlot {
    /// The slot, or `None` while another start holds it.
    pub fn try_reserve(&self) -> Option<LaunchReservation<'_>> {
        self.0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| LaunchReservation(&self.0))
    }
}

/// A taken [`LaunchSlot`]; free again when dropped.
pub struct LaunchReservation<'a>(&'a AtomicBool);

impl Drop for LaunchReservation<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// What a start needs, found without the network.
#[derive(Debug)]
pub struct Prepared {
    exe: PathBuf,
    args: Vec<OsString>,
    workdir: PathBuf,
    folder: Option<PathBuf>,
}

impl Prepared {
    /// A program in `dir`, the folder of its game or software.
    pub fn program(dir: &Path, program: &Program) -> Self {
        // The list writes paths with "/"; not every program copes with that in its own path.
        let native = |path: &str| dir.join(Path::new(path).components().collect::<PathBuf>());
        let exe = native(&program.exe);
        let workdir = match &program.workdir {
            Some(workdir) => native(workdir),
            None => exe.parent().unwrap_or(dir).to_path_buf(),
        };
        Self { exe, args: program.args.iter().map(Into::into).collect(), workdir, folder: Some(dir.to_path_buf()) }
    }

    pub fn is_there(&self) -> bool {
        self.exe.is_file()
    }

    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.exe);
        command.args(&self.args).current_dir(&self.workdir);
        command
    }
}

/// Finds the files of an installed game and makes sure it does not run yet: the launcher may
/// have been closed and opened again while it did.
fn plan_start(paths: &Paths, install: &Installation) -> AppResult<Prepared> {
    let dir = paths.item_dir(install.kind, &install.game_id);
    let missing = || AppError::new("Spieldateien fehlen. Installiere das Spiel neu.");
    match &install.start {
        Start::Godot { pack_file, runtime } => {
            let pack = dir.join(pack_file);
            let exe = runtime_exe(paths, runtime);
            if !pack.is_file() || !exe.is_file() {
                return Err(missing());
            }
            Ok(Prepared { exe, args: vec!["--main-pack".into(), pack.into()], workdir: dir, folder: None })
        }
        Start::Program(program) => {
            let prepared = Prepared::program(&dir, program);
            if !prepared.is_there() {
                return Err(missing());
            }
            if !running_in(&dir).is_empty() {
                return Err(AppError::new("Das Spiel läuft schon."));
            }
            Ok(prepared)
        }
    }
}

/// Why Windows did not start `name`.
pub fn start_error(error: &io::Error, name: &str) -> AppError {
    const ELEVATION_REQUIRED: i32 = 740;
    const BLOCKED_BY_POLICY: i32 = 4551;
    const VIRUS_INFECTED: i32 = 225;
    const VIRUS_DELETED: i32 = 226;
    AppError::new(match error.raw_os_error() {
        Some(ELEVATION_REQUIRED) => format!("{name} verlangt Administratorrechte und lässt sich so nicht starten."),
        Some(BLOCKED_BY_POLICY) => format!("Windows hat {name} blockiert (Smart App Control)."),
        Some(VIRUS_INFECTED | VIRUS_DELETED) => format!("Dein Virenschutz hat {name} blockiert."),
        _ => format!("{name} ließ sich nicht starten: {error}"),
    })
}

/// The checks that need no network: nothing running, signed in, in the library, installed, files
/// there.
fn prepare(state: &AppState, game_id: &str) -> AppResult<Prepared> {
    if state.running.lock().unwrap().is_some() {
        return Err(AppError::new("Es läuft schon ein Spiel."));
    }
    if !state.account.status().signed_in {
        return Err(AppError::new(SIGN_IN_FIRST));
    }
    if !state.account.library().iter().any(|entry| entry.game_id == game_id) {
        return Err(AppError::new("Das Spiel ist nicht in deiner Bibliothek."));
    }
    let install = state
        .installs
        .lock()
        .unwrap()
        .iter()
        .find(|install| install.game_id == game_id && install.kind == Kind::Game)
        .cloned()
        .ok_or_else(|| AppError::new("Das Spiel ist nicht installiert."))?;
    plan_start(&state.paths, &install)
}

#[tauri::command]
pub async fn launch_game(app: AppHandle, state: State<'_, AppState>, game_id: String) -> AppResult<RunningInfo> {
    check_id(&game_id)?;
    // Taken before the checks, so a second start cannot pass them before this one sets `running`.
    let slot = state.launch.try_reserve().ok_or_else(|| AppError::new("Das Spiel wird gerade gestartet."))?;
    // Every refusal that needs no network comes first, so it is quick even offline.
    let mut prepared = prepare(&state, &game_id)?;
    // The sign-in for games that want it. No lock is held across the await; a failing token
    // request never stops the game, it just starts without the token.
    let wants_account = state
        .catalog
        .lock()
        .unwrap()
        .entries
        .iter()
        .any(|entry| entry.game.id == game_id && entry.game.account);
    let access = if wants_account {
        let access = state.account.access_token().await;
        // The token can take seconds: a sign-out or an uninstall meanwhile still stops the start.
        prepared = prepare(&state, &game_id)?;
        access
    } else {
        None
    };
    let identity = state.account.identity();
    let session = Session::start(&prepared, game_env(wants_account, access, identity))
        .map_err(|error| start_error(&error, &state.name_of(&game_id)))?;

    let running = RunningGame { game_id: game_id.clone(), started_utc: Utc::now(), session: session.clone() };
    let result = info(&running);
    *state.running.lock().unwrap() = Some(running);
    // Only now: from here on `running` refuses a second start.
    drop(slot);

    if state.settings.lock().unwrap().minimize_on_play {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.minimize();
        }
    }
    std::thread::spawn(move || watch(app, game_id, session));
    Ok(result)
}

/// The sign-in a game with `"account": true` gets as environment variables. The account id from
/// the access token wins over the locally stored one; the local name goes along only when it
/// belongs to that id, else (and when it is unknown) the name is an empty text.
pub fn game_env(
    wants_account: bool,
    access: Option<(String, String)>,
    identity: Option<(String, Option<String>)>,
) -> Vec<(&'static str, String)> {
    let mut env = Vec::new();
    if !wants_account {
        return env;
    }
    let (token, user_id) = match access {
        Some((token, user_id)) => (Some(token), Some(user_id)),
        None => (None, None),
    };
    let (local_id, name) = match identity {
        Some((local_id, name)) => (Some(local_id), name),
        None => (None, None),
    };
    if let Some(token) = token {
        env.push(("GAMENEST_ACCESS_TOKEN", token));
    }
    if let Some(user_id) = user_id.or(local_id.clone()) {
        // Never one account's id with another account's name.
        let name = if local_id.as_deref() == Some(user_id.as_str()) { name } else { None };
        env.push(("GAMENEST_USER_ID", user_id));
        env.push(("GAMENEST_USERNAME", name.unwrap_or_default()));
    }
    env
}

#[tauri::command]
pub async fn stop_game(state: State<'_, AppState>) -> AppResult<()> {
    let session = state.running.lock().unwrap().as_ref().map(|running| running.session.clone());
    let Some(session) = session else { return Ok(()) };
    // Off the main thread and without the lock: several programs can take a moment to end.
    tauri::async_runtime::spawn_blocking(move || session.stop())
        .await?
        .map_err(|e| AppError::new(format!("Spiel ließ sich nicht beenden: {e}")))
}

/// Waits for the game to close, then books the playtime and brings the launcher back.
fn watch(app: AppHandle, game_id: String, session: Session) {
    let played = session.wait(HANDOVER, POLL);

    let state = app.state::<AppState>();
    let finished = state.running.lock().unwrap().take();
    // The session ends at its start plus the measured time, not at the clock time now: a clock
    // change while playing must not change the playtime.
    let (seconds, entry) = match finished {
        Some(running) => {
            (played.as_secs_f64(), state.account.record_play(&game_id, running.started_utc, played))
        }
        None => (0.0, None),
    };
    let _ = app.emit("game-exited", GameExited { game_id, seconds, entry });

    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn info(running: &RunningGame) -> RunningInfo {
    RunningInfo {
        game_id: running.game_id.clone(),
        started_at: running.started_utc.to_rfc3339_opts(SecondsFormat::Secs, true),
        elapsed_seconds: running.session.started.elapsed().as_secs_f64(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processes::testing::{helper_in, sleeper, starter, WRITE_USER};

    fn install(start: Start) -> Installation {
        Installation {
            game_id: "spiel".into(),
            version: "v1".into(),
            installed_at: "2026-12-28T10:00:00Z".into(),
            kind: Kind::Game,
            start,
        }
    }

    fn program(exe: &str, workdir: Option<&str>) -> Start {
        Start::Program(Program { exe: exe.into(), args: vec!["-windowed".into()], workdir: workdir.map(Into::into) })
    }

    /// A launcher folder in which "spiel" has these files.
    fn launcher_with(files: &[&str]) -> (tempfile::TempDir, Paths, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::at(root.path().to_path_buf());
        let dir = paths.item_dir(Kind::Game, "spiel");
        for file in files {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.join(file), "").unwrap();
        }
        (root, paths, dir)
    }

    /// A session around a program that is started by the test itself.
    fn session(mut command: Command, folder: &Path) -> Session {
        Session {
            started: Instant::now(),
            child: Arc::new(Mutex::new(command.spawn().unwrap())),
            folder: Some(folder.to_path_buf()),
            stopping: Arc::default(),
        }
    }

    #[test]
    fn godot_games_start_as_before() {
        let (_root, paths, dir) = launcher_with(&["a.pck"]);
        let godot = runtime_exe(&paths, "4.7");
        std::fs::create_dir_all(godot.parent().unwrap()).unwrap();
        std::fs::write(&godot, "").unwrap();
        let start = Start::Godot { pack_file: "a.pck".into(), runtime: "4.7".into() };
        let prepared = plan_start(&paths, &install(start)).unwrap();
        assert_eq!(prepared.exe, godot);
        assert_eq!(prepared.args, [OsString::from("--main-pack"), dir.join("a.pck").into_os_string()]);
        assert_eq!(prepared.workdir, dir);
        assert!(prepared.folder.is_none());
    }

    #[test]
    fn programs_start_with_args_in_their_folder() {
        let (_root, paths, dir) = launcher_with(&["T/bin/S.exe", "T/daten/x"]);
        let prepared = plan_start(&paths, &install(program("T/bin/S.exe", None))).unwrap();
        assert_eq!(prepared.exe.as_os_str(), dir.join("T").join("bin").join("S.exe").as_os_str());
        assert_eq!(prepared.args, ["-windowed"]);
        assert_eq!(prepared.workdir, dir.join("T").join("bin"));
        assert_eq!(prepared.folder, Some(dir.clone()));

        let prepared = plan_start(&paths, &install(program("T/bin/S.exe", Some("T/daten")))).unwrap();
        assert_eq!(prepared.workdir.as_os_str(), dir.join("T").join("daten").as_os_str());
    }

    #[test]
    fn missing_files_are_refused() {
        let (_root, paths, _dir) = launcher_with(&["a.pck"]);
        let godot = Start::Godot { pack_file: "a.pck".into(), runtime: "4.7".into() };
        for start in [program("S.exe", None), godot] {
            let error = plan_start(&paths, &install(start)).unwrap_err();
            assert_eq!(error.0, "Spieldateien fehlen. Installiere das Spiel neu.");
        }
    }

    #[test]
    fn a_program_already_running_is_not_started_again() {
        let (_root, paths, dir) = launcher_with(&[]);
        let mut open = sleeper(&helper_in(&dir, "S.exe"), 10_000).spawn().unwrap();
        let refused = plan_start(&paths, &install(program("S.exe", None)));
        open.kill().unwrap();
        open.wait().unwrap();
        assert_eq!(refused.unwrap_err().0, "Das Spiel läuft schon.");
        assert!(plan_start(&paths, &install(program("S.exe", None))).is_ok());
    }

    #[test]
    fn playtime_goes_on_after_a_starter() {
        let dir = tempfile::tempdir().unwrap();
        let real = helper_in(dir.path(), "Spiel/Binaries/Win64/Spiel.exe");
        let run = session(starter(&helper_in(dir.path(), "Spiel.exe"), &real, 1_500), dir.path());
        assert!(run.child.lock().unwrap().wait().unwrap().success());
        // Measured, not assumed: a virus scanner can hold up the start of a fresh program.
        let starter_ended = run.started.elapsed();
        let handover = Duration::from_secs(1);
        let played = run.wait(handover, Duration::from_millis(50));
        let whole = run.started.elapsed();
        assert!(played >= starter_ended + Duration::from_secs(1), "the real game counts: {starter_ended:?}, {played:?}");
        assert!(whole - played >= handover, "the wait afterwards does not: {played:?}, {whole:?}");
    }

    #[test]
    fn a_takeover_may_take_a_moment() {
        // The starter is gone, for two looks nothing runs, then the game shows up for three.
        let mut looks = [false, false, true, true, true].into_iter();
        let mut seen = 0;
        wait_for_end(
            Instant::now(),
            || false,
            || {
                let alive = looks.next().unwrap_or(false);
                seen += usize::from(alive);
                alive
            },
            || Duration::from_millis(200),
            Duration::from_millis(5),
        );
        assert_eq!(seen, 3);
    }

    #[test]
    fn waiting_for_a_takeover_is_no_playtime() {
        let started = Instant::now();
        let handover = Duration::from_millis(400);
        let played = wait_for_end(started, || false, || false, || handover, Duration::from_millis(5));
        assert!(started.elapsed() >= handover);
        assert!(played < Duration::from_millis(200), "{played:?}");
    }

    #[test]
    fn stop_ends_the_real_game_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let real = helper_in(dir.path(), "Spiel/Binaries/Win64/Spiel.exe");
        let run = session(starter(&helper_in(dir.path(), "Spiel.exe"), &real, 10_000), dir.path());
        let watcher = std::thread::spawn({
            let run = run.clone();
            move || run.wait(Duration::from_secs(60), Duration::from_millis(50))
        });
        run.child.lock().unwrap().wait().unwrap();
        assert_eq!(running_in(dir.path()).len(), 1);

        let stopped = Instant::now();
        run.stop().unwrap();
        watcher.join().unwrap();
        assert!(running_in(dir.path()).is_empty());
        assert!(stopped.elapsed() < Duration::from_secs(1), "{:?}", stopped.elapsed());
    }

    #[test]
    fn start_errors_say_why() {
        for (code, text) in [
            (740, "NestClick verlangt Administratorrechte und lässt sich so nicht starten."),
            (4551, "Windows hat NestClick blockiert (Smart App Control)."),
            (225, "Dein Virenschutz hat NestClick blockiert."),
            (226, "Dein Virenschutz hat NestClick blockiert."),
        ] {
            assert_eq!(start_error(&io::Error::from_raw_os_error(code), "NestClick").0, text);
        }
        let other = start_error(&io::Error::from_raw_os_error(2), "NestClick").0;
        assert!(other.starts_with("NestClick ließ sich nicht starten: "), "{other}");
    }

    /// The sign-in is of use only when it gets past the starter to the real game.
    #[test]
    fn account_environment_reaches_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("user.txt");
        let real = helper_in(dir.path(), "Spiel/Binaries/Win64/Spiel.exe");
        let mut command = starter(&helper_in(dir.path(), "Spiel.exe"), &real, 1);
        command.env(WRITE_USER, &file).envs(game_env(true, access(), identity()));
        session(command, dir.path()).wait(Duration::from_millis(500), Duration::from_millis(50));
        assert_eq!(std::fs::read_to_string(file).unwrap(), "id1");
    }

    fn access() -> Option<(String, String)> {
        Some(("tok".into(), "id1".into()))
    }

    fn identity() -> Option<(String, Option<String>)> {
        Some(("id1".into(), Some("Anna".into())))
    }

    #[test]
    fn game_without_account_gets_nothing() {
        assert!(game_env(false, access(), identity()).is_empty());
    }

    #[test]
    fn account_game_gets_token_id_and_name() {
        assert_eq!(
            game_env(true, access(), identity()),
            vec![
                ("GAMENEST_ACCESS_TOKEN", "tok".to_string()),
                ("GAMENEST_USER_ID", "id1".to_string()),
                ("GAMENEST_USERNAME", "Anna".to_string()),
            ]
        );
    }

    #[test]
    fn unknown_name_is_empty() {
        let env = game_env(true, access(), Some(("id1".into(), None)));
        assert!(env.contains(&("GAMENEST_USERNAME", String::new())));
    }

    #[test]
    fn without_token_only_id_and_name() {
        assert_eq!(
            game_env(true, None, identity()),
            vec![("GAMENEST_USER_ID", "id1".to_string()), ("GAMENEST_USERNAME", "Anna".to_string())]
        );
    }

    #[test]
    fn nothing_known_gives_nothing() {
        assert!(game_env(true, None, None).is_empty());
    }

    #[test]
    fn account_id_from_access_wins() {
        let env = game_env(true, access(), Some(("id2".into(), Some("Bert".into()))));
        assert!(env.contains(&("GAMENEST_USER_ID", "id1".to_string())));
        assert!(!env.iter().any(|(_, value)| value == "id2"));
        // The local name belongs to id2, not to id1: no name rather than the wrong one.
        assert!(env.contains(&("GAMENEST_USERNAME", String::new())));
        assert!(!env.iter().any(|(_, value)| value == "Bert"));
    }

    #[test]
    fn launch_slot_is_held_until_dropped() {
        let slot = LaunchSlot::default();
        let first = slot.try_reserve();
        assert!(first.is_some());
        assert!(slot.try_reserve().is_none(), "a second start waits for the first");
        drop(first);
        let again = slot.try_reserve();
        assert!(again.is_some(), "free again after the first start ended");
        assert!(slot.try_reserve().is_none());
    }

    #[test]
    fn launch_slot_is_freed_on_an_early_return() {
        fn refused(slot: &LaunchSlot) -> Result<(), &'static str> {
            let _reservation = slot.try_reserve().ok_or("busy")?;
            Err("not installed")
        }
        let slot = LaunchSlot::default();
        assert_eq!(refused(&slot), Err("not installed"));
        assert!(slot.try_reserve().is_some(), "the refusal gave the slot back");
    }
}
