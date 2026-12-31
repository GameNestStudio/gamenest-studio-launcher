//! Which programs run from a folder. A game counts as running as long as any program from its
//! folder runs: many games start through a small program that hands over to the real one.
use std::io;
use std::path::Path;
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};

/// How often `stop_all_in` looks again, and the pause between two looks (2 seconds in all).
const STOP_TRIES: u32 = 20;
const STOP_PAUSE: Duration = Duration::from_millis(100);

/// Process ids of the programs whose file lies in `dir` or below it.
pub fn running_in(dir: &Path) -> Vec<u32> {
    let Some(dir) = plain_path(dir) else { return Vec::new() };
    all_ids()
        .into_iter()
        .filter(|&id| {
            Process::open(id, PROCESS_QUERY_LIMITED_INFORMATION)
                .and_then(|process| process.image())
                .is_some_and(|image| is_inside(&image, &dir))
        })
        .collect()
}

/// Ends every program that runs from `dir`, also those that start while it works.
pub fn stop_all_in(dir: &Path) -> io::Result<()> {
    let Some(folder) = plain_path(dir) else { return Ok(()) };
    for _ in 0..STOP_TRIES {
        let ids = running_in(dir);
        if ids.is_empty() {
            return Ok(());
        }
        for id in ids {
            // The file is checked again on the very handle that ends the process: Windows gives
            // process ids to new programs, and this must never hit someone else's.
            let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
            if let Some(process) = Process::open(id, access) {
                if process.image().is_some_and(|image| is_inside(&image, &folder)) {
                    process.end();
                }
            }
        }
        std::thread::sleep(STOP_PAUSE);
    }
    Err(io::Error::from(io::ErrorKind::TimedOut))
}

/// `dir` the way Windows names program files: absolute, links resolved, without `\\?\`.
/// `None` when the folder does not exist.
fn plain_path(dir: &Path) -> Option<String> {
    let full = std::fs::canonicalize(dir).ok()?.to_string_lossy().into_owned();
    Some(match full.strip_prefix(r"\\?\") {
        Some(rest) => match rest.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => rest.to_string(),
        },
        None => full,
    })
}

