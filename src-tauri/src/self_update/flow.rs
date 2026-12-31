// What happens at start: check for a launcher update, install it, or open the launcher.
// Like Steam: an update is installed before the launcher opens. Whatever goes wrong before the
// installer runs, the launcher opens as it is and tries again at the next start. An installer
// that keeps failing (a virus scanner blocks it) is tried twice per version, then once a day,
// so the old launcher still opens in between.
//
// The same check, download and installer also run when the player looks by hand.

use std::future::Future;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::gate::{Gate, Phase};
use super::{DEV_BUILD, UPDATE_DOWNLOADING, UPDATE_GAME_RUNNING, UPDATE_RUNNING};

/// How long the start waits for the download server's answer.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
/// The same for a search by hand: the player is watching and rather waits than hears "not reachable".
pub const MANUAL_CHECK_TIMEOUT: Duration = Duration::from_secs(15);
/// A download that gets no new piece for this long counts as hanging.
pub const STALL_TIMEOUT: Duration = Duration::from_secs(20);
/// Installer runs per version before the launcher stops trying it at every start.
pub const MAX_INSTALL_ATTEMPTS: u32 = 2;
/// After that, one more try per this many seconds (a day).
pub const RETRY_AFTER_SECS: u64 = 24 * 60 * 60;

/// The last installer run, kept across starts. Offered the same version again, the launcher
/// knows that run failed: a successful one would be running that version now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallAttempt {
    pub version: String,
    pub attempts: u32,
    /// Seconds since 1970 of the last run.
    pub last: u64,
}

/// Whether the installer of `version` may run now.
pub fn may_install(last: Option<&InstallAttempt>, version: &str, now: u64) -> bool {
    match last {
        Some(a) if a.version == version && a.attempts >= MAX_INSTALL_ATTEMPTS => {
            // A clock that went backwards counts as "long enough".
            now < a.last || now - a.last >= RETRY_AFTER_SECS
        }
        _ => true,
    }
}

/// The record to keep right before the installer of `version` runs.
pub fn next_attempt(last: Option<&InstallAttempt>, version: &str, now: u64) -> InstallAttempt {
    let attempts = match last {
        Some(a) if a.version == version => a.attempts + 1,
        _ => 1,
    };
    InstallAttempt { version: version.into(), attempts, last: now }
}

/// Where the last installer run is kept. Reading or writing it never stops the start.
pub trait AttemptStore: Send + Sync {
    fn load(&self) -> Option<InstallAttempt>;
    fn save(&self, attempt: &InstallAttempt);
}

/// What the update window shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    /// 0.0 to 1.0, or `None` when the size is unknown (the bar then just moves).
    pub fraction: Option<f64>,
    /// "2,1 von 3,4 MB", or "2,1 MB" without a known size.
    pub label: String,
}

impl UpdateProgress {
    pub fn new(downloaded: u64, total: Option<u64>) -> Self {
        let fraction = match total {
            Some(total) if total > 0 => Some((downloaded as f64 / total as f64).min(1.0)),
            _ => None,
        };
        let label = match total {
            Some(total) => format!("{} von {} MB", megabytes(downloaded), megabytes(total)),
            None => format!("{} MB", megabytes(downloaded)),
        };
        Self { fraction, label }
    }
}

/// Decimal megabytes with at most one decimal and a comma, like `formatBytes` in the UI.
fn megabytes(bytes: u64) -> String {
    let tenths = (bytes as f64 / 100_000.0).round() as u64;
    if tenths % 10 == 0 {
        format!("{}", tenths / 10)
    } else {
        format!("{},{}", tenths / 10, tenths % 10)
    }
}

/// Asks the download server whether there is a newer launcher.
pub trait Checker: Send + Sync {
    type Pending: PendingUpdate;
    fn check(&self) -> impl Future<Output = Result<Option<Self::Pending>, String>> + Send;
}

