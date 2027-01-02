mod account;
#[cfg(test)]
#[path = "../build_support.rs"]
mod build_support;
mod catalog;
mod download;
mod error;
mod icons;
mod install;
mod library;
mod play;
mod processes;
mod quit;
mod runtime;
mod self_update;
mod settings;
mod software;
mod state;
mod storage;

use std::sync::Arc;

use tauri::Manager;

use self_update::gate::{second_start_target, Gate};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // First, so a second start ends before it does anything: it only brings the running
        // launcher to the front. Two launchers would share one account folder and queue.
        // During an update the update window comes to the front, not the hidden main window.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            let target = app
                .try_state::<Arc<Gate>>()
                .map_or(Some("main"), |gate| second_start_target(gate.phase()));
            if let Some(window) = target.and_then(|label| app.get_webview_window(label)) {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                quit::on_close_requested(window, api);
            }
        })
        .setup(|app| {
            app.manage(state::AppState::load(app.handle())?);
            // The update check decides when the main window opens and when the account sync
            // starts (self_update::flow).
            let gate = Arc::new(Gate::new());
            app.manage(gate.clone());
            tauri::async_runtime::spawn(self_update::run(app.handle().clone(), gate));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            account::commands::account_status,
            account::commands::login,
            account::commands::logout,
            account::commands::sync_now,
            account::commands::set_offline_mode,
            account::commands::list_accounts,
            account::commands::switch_account,
            account::commands::forget_account,
            account::commands::open_website,
            account::commands::get_profile,
            account::commands::set_profile_visibility,
            account::commands::set_profile_image,
            account::commands::remove_profile_image,
            account::commands::get_profile_image,
            account::commands::get_friends,
            account::commands::search_players,
            account::commands::friend_action,
            account::commands::games_access,
            account::commands::request_games_access,
            catalog::get_catalog,
            icons::get_item_icon,
            library::get_library,
            library::claim_game,
            install::get_installs,
            install::install_game,
            install::pause_install,
            install::cancel_install,
            install::uninstall_game,
            play::launch_game,
            play::stop_game,
            play::running_game,
            software::launch_software,
            self_update::wait_for_startup,
            self_update::launcher_version,
            self_update::check_launcher_update,
            self_update::install_launcher_update,
            settings::get_settings,
            settings::set_minimize_on_play,
            settings::storage_info,
            settings::open_games_folder,
            quit::quit_launcher,
        ])
        .run(tauri::generate_context!())
        .expect("GameNest Studio konnte nicht gestartet werden");
}
