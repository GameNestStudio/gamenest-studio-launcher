// Thin bridges from the update decisions (flow.rs) to Tauri: the update plugin, the windows,
// the account. Not unit-tested; the trial run over the test channel checks them.

use std::future::Future;
use std::path::PathBuf;

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_updater::{Update, UpdaterExt};

use super::flow::{AttemptStore, Checker, InstallAttempt, ManualUi, PendingUpdate, StartupUi, UpdateProgress};
use crate::state::AppState;

/// The last installer run as a small JSON file in the launcher's local data folder.
/// Without a readable folder or file it acts as if nothing was tried: the update goes ahead.
pub struct FileAttempts(Option<PathBuf>);

impl FileAttempts {
    pub fn new(app: &AppHandle) -> Self {
        Self(app.path().app_local_data_dir().ok().map(|dir| dir.join("update-attempt.json")))
    }
}

impl AttemptStore for FileAttempts {
    fn load(&self) -> Option<InstallAttempt> {
        let bytes = std::fs::read(self.0.as_ref()?).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    fn save(&self, attempt: &InstallAttempt) {
        let Some(path) = &self.0 else { return };
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(path, serde_json::to_vec(attempt).unwrap_or_default()));
        if let Err(error) = written {
            eprintln!("update attempt not saved: {error}");
        }
    }
}

pub const UPDATE_WINDOW: &str = "update";
pub const UPDATE_PROGRESS_EVENT: &str = "update-progress";

pub struct TauriChecker(pub AppHandle);

impl Checker for TauriChecker {
    type Pending = TauriPending;

    fn check(&self) -> impl Future<Output = Result<Option<TauriPending>, String>> + Send {
        let app = self.0.clone();
        async move {
            // No `.timeout()` here: the plugin would apply it to the whole download as well.
            // `run_startup` limits the check itself.
            let updater = app.updater().map_err(|e| e.to_string())?;
            let update = updater.check().await.map_err(|e| e.to_string())?;
            Ok(update.map(TauriPending))
        }
    }
}

pub struct TauriPending(Update);

impl PendingUpdate for TauriPending {
    fn version(&self) -> String {
        self.0.version.clone()
    }

    fn download(
        &self,
        mut on_chunk: Box<dyn FnMut(u64, Option<u64>) + Send>,
    ) -> impl Future<Output = Result<Vec<u8>, String>> + Send {
        async move {
            self.0
                .download(move |len, total| on_chunk(len as u64, total), || {})
                .await
                .map_err(|e| e.to_string())
        }
    }

    fn install(&self, bytes: Vec<u8>) -> Result<(), String> {
        self.0.install(bytes).map_err(|e| e.to_string())
    }
}

pub struct TauriUi(pub AppHandle);

impl StartupUi for TauriUi {
    fn show_update_window(&self) {
        // Hidden until its page has painted the first frame (src/update/main.ts).
        let built = WebviewWindowBuilder::new(&self.0, UPDATE_WINDOW, WebviewUrl::App("update.html".into()))
            .title("GameNest Studio wird aktualisiert")
            .inner_size(420.0, 150.0)
            .resizable(false)
            .maximizable(false)
            .decorations(false)
            .center()
            .visible(false)
            .build();
        if let Err(error) = built {
            eprintln!("update window: {error}");
        }
    }

    fn progress(&self, progress: &UpdateProgress) {
        let _ = self.0.emit_to(UPDATE_WINDOW, UPDATE_PROGRESS_EVENT, progress);
    }

    fn close_update_window(&self) {
        // The player may already have closed it (Alt+F4).
        if let Some(window) = self.0.get_webview_window(UPDATE_WINDOW) {
            let _ = window.destroy();
        }
    }

    fn start_account(&self) {
        self.0.state::<AppState>().account.start(self.0.clone());
    }
}

/// An update by hand uses the same update window as the start.
impl ManualUi for TauriUi {
    fn show_update_window(&self) {
        StartupUi::show_update_window(self);
    }

    fn progress(&self, progress: &UpdateProgress) {
        StartupUi::progress(self, progress);
    }

    fn close_update_window(&self) {
        StartupUi::close_update_window(self);
    }

    fn hide_main(&self) {
        if let Some(window) = self.0.get_webview_window("main") {
            let _ = window.hide();
        }
    }

    fn show_main(&self) {
        if let Some(window) = self.0.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }
}