/// A newer launcher that is ready to be downloaded and installed.
pub trait PendingUpdate: Send + Sync {
    /// The version latest.json announces (bound to the signature, `requireSignedVersion`).
    fn version(&self) -> String;
    /// `on_chunk(chunk_len, content_length)` for every piece. Checks the signature.
    fn download(
        &self,
        on_chunk: Box<dyn FnMut(u64, Option<u64>) + Send>,
    ) -> impl Future<Output = Result<Vec<u8>, String>> + Send;
    /// Starts the installer. On Windows the launcher ends here and the installer restarts it.
    fn install(&self, bytes: Vec<u8>) -> Result<(), String>;
}

/// The windows and the account, as far as the start needs them.
pub trait StartupUi: Send + Sync {
    fn show_update_window(&self);
    fn progress(&self, progress: &UpdateProgress);
    fn close_update_window(&self);
    fn start_account(&self);
}

/// The windows, as far as an update by hand needs them.
pub trait ManualUi: Send + Sync {
    fn show_update_window(&self);
    fn progress(&self, progress: &UpdateProgress);
    fn close_update_window(&self);
    fn hide_main(&self);
    fn show_main(&self);
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Skipped,
    NoUpdate,
    CheckFailed(String),
    /// Its installer already failed `MAX_INSTALL_ATTEMPTS` times, and the last try is under a day old.
    SkippedFailedVersion(String),
    UpdateFailed(String),
    Installing,
}

/// `now`: seconds since 1970, for the installer attempts.
pub async fn run_startup<C: Checker, U: StartupUi, A: AttemptStore>(
    enabled: bool,
    checker: &C,
    ui: &U,
    gate: &Gate,
    attempts: &A,
    now: u64,
) -> Outcome {
    if !enabled {
        return open_launcher(ui, gate, false, Outcome::Skipped);
    }
    let pending = match tokio::time::timeout(CHECK_TIMEOUT, checker.check()).await {
        Ok(Ok(Some(pending))) => pending,
        Ok(Ok(None)) => return open_launcher(ui, gate, false, Outcome::NoUpdate),
        Ok(Err(error)) => return open_launcher(ui, gate, false, Outcome::CheckFailed(error)),
        Err(_) => return open_launcher(ui, gate, false, Outcome::CheckFailed("timeout".into())),
    };

    let version = pending.version();
    let last = attempts.load();
    if !may_install(last.as_ref(), &version, now) {
        return open_launcher(ui, gate, false, Outcome::SkippedFailedVersion(version));
    }

    // Updating before the window appears, so a second start already finds the update window.
    gate.set(Phase::Updating);
    ui.show_update_window();
    let installed = download_watched(&pending, |progress| ui.progress(progress)).await.and_then(|bytes| {
        // Kept before the installer runs: on Windows the launcher ends inside `install`.
        attempts.save(&next_attempt(last.as_ref(), &version, now));
        pending.install(bytes)
    });
    match installed {
        Ok(()) => Outcome::Installing,
        Err(error) => open_launcher(ui, gate, true, Outcome::UpdateFailed(error)),
    }
}

/// The account sync starts before the gate opens and never while an update installs, so an
/// update never cuts off a transfer.
fn open_launcher<U: StartupUi>(ui: &U, gate: &Gate, update_window: bool, outcome: Outcome) -> Outcome {
    if update_window {
        ui.close_update_window();
    }
    ui.start_account();
    gate.set(Phase::Open);
    outcome
}

/// A search by hand. `Err` is for the log, except `DEV_BUILD`, which the player reads.
pub async fn check_now<C: Checker>(enabled: bool, checker: &C) -> Result<Option<C::Pending>, String> {
    if !enabled {
        return Err(DEV_BUILD.into());
    }
    tokio::time::timeout(MANUAL_CHECK_TIMEOUT, checker.check()).await.unwrap_or_else(|_| Err("timeout".into()))
}

/// Why the launcher cannot update right now, if it cannot.
pub fn update_blocker(game_running: bool, downloads_running: usize) -> Option<&'static str> {
    if game_running {
        Some(UPDATE_GAME_RUNNING)
    } else if downloads_running > 0 {
        Some(UPDATE_DOWNLOADING)
    } else {
        None
    }
}

