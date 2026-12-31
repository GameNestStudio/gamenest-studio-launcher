//! Streams a file to disk. Resumes a `.part` file with an HTTP range request after a pause.
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;

use crate::error::{AppError, AppResult, CANCELLED, PAUSED};

pub const RUN: u8 = 0;
pub const PAUSE: u8 = 1;
pub const CANCEL: u8 = 2;

const REPORT_EVERY: Duration = Duration::from_millis(150);

pub fn check_stop(flag: &AtomicU8) -> AppResult<()> {
    match flag.load(Ordering::Relaxed) {
        PAUSE => Err(AppError::new(PAUSED)),
        CANCEL => Err(AppError::new(CANCELLED)),
        _ => Ok(()),
    }
}

/// `progress(done, total, bytes_per_second)` is called a few times per second.
pub async fn download(
    http: &reqwest::Client,
    url: &str,
    part: &Path,
    flag: &AtomicU8,
    mut progress: impl FnMut(u64, u64, f64),
) -> AppResult<()> {
    let mut have = tokio::fs::metadata(part).await.map(|m| m.len()).unwrap_or(0);
    let mut request = http.get(url);
    if have > 0 {
        request = request.header("Range", format!("bytes={have}-"));
    }
    let response = request.send().await?;
    let status = response.status();

    if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        // The part file is already complete.
        progress(have, have, 0.0);
        return Ok(());
    }
    let response = response.error_for_status()?;
    let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT;
    if !resumed {
        have = 0;
    }
    let total = have + response.content_length().unwrap_or(0);

    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(part)
        .await?;

    let mut stream = response.bytes_stream();
    let mut done = have;
    let mut last_report = Instant::now();
    let mut bytes_since_report = 0u64;
    progress(done, total, 0.0);

    while let Some(chunk) = stream.next().await {
        if let Err(stop) = check_stop(flag) {
            file.flush().await?;
            return Err(stop);
        }
        let chunk = chunk?;
        file.write_all(&chunk).await?;
        done += chunk.len() as u64;
        bytes_since_report += chunk.len() as u64;
        let elapsed = last_report.elapsed();
        if elapsed >= REPORT_EVERY {
            progress(done, total, bytes_since_report as f64 / elapsed.as_secs_f64());
            last_report = Instant::now();
            bytes_since_report = 0;
        }
    }
    file.flush().await?;
    if total > 0 && done != total {
        return Err(AppError::new("Download unvollständig. Bitte noch einmal versuchen."));
    }
    progress(done, done, 0.0);
    Ok(())
}
