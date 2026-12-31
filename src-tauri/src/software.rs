//! Starting software. Unlike a game it runs next to everything else: the launcher stays open,
//! counts no time, hands over no sign-in and may start it again while it runs.
use std::process::Command;

use tauri::State;

use crate::catalog::Kind;
use crate::error::{AppError, AppResult};
use crate::play::{start_error, Prepared};
use crate::state::{AppState, Installation, Start};
use crate::storage::{check_id, Paths};

#[tauri::command]
pub async fn launch_software(state: State<'_, AppState>, game_id: String) -> AppResult<()> {
    check_id(&game_id)?;
    let name = state.name_of(&game_id);
    let mut command = software_command(&state.paths, &state.installs.lock().unwrap(), &game_id, &name)?;
    // Off the main thread: a virus scanner may look at the program for seconds before it starts.
    tauri::async_runtime::spawn_blocking(move || command.spawn().map_err(|error| start_error(&error, &name)))
        .await??;
    Ok(())
}

fn software_command(paths: &Paths, installs: &[Installation], id: &str, name: &str) -> AppResult<Command> {
    let installed = installs.iter().find(|install| install.game_id == id && install.kind == Kind::Software);
    let Some(Start::Program(program)) = installed.map(|install| &install.start) else {
        return Err(AppError::new(format!("{name} ist nicht installiert.")));
    };
    let prepared = Prepared::program(&paths.item_dir(Kind::Software, id), program);
    if !prepared.is_there() {
        return Err(AppError::new(format!(
            "Die Programmdatei fehlt. Vielleicht hat dein Virenschutz sie entfernt. Installiere {name} neu."
        )));
    }
    Ok(prepared.command())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Program;

    fn install(kind: Kind) -> Installation {
        Installation {
            game_id: "nestclick".into(),
            version: "v0.6.0".into(),
            installed_at: "2026-12-28T10:00:00Z".into(),
            kind,
            start: Start::Program(Program { exe: "nestclick.exe".into(), args: Vec::new(), workdir: None }),
        }
    }

    /// A launcher folder with an empty nestclick.exe in it.
    fn launcher() -> (tempfile::TempDir, Paths) {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("software").join("nestclick");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("nestclick.exe"), "").unwrap();
        let paths = Paths::at(root.path().to_path_buf());
        (root, paths)
    }

    #[test]
    fn software_starts_in_its_folder_without_the_sign_in() {
        let (root, paths) = launcher();
        let command = software_command(&paths, &[install(Kind::Software)], "nestclick", "NestClick").unwrap();
        let dir = root.path().join("software").join("nestclick");
        assert_eq!(command.get_program(), dir.join("nestclick.exe").as_os_str());
        assert_eq!(command.get_current_dir(), Some(dir.as_path()));
        assert_eq!(command.get_envs().count(), 0);
    }

    #[test]
    fn only_installed_software_starts_here() {
        let (_root, paths) = launcher();
        // A game would run without its playtime and without the check for a second start.
        for installs in [vec![install(Kind::Game)], Vec::new()] {
            let error = software_command(&paths, &installs, "nestclick", "NestClick").unwrap_err();
            assert_eq!(error.0, "NestClick ist nicht installiert.");
        }
    }

    #[test]
    fn missing_file_names_the_virus_scanner() {
        let (root, paths) = launcher();
        std::fs::remove_file(root.path().join("software").join("nestclick").join("nestclick.exe")).unwrap();
        let error = software_command(&paths, &[install(Kind::Software)], "nestclick", "NestClick").unwrap_err();
        assert_eq!(
            error.0,
            "Die Programmdatei fehlt. Vielleicht hat dein Virenschutz sie entfernt. Installiere NestClick neu."
        );
    }
}
