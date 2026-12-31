//! Godot games come as packs (.pck). They run inside the official, signed Godot program
//! of the same engine version. We download that once per version from godotengine/godot-builds
//! and check it against Godot's published SHA-512 list before it is ever started.
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU8;

use sha2::Sha512;

use crate::download::{check_stop, download};
use crate::error::{AppError, AppResult};
use crate::storage::{hash_file, Paths};

const BUILDS: &str = "https://github.com/godotengine/godot-builds/releases/download";

/// Reads the engine version from the pack header: "GDPC", format, major, minor, patch.
pub fn pack_engine_version(pack: &Path) -> AppResult<String> {
    let mut header = [0u8; 20];
    File::open(pack)?.read_exact(&mut header)?;
    if &header[0..4] != b"GDPC" {
        return Err(AppError::new("Die Spieldatei ist kein Godot-Paket."));
    }
    let read = |at: usize| u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]);
    let (major, minor, patch) = (read(8), read(12), read(16));
    if major < 3 || major > 9 {
        return Err(AppError::new("Unbekannte Godot-Version im Spielpaket."));
    }
    Ok(if patch == 0 { format!("{major}.{minor}") } else { format!("{major}.{minor}.{patch}") })
}

pub fn runtime_exe(paths: &Paths, version: &str) -> PathBuf {
    paths.runtimes().join(format!("godot-{version}")).join("godot.exe")
}

/// Makes sure the Godot program for `version` is on disk. Returns its path.
pub async fn ensure_runtime(
    http: &reqwest::Client,
    paths: &Paths,
    version: &str,
    flag: &AtomicU8,
    progress: impl FnMut(u64, u64, f64),
) -> AppResult<PathBuf> {
    let exe = runtime_exe(paths, version);
    if exe.is_file() {
        return Ok(exe);
    }
    check_stop(flag)?;

    let tag = format!("{version}-stable");
    let zip_name = format!("Godot_v{version}-stable_win64.exe.zip");
    let exe_name = format!("Godot_v{version}-stable_win64.exe");

    let sums = http
        .get(format!("{BUILDS}/{tag}/SHA512-SUMS.txt"))
        .send()
        .await?
        .error_for_status()
        .map_err(|_| AppError::new(format!("Godot {version} wurde nicht gefunden.")))?
        .text()
        .await?;
    let expected = sums
        .lines()
        .find_map(|line| {
            let (hash, name) = line.split_once(char::is_whitespace)?;
            (name.trim() == zip_name).then(|| hash.trim().to_lowercase())
        })
        .ok_or_else(|| AppError::new(format!("Keine Prüfsumme für Godot {version} gefunden.")))?;

    tokio::fs::create_dir_all(paths.downloads()).await?;
    let part = paths.downloads().join(format!("{zip_name}.part"));
    download(http, &format!("{BUILDS}/{tag}/{zip_name}"), &part, flag, progress).await?;

    let target_dir = exe.parent().expect("runtime dir").to_path_buf();
    let exe_for_task = exe.clone();
    let part_for_task = part.clone();
    tokio::task::spawn_blocking(move || -> AppResult<()> {
        if hash_file::<Sha512>(&part_for_task)? != expected {
            std::fs::remove_file(&part_for_task)?;
            return Err(AppError::new("Godot-Download beschädigt (Prüfsumme falsch). Bitte erneut versuchen."));
        }
        let mut archive = zip::ZipArchive::new(BufReader::new(File::open(&part_for_task)?))?;
        let mut entry = archive
            .by_name(&exe_name)
            .map_err(|_| AppError::new("Godot-Archiv enthält kein Programm."))?;
        std::fs::create_dir_all(&target_dir)?;
        let tmp = exe_for_task.with_extension("exe.tmp");
        std::io::copy(&mut entry, &mut File::create(&tmp)?)?;
        std::fs::rename(&tmp, &exe_for_task)?;
        drop(entry);
        drop(archive);
        std::fs::remove_file(&part_for_task)?;
        Ok(())
    })
    .await??;
    Ok(exe)
}