fn is_inside(image: &str, dir: &str) -> bool {
    let folder = format!(r"{}\", dir.trim_end_matches('\\').to_lowercase());
    image.to_lowercase().starts_with(&folder)
}

fn all_ids() -> Vec<u32> {
    let mut ids = vec![0u32; 1024];
    loop {
        let size = (ids.len() * size_of::<u32>()) as u32;
        let mut used = 0u32;
        // SAFETY: the buffer is `size` bytes long and lives across the call.
        if unsafe { K32EnumProcesses(ids.as_mut_ptr(), size, &mut used) } == 0 {
            return Vec::new();
        }
        if used < size {
            ids.truncate(used as usize / size_of::<u32>());
            return ids;
        }
        // A full buffer may have cut some off.
        ids.resize(ids.len() * 2, 0);
    }
}

/// An open process; closed when dropped.
struct Process(HANDLE);

impl Process {
    /// `None` when it is gone or belongs to Windows itself.
    fn open(id: u32, access: u32) -> Option<Self> {
        // SAFETY: plain call; a null handle means failure.
        let handle = unsafe { OpenProcess(access, 0, id) };
        (!handle.is_null()).then_some(Self(handle))
    }

    /// The full path of its program file.
    fn image(&self) -> Option<String> {
        // 32767 is the longest path Windows has.
        let mut buffer = vec![0u16; 32_768];
        let mut length = buffer.len() as u32;
        // SAFETY: the handle is open and the buffer holds `length` characters.
        let ok = unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, buffer.as_mut_ptr(), &mut length) };
        (ok != 0).then(|| String::from_utf16_lossy(&buffer[..length as usize]))
    }

    fn end(&self) {
        // SAFETY: the handle is open. Failure shows in the next look at the folder.
        unsafe { TerminateProcess(self.0, 1) };
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: opened by `open`, closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

/// Real programs for the tests: copies of the test program itself that sleep or start another.
#[cfg(test)]
pub mod testing {
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::Duration;

    const SLEEP: &str = "GAMENEST_TEST_SLEEP_MS";
    const CHILD: &str = "GAMENEST_TEST_CHILD";
    /// The program that sleeps writes the `GAMENEST_USER_ID` it was given into this file.
    pub const WRITE_USER: &str = "GAMENEST_TEST_WRITE_USER";

    /// What the copies run. Without its variables (`cargo test -- --ignored`) it does nothing.
    #[test]
    #[ignore = "Hilfsprogramm für andere Tests"]
    fn helper() {
        let Some(ms) = std::env::var(SLEEP).ok().and_then(|ms| ms.parse().ok()) else { return };
        if let Ok(child) = std::env::var(CHILD) {
            sleeper(Path::new(&child), ms).env_remove(CHILD).spawn().unwrap();
            return;
        }
        if let Ok(file) = std::env::var(WRITE_USER) {
            std::fs::write(file, std::env::var("GAMENEST_USER_ID").unwrap_or_default()).unwrap();
        }
        std::thread::sleep(Duration::from_millis(ms));
    }

    /// Puts a program that `sleeper` and `starter` can run at `dir`/`name`.
    pub fn helper_in(dir: &Path, name: &str) -> PathBuf {
        let exe = dir.join(name);
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        exe
    }

    /// Runs `exe` for `ms` milliseconds.
    pub fn sleeper(exe: &Path, ms: u64) -> Command {
        let mut command = Command::new(exe);
        command
            .args(["--exact", "processes::testing::helper", "--ignored"])
            .env(SLEEP, ms.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    /// Runs `exe`, which starts `child` for `ms` milliseconds and ends at once.
    pub fn starter(exe: &Path, child: &Path, ms: u64) -> Command {
        let mut command = sleeper(exe, ms);
        command.env(CHILD, child);
        command
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{helper_in, sleeper, starter};
    use super::*;

    #[test]
    fn inside_compares_whole_folder_names() {
        assert!(is_inside(r"C:\g\spiel\bin\a.exe", r"c:\G\Spiel"));
        assert!(!is_inside(r"C:\g\spiel-2\a.exe", r"C:\g\spiel"));
        assert!(!is_inside(r"C:\g\spiel", r"C:\g\spiel"));
    }

    #[test]
    fn finds_and_stops_only_programs_of_the_folder() {
        let root = tempfile::tempdir().unwrap();
        let (one, two) = (root.path().join("spiel"), root.path().join("spiel-2"));
        let mut game = sleeper(&helper_in(&one, "a.exe"), 10_000).spawn().unwrap();
        let mut other = sleeper(&helper_in(&two, "a.exe"), 10_000).spawn().unwrap();

        assert_eq!(running_in(&one), vec![game.id()]);
        stop_all_in(&one).unwrap();
        assert!(running_in(&one).is_empty());
        assert!(game.try_wait().unwrap().is_some());
        assert_eq!(running_in(&two), vec![other.id()], "the other game goes on");

        other.kill().unwrap();
        other.wait().unwrap();
    }

    #[test]
    fn finds_a_program_its_starter_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let real = helper_in(dir.path(), "Spiel/Binaries/Win64/Spiel.exe");
        let mut first = starter(&helper_in(dir.path(), "Spiel.exe"), &real, 10_000).spawn().unwrap();
        assert!(first.wait().unwrap().success());

        let found = running_in(dir.path());
        assert_eq!(found.len(), 1);
        assert_ne!(found[0], first.id());
        stop_all_in(dir.path()).unwrap();
        assert!(running_in(dir.path()).is_empty());
    }

    #[test]
    fn missing_folder_has_no_programs() {
        assert!(running_in(Path::new(r"C:\gibt-es-nicht")).is_empty());
        assert!(stop_all_in(Path::new(r"C:\gibt-es-nicht")).is_ok());
    }
}