/// "Jetzt installieren": like the start, but the launcher is already open, so it hides and comes
/// back if anything fails before the installer runs. The player asked for it, so the limit on
/// failed installers does not apply; the run is counted all the same.
pub async fn install_now<P: PendingUpdate, U: ManualUi, A: AttemptStore>(
    pending: &P,
    ui: &U,
    gate: &Gate,
    attempts: &A,
    now: u64,
) -> Result<(), String> {
    if gate.phase() == Phase::Updating {
        return Err(UPDATE_RUNNING.into());
    }
    gate.set(Phase::Updating);
    ui.hide_main();
    ui.show_update_window();
    let installed = download_watched(pending, |progress| ui.progress(progress)).await.and_then(|bytes| {
        attempts.save(&next_attempt(attempts.load().as_ref(), &pending.version(), now));
        pending.install(bytes)
    });
    if installed.is_err() {
        ui.close_update_window();
        ui.show_main();
        gate.set(Phase::Open);
    }
    installed
}

/// Downloads while watching for a hang; reports progress only when the label changes.
async fn download_watched<P: PendingUpdate>(
    pending: &P,
    mut on_progress: impl FnMut(&UpdateProgress),
) -> Result<Vec<u8>, String> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(u64, Option<u64>)>();
    let download = pending.download(Box::new(move |len, total| {
        let _ = tx.send((len, total));
    }));
    tokio::pin!(download);

    let mut downloaded = 0u64;
    let mut shown: Option<String> = None;
    let mut on_chunk = |len: u64, total: Option<u64>| {
        downloaded += len;
        let progress = UpdateProgress::new(downloaded, total);
        if shown.as_deref() != Some(progress.label.as_str()) {
            on_progress(&progress);
            shown = Some(progress.label);
        }
    };

    let mut deadline = Instant::now() + STALL_TIMEOUT;
    loop {
        tokio::select! {
            biased;
            Some((len, total)) = rx.recv() => {
                on_chunk(len, total);
                deadline = Instant::now() + STALL_TIMEOUT;
            }
            result = &mut download => {
                while let Ok((len, total)) = rx.try_recv() {
                    on_chunk(len, total);
                }
                return result;
            }
            _ = tokio::time::sleep_until(deadline) => return Err("stalled".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::self_update::gate::{Gate, Phase};
    use std::future::Future;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    type Log = Arc<Mutex<Vec<String>>>;

    struct FakeUi {
        gate: Arc<Gate>,
        log: Log,
    }

    impl FakeUi {
        fn push(&self, entry: String) {
            self.log.lock().unwrap().push(entry);
        }
    }

    impl StartupUi for FakeUi {
        fn show_update_window(&self) {
            self.push(format!("show_update_window@{:?}", self.gate.phase()));
        }
        fn progress(&self, progress: &UpdateProgress) {
            self.push(format!("progress {}", progress.label));
        }
        fn close_update_window(&self) {
            self.push("close_update_window".into());
        }
        fn start_account(&self) {
            self.push(format!("start_account@{:?}", self.gate.phase()));
        }
    }

    impl ManualUi for FakeUi {
        fn show_update_window(&self) {
            self.push(format!("show_update_window@{:?}", self.gate.phase()));
        }
        fn progress(&self, progress: &UpdateProgress) {
            self.push(format!("progress {}", progress.label));
        }
        fn close_update_window(&self) {
            self.push("close_update_window".into());
        }
        fn hide_main(&self) {
            self.push(format!("hide_main@{:?}", self.gate.phase()));
        }
        fn show_main(&self) {
            self.push("show_main".into());
        }
    }

    #[derive(Clone)]
    enum DownloadEnd {
        Done,
        Fail(&'static str),
        Hang,
    }

    /// One download: chunks as (seconds to wait first, bytes), then how it ends.
    #[derive(Clone)]
    struct Script {
        chunks: Vec<(u64, u64)>,
        total: Option<u64>,
        end: DownloadEnd,
        install: Result<(), &'static str>,
    }

    struct FakePending {
        script: Script,
        log: Log,
    }

    const VERSION: &str = "0.2.0";
    const NOW: u64 = 1_800_000_000;
    const DAY: u64 = 24 * 60 * 60;

    struct FakeAttempts {
        stored: Mutex<Option<InstallAttempt>>,
        log: Log,
    }

    impl AttemptStore for FakeAttempts {
        fn load(&self) -> Option<InstallAttempt> {
            self.stored.lock().unwrap().clone()
        }
        fn save(&self, attempt: &InstallAttempt) {
            self.log.lock().unwrap().push(format!("save {} #{}", attempt.version, attempt.attempts));
            *self.stored.lock().unwrap() = Some(attempt.clone());
        }
    }

    impl PendingUpdate for FakePending {
        fn version(&self) -> String {
            VERSION.into()
        }

        fn download(
            &self,
            mut on_chunk: Box<dyn FnMut(u64, Option<u64>) + Send>,
        ) -> impl Future<Output = Result<Vec<u8>, String>> + Send {
            let script = self.script.clone();
            async move {
                let mut bytes = 0u64;
                for (wait, len) in script.chunks {
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                    bytes += len;
                    on_chunk(len, script.total);
                }
                match script.end {
                    DownloadEnd::Done => Ok(vec![0u8; bytes as usize]),
                    DownloadEnd::Fail(e) => Err(e.to_string()),
                    DownloadEnd::Hang => std::future::pending().await,
                }
            }
        }

        fn install(&self, bytes: Vec<u8>) -> Result<(), String> {
            self.log.lock().unwrap().push(format!("install {} bytes", bytes.len()));
            self.script.install.map_err(str::to_string)
        }
    }

    #[derive(Clone)]
    enum CheckResult {
        NoUpdate,
        Err(&'static str),
        Hang,
        Update(Script),
    }

    struct FakeChecker {
        result: CheckResult,
        log: Log,
        calls: AtomicUsize,
    }

    impl Checker for FakeChecker {
        type Pending = FakePending;

        fn check(&self) -> impl Future<Output = Result<Option<FakePending>, String>> + Send {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let result = self.result.clone();
            let log = self.log.clone();
            async move {
                match result {
                    CheckResult::NoUpdate => Ok(None),
                    CheckResult::Err(e) => Err(e.to_string()),
                    CheckResult::Hang => std::future::pending().await,
                    CheckResult::Update(script) => Ok(Some(FakePending { script, log })),
                }
            }
        }
    }

    struct Run {
        outcome: Outcome,
        log: Vec<String>,
        phase: Phase,
        checks: usize,
        stored: Option<InstallAttempt>,
    }

    async fn run(enabled: bool, result: CheckResult) -> Run {
        run_with(enabled, result, None).await
    }

    async fn run_with(enabled: bool, result: CheckResult, stored: Option<InstallAttempt>) -> Run {
        let gate = Arc::new(Gate::new());
        let log: Log = Default::default();
        let ui = FakeUi { gate: gate.clone(), log: log.clone() };
        let checker = FakeChecker { result, log: log.clone(), calls: AtomicUsize::new(0) };
        let attempts = FakeAttempts { stored: Mutex::new(stored), log: log.clone() };
        let outcome = run_startup(enabled, &checker, &ui, &gate, &attempts, NOW).await;
        let entries = log.lock().unwrap().clone();
        let stored = attempts.stored.lock().unwrap().clone();
        Run { outcome, log: entries, phase: gate.phase(), checks: checker.calls.load(Ordering::SeqCst), stored }
    }

    fn attempt(version: &str, attempts: u32, last: u64) -> InstallAttempt {
        InstallAttempt { version: version.into(), attempts, last }
    }

    fn update(
        chunks: Vec<(u64, u64)>,
        total: Option<u64>,
        end: DownloadEnd,
        install: Result<(), &'static str>,
    ) -> CheckResult {
        CheckResult::Update(Script { chunks, total, end, install })
    }

    fn progress_entries(log: &[String]) -> Vec<String> {
        log.iter().filter(|e| e.starts_with("progress ")).cloned().collect()
    }

    #[tokio::test]
    async fn disabled_opens_gate_without_checking() {
        let r = run(false, CheckResult::NoUpdate).await;
        assert_eq!(r.outcome, Outcome::Skipped);
        assert_eq!(r.log, ["start_account@Checking"]);
        assert_eq!(r.phase, Phase::Open);
        assert_eq!(r.checks, 0);
    }

    #[tokio::test]
    async fn no_update_starts_account_then_opens_gate() {
        let r = run(true, CheckResult::NoUpdate).await;
        assert_eq!(r.outcome, Outcome::NoUpdate);
        assert_eq!(r.log, ["start_account@Checking"]);
        assert_eq!(r.phase, Phase::Open);
        assert_eq!(r.checks, 1);
    }

    #[tokio::test]
    async fn check_error_falls_back() {
        let r = run(true, CheckResult::Err("offline")).await;
        assert_eq!(r.outcome, Outcome::CheckFailed("offline".into()));
        assert_eq!(r.log, ["start_account@Checking"]);
        assert_eq!(r.phase, Phase::Open);
    }

    #[tokio::test(start_paused = true)]
    async fn check_timeout_falls_back() {
        let start = tokio::time::Instant::now();
        let r = run(true, CheckResult::Hang).await;
        assert_eq!(r.outcome, Outcome::CheckFailed("timeout".into()));
        assert!(start.elapsed() >= CHECK_TIMEOUT);
        assert_eq!(r.log, ["start_account@Checking"]);
        assert_eq!(r.phase, Phase::Open);
    }

    #[tokio::test]
    async fn update_shows_window_and_installs_without_account() {
        let r = run(
            true,
            update(vec![(0, 1_700_000), (0, 1_700_000)], Some(3_400_000), DownloadEnd::Done, Ok(())),
        )
        .await;
        assert_eq!(r.outcome, Outcome::Installing);
        assert_eq!(
            r.log,
            [
                "show_update_window@Updating",
                "progress 1,7 von 3,4 MB",
                "progress 3,4 von 3,4 MB",
                "save 0.2.0 #1",
                "install 3400000 bytes",
            ]
        );
        assert_eq!(r.phase, Phase::Updating);
        assert_eq!(r.stored, Some(attempt(VERSION, 1, NOW)));
    }

    #[test]
    fn may_install_allows_two_attempts_per_version_then_one_a_day() {
        assert!(may_install(None, VERSION, NOW));
        assert!(may_install(Some(&attempt(VERSION, 1, NOW - 60)), VERSION, NOW));
        assert!(!may_install(Some(&attempt(VERSION, 2, NOW - 60)), VERSION, NOW));
        assert!(!may_install(Some(&attempt(VERSION, 5, NOW - DAY + 1)), VERSION, NOW));
        assert!(may_install(Some(&attempt(VERSION, 5, NOW - DAY)), VERSION, NOW));
        // A newer version gets its own tries.
        assert!(may_install(Some(&attempt("0.1.9", 9, NOW - 60)), VERSION, NOW));
        // A clock that went backwards must not lock the update away.
        assert!(may_install(Some(&attempt(VERSION, 2, NOW + 3_600)), VERSION, NOW));
    }

    #[test]
    fn next_attempt_counts_per_version() {
        assert_eq!(next_attempt(None, VERSION, NOW), attempt(VERSION, 1, NOW));
        assert_eq!(next_attempt(Some(&attempt(VERSION, 2, 5)), VERSION, NOW), attempt(VERSION, 3, NOW));
        assert_eq!(next_attempt(Some(&attempt("0.1.9", 4, 5)), VERSION, NOW), attempt(VERSION, 1, NOW));
    }

    #[tokio::test]
    async fn version_whose_installer_failed_twice_opens_the_launcher_without_download() {
        let stored = Some(attempt(VERSION, 2, NOW - 60));
        let r = run_with(true, update(vec![(0, 10)], Some(10), DownloadEnd::Done, Ok(())), stored.clone()).await;
        assert_eq!(r.outcome, Outcome::SkippedFailedVersion(VERSION.into()));
        assert_eq!(r.log, ["start_account@Checking"]);
        assert_eq!(r.phase, Phase::Open);
        assert_eq!(r.stored, stored);
    }

    #[tokio::test]
    async fn failed_download_is_not_counted_as_an_install_attempt() {
        let r = run(true, update(vec![], Some(10), DownloadEnd::Fail("bad signature"), Ok(()))).await;
        assert_eq!(r.outcome, Outcome::UpdateFailed("bad signature".into()));
        assert_eq!(r.stored, None);
    }

    #[tokio::test]
    async fn download_error_closes_window_and_falls_back() {
        let r = run(true, update(vec![], Some(10), DownloadEnd::Fail("bad signature"), Ok(()))).await;
        assert_eq!(r.outcome, Outcome::UpdateFailed("bad signature".into()));
        assert!(r.log.ends_with(&["close_update_window".to_string(), "start_account@Updating".to_string()]));
        assert_eq!(r.phase, Phase::Open);
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_download_falls_back() {
        let start = tokio::time::Instant::now();
        let r = run(true, update(vec![(0, 1_000)], Some(10_000), DownloadEnd::Hang, Ok(()))).await;
        assert_eq!(r.outcome, Outcome::UpdateFailed("stalled".into()));
        assert!(start.elapsed() >= STALL_TIMEOUT);
        assert!(r.log.contains(&"start_account@Updating".to_string()));
        assert_eq!(r.phase, Phase::Open);
    }

    #[tokio::test(start_paused = true)]
    async fn slow_but_moving_download_is_not_stalled() {
        let chunks = vec![(15, 1_000_000), (15, 1_000_000), (15, 1_000_000)];
        let r = run(true, update(chunks, Some(3_000_000), DownloadEnd::Done, Ok(()))).await;
        assert_eq!(r.outcome, Outcome::Installing);
    }

    #[tokio::test]
    async fn install_error_falls_back() {
        let r = run(true, update(vec![(0, 10)], Some(10), DownloadEnd::Done, Err("installer failed"))).await;
        assert_eq!(r.outcome, Outcome::UpdateFailed("installer failed".into()));
        assert!(r.log.ends_with(&["close_update_window".to_string(), "start_account@Updating".to_string()]));
        assert_eq!(r.phase, Phase::Open);
    }

    #[tokio::test]
    async fn progress_only_when_label_changes() {
        let r = run(true, update(vec![(0, 100); 1_000], Some(3_400_000), DownloadEnd::Done, Ok(()))).await;
        assert_eq!(progress_entries(&r.log), ["progress 0 von 3,4 MB", "progress 0,1 von 3,4 MB"]);
    }

    fn checker(result: CheckResult) -> FakeChecker {
        FakeChecker { result, log: Default::default(), calls: AtomicUsize::new(0) }
    }

    #[tokio::test]
    async fn manual_check_in_a_dev_build_says_so() {
        let checker = checker(CheckResult::NoUpdate);
        let error = check_now(false, &checker).await.err().unwrap();
        assert_eq!(error, "Im Entwicklungs-Build sucht der Launcher keine Updates.");
        assert_eq!(checker.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn manual_check_finds_nothing() {
        assert!(check_now(true, &checker(CheckResult::NoUpdate)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn manual_check_finds_an_update() {
        let found = check_now(true, &checker(update(vec![], None, DownloadEnd::Done, Ok(())))).await.unwrap();
        assert_eq!(found.map(|pending| pending.version()), Some(VERSION.to_string()));
    }

    #[tokio::test]
    async fn manual_check_reports_a_failure() {
        let error = check_now(true, &checker(CheckResult::Err("offline"))).await.err().unwrap();
        assert_eq!(error, "offline");
    }

    #[tokio::test(start_paused = true)]
    async fn manual_check_times_out() {
        let start = tokio::time::Instant::now();
        let error = check_now(true, &checker(CheckResult::Hang)).await.err().unwrap();
        assert_eq!(error, "timeout");
        assert!(start.elapsed() >= MANUAL_CHECK_TIMEOUT);
    }

    /// A click on "Jetzt installieren" with the gate in `before`.
    async fn install(before: Phase, result: CheckResult, stored: Option<InstallAttempt>) -> (Result<(), String>, Run) {
        let gate = Arc::new(Gate::new());
        gate.set(before);
        let log: Log = Default::default();
        let ui = FakeUi { gate: gate.clone(), log: log.clone() };
        let CheckResult::Update(script) = result else { panic!("needs an update") };
        let pending = FakePending { script, log: log.clone() };
        let attempts = FakeAttempts { stored: Mutex::new(stored), log: log.clone() };
        let installed = install_now(&pending, &ui, &gate, &attempts, NOW).await;
        let entries = log.lock().unwrap().clone();
        let stored = attempts.stored.lock().unwrap().clone();
        (installed, Run { outcome: Outcome::Skipped, log: entries, phase: gate.phase(), checks: 0, stored })
    }

    #[tokio::test]
    async fn manual_install_runs_like_the_start() {
        let script = update(vec![(0, 1_700_000), (0, 1_700_000)], Some(3_400_000), DownloadEnd::Done, Ok(()));
        let (installed, r) = install(Phase::Open, script, None).await;
        assert_eq!(installed, Ok(()));
        assert_eq!(
            r.log,
            [
                "hide_main@Updating",
                "show_update_window@Updating",
                "progress 1,7 von 3,4 MB",
                "progress 3,4 von 3,4 MB",
                "save 0.2.0 #1",
                "install 3400000 bytes",
            ]
        );
        assert_eq!(r.phase, Phase::Updating);
        assert_eq!(r.stored, Some(attempt(VERSION, 1, NOW)));
    }

    #[tokio::test]
    async fn manual_install_failure_brings_the_launcher_back() {
        let download = update(vec![], Some(10), DownloadEnd::Fail("bad signature"), Ok(()));
        let installer = update(vec![(0, 10)], Some(10), DownloadEnd::Done, Err("installer failed"));
        for (script, error) in [(download, "bad signature"), (installer, "installer failed")] {
            let (installed, r) = install(Phase::Open, script, None).await;
            assert_eq!(installed, Err(error.to_string()));
            assert!(r.log.ends_with(&["close_update_window".to_string(), "show_main".to_string()]));
            assert_eq!(r.phase, Phase::Open);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_manual_install_brings_the_launcher_back() {
        let script = update(vec![(0, 1_000)], Some(10_000), DownloadEnd::Hang, Ok(()));
        let (installed, r) = install(Phase::Open, script, None).await;
        assert_eq!(installed, Err("stalled".to_string()));
        assert!(r.log.ends_with(&["close_update_window".to_string(), "show_main".to_string()]));
        assert_eq!(r.phase, Phase::Open);
    }

    #[tokio::test]
    async fn manual_install_ignores_the_daily_limit() {
        let script = update(vec![(0, 10)], Some(10), DownloadEnd::Done, Ok(()));
        let (installed, r) = install(Phase::Open, script, Some(attempt(VERSION, 2, NOW - 3_600))).await;
        assert_eq!(installed, Ok(()));
        assert!(r.log.contains(&"install 10 bytes".to_string()));
        assert_eq!(r.stored, Some(attempt(VERSION, 3, NOW)));
    }

    #[tokio::test]
    async fn a_second_install_while_updating_is_refused() {
        let script = update(vec![(0, 10)], Some(10), DownloadEnd::Done, Ok(()));
        let (installed, r) = install(Phase::Updating, script, None).await;
        assert_eq!(installed, Err("Das Update läuft schon.".to_string()));
        assert!(r.log.is_empty());
        assert_eq!(r.phase, Phase::Updating);
    }

    #[test]
    fn update_blocker_names_the_reason() {
        let game = "Beende zuerst das laufende Spiel, dann kann sich der Launcher aktualisieren.";
        let download = "Warte, bis der Download fertig ist, dann kann sich der Launcher aktualisieren.";
        assert_eq!(update_blocker(true, 0), Some(game));
        assert_eq!(update_blocker(true, 2), Some(game));
        assert_eq!(update_blocker(false, 1), Some(download));
        assert_eq!(update_blocker(false, 0), None);
    }

    #[test]
    fn progress_without_total_has_no_fraction() {
        let p = UpdateProgress::new(2_100_000, None);
        assert_eq!(p.fraction, None);
        assert_eq!(p.label, "2,1 MB");
    }

    #[test]
    fn progress_label_matches_launcher_style() {
        let full = UpdateProgress::new(3_000_000, Some(3_000_000));
        assert_eq!(full.label, "3 von 3 MB");
        assert_eq!(full.fraction, Some(1.0));
        let empty = UpdateProgress::new(0, Some(0));
        assert_eq!(empty.label, "0 von 0 MB");
        assert_eq!(empty.fraction, None);
    }
}
