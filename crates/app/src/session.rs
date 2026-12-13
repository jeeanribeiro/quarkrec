use crate::backend;
use anyhow::{Context, Result, ensure};
use qr_core::{Control, Job};
use qr_storage as files;
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
pub fn run(job: &Job, ctl: &Control) -> Result<PathBuf> {
    let dir = job.path.parent().unwrap();
    let result = thread::scope(|scope| {
        let worker = scope.spawn(|| backend::run(job, ctl));
        let mut index = qr_muxer::Index::default();
        let mut checked = Instant::now();
        let mut heartbeat = Instant::now();
        while !worker.is_finished() {
            thread::sleep(Duration::from_millis(100));
            if heartbeat.elapsed() > Duration::from_secs(15) {
                ctl.warn("System resumed. Closing this recording.");
                ctl.stop()
            }
            heartbeat = Instant::now();
            if checked.elapsed() >= Duration::from_secs(2) {
                checked = Instant::now();
                if let Err(e) = files::check_disk(dir) {
                    ctl.warn(e);
                    ctl.stop()
                }
                // Some system muxers lock the file while writing. Startup recovery always
                // validates the actual boxes even if no checkpoint could be made.
                let _ = files::checkpoint(&job.path, &mut index);
            }
        }
        worker
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Capture thread terminated")))
    });
    if let Err(err) = result {
        if !job.path.metadata().is_ok_and(|m| m.len() > 0) {
            let _ = fs::remove_file(&job.path);
            let _ = fs::remove_file(files::journal(&job.path));
        } else if let Ok(path) = files::rescue(&job.path) {
            ctl.warn(format!(
                "Interrupted. Recovered {} • {err:#}",
                path.display()
            ));
            return Ok(path);
        }
        return Err(err);
    }
    files::finish(
        &job.path,
        ctl.elapsed().as_millis() as u64,
        &job.source.name,
    )
}
pub fn convert(file: &Path, format: &str) -> Result<PathBuf> {
    let out = file.with_extension(format);
    ensure!(!out.exists(), "Output already exists");
    let mut cmd = std::process::Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args(["-nostdin", "-loglevel", "error", "-n", "-i"])
        .arg(file);
    match format {
        "gif" => {
            cmd.args(["-vf","fps=12,scale='min(960,iw)':-2:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse","-loop","0"]);
        }
        "mp4" => {
            cmd.args([
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-movflags",
                "+faststart",
            ]);
        }
        "webm" => {
            cmd.args(["-c:v", "libvpx-vp9", "-c:a", "libopus"]);
        }
        _ => anyhow::bail!("Unsupported format"),
    }
    let ok = cmd
        .arg(&out)
        .status()
        .context("Optional conversion needs FFmpeg on PATH")?;
    ensure!(
        ok.success(),
        "Conversion failed. The original has been kept."
    );
    Ok(out)
}
