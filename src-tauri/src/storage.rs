use std::fs;
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::catalog::Kind;
use crate::error::{AppError, AppResult};

/// Everything the launcher keeps lives under %LOCALAPPDATA%\cc.gamenest.studio.
pub struct Paths {
    root: PathBuf,
}

impl Paths {
    pub fn new(app: &AppHandle) -> AppResult<Self> {
        let root = app.path().app_local_data_dir()?;
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// The folder of all installed games or of all installed software. NestClick knows by the
    /// root's name that the launcher looks after it, and then offers no updates of its own.
    pub fn items(&self, kind: Kind) -> PathBuf {
        self.root.join(match kind {
            Kind::Game => "games",
            Kind::Software => "software",
        })
    }

    pub fn item_dir(&self, kind: Kind, id: &str) -> PathBuf {
        self.items(kind).join(id)
    }

    #[cfg(test)]
    pub fn at(root: PathBuf) -> Self {
        Self { root }
    }

    /// The kept copies of the logos (icons.rs).
    pub fn icons(&self) -> PathBuf {
        self.root.join("icons")
    }

    pub fn runtimes(&self) -> PathBuf {
        self.root.join("runtimes")
    }

    pub fn downloads(&self) -> PathBuf {
        self.root.join("downloads")
    }
}

/// Game ids end up in folder names, so only plain characters are allowed.
pub fn check_id(id: &str) -> AppResult<()> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(AppError::new(format!("Ungültige Spiel-ID: {id}")))
    }
}

/// A path from the list of games: it must stay inside the folder it is meant for.
pub fn check_relative(path: &str) -> AppResult<()> {
    let inside = Path::new(path).components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    if !path.is_empty() && !path.contains(':') && inside {
        Ok(())
    } else {
        Err(AppError::new(format!("Ungültiger Pfad in der Spieleliste: {path}")))
    }
}

/// Hash of a file as lowercase hex.
pub fn hash_file<D: sha2::Digest>(path: &Path) -> AppResult<String> {
    let mut reader = BufReader::with_capacity(1 << 20, fs::File::open(path)?);
    let mut hasher = D::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

pub fn load_json<T: DeserializeOwned + Default>(path: &Path) -> T {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Writes to a temp file first, so a crash never leaves half a file behind.
pub fn save_json<T: Serialize>(path: &Path, value: &T) -> AppResult<()> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_leaving_the_folder_are_refused() {
        for bad in ["../a.exe", "bin/../../a.exe", r"C:\a.exe", "C:a.exe", "/a.exe", r"\\pc\a.exe", ""] {
            assert!(check_relative(bad).is_err(), "{bad}");
        }
        for good in ["a.exe", "bin/a.exe", r"bin\a.exe", ".", "./a.exe"] {
            assert!(check_relative(good).is_ok(), "{good}");
        }
    }
}
