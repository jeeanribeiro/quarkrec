use anyhow::{Context, Result, ensure};
use directories::{BaseDirs, UserDirs};
use fs2::FileExt;
use qr_core::Settings;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
pub fn config() -> PathBuf {
    BaseDirs::new()
        .expect("No user profile")
        .config_dir()
        .join("QuarkRec")
}
pub fn singleton() -> Result<File> {
    fs::create_dir_all(config())?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(config().join("instance.lock"))?;
    lock.try_lock_exclusive()
        .context("QuarkRec is already open")?;
    Ok(lock)
}
pub fn read_settings() -> Settings {
    let mut roots = vec![config()];
    if let Some(b) = BaseDirs::new() {
        for name in [
            "Screen Recorder",
            "electron-screen-recorder",
            "com.jeanribeiro.screen-recorder",
        ] {
            roots.push(b.config_dir().join(name));
        }
    }
    for root in roots {
        if let Ok(data) = fs::read(root.join("settings.json")) {
            if let Ok(mut s) = serde_json::from_slice::<Settings>(&data) {
                s.normalize();
                return s;
            }
        }
    }
    Settings::default()
}
pub fn save(s: &Settings) -> Result<()> {
    fs::create_dir_all(config())?;
    let tmp = config().join("settings.tmp");
    let mut file = File::create(&tmp)?;
    file.write_all(&serde_json::to_vec_pretty(s)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, config().join("settings.json"))?;
    Ok(())
}
pub fn default_folder() -> PathBuf {
    UserDirs::new()
        .and_then(|d| d.video_dir().map(Path::to_owned))
        .unwrap_or_else(|| {
            BaseDirs::new()
                .unwrap()
                .home_dir()
                .join(if cfg!(target_os = "macos") {
                    "Movies"
                } else {
                    "Videos"
                })
        })
        .join("Screen Recordings")
}
pub fn folder(s: &Settings) -> PathBuf {
    s.save_directory.clone().unwrap_or_else(default_folder)
}
fn millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
pub fn check_disk(dir: &Path) -> Result<()> {
    check_space(fs2::available_space(dir)?)
}
fn check_space(bytes: u64) -> Result<()> {
    ensure!(
        bytes > 128 * 1024 * 1024,
        "Less than 128 MB free. Recording stopped to protect the file."
    );
    Ok(())
}
pub fn allocate(dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    check_disk(dir)?;
    let name = format!("QuarkRec-{}-{}", millis(), std::process::id());
    let path = dir.join(format!("{name}.partial.mp4"));
    ensure!(
        !path.exists() && !dir.join(format!("{name}.mp4")).exists(),
        "Name collision"
    );
    File::create_new(dir.join(format!("{name}.journal")))?;
    Ok(path)
}
pub fn journal(path: &Path) -> PathBuf {
    path.with_extension("").with_extension("journal")
}
pub fn checkpoint(path: &Path, index: &mut qr_muxer::Index) -> Result<()> {
    let f = OpenOptions::new().read(true).write(true).open(path)?;
    let previous = index.committed;
    index.advance(&f)?;
    if index.committed > previous {
        f.sync_data()?;
        let mut side = OpenOptions::new().append(true).open(journal(path))?;
        writeln!(side, "{}", index.committed)?;
        side.sync_data()?
    }
    Ok(())
}
pub fn pending(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|x| x.to_str())
                .is_some_and(|n| n.starts_with("QuarkRec-") && n.ends_with(".partial.mp4"))
                && journal(p).is_file()
                && p.symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() > 0)
        })
        .collect()
}
pub fn finish(path: &Path, ms: u64, name: &str) -> Result<PathBuf> {
    let dest = path.with_extension("").with_extension("mp4");
    ensure!(!dest.exists(), "Recording already exists");
    ensure!(
        qr_muxer::index(path)?.committed > 0,
        "No complete media data. Kept interrupted file for recovery."
    );
    // Build an ordinary seek index when possible. Unsupported native layouts
    // remain playable as fragmented media.
    let _ = qr_muxer::finalize(path)?;
    OpenOptions::new().write(true).open(path)?.sync_all()?;
    fs::rename(path, &dest)?;
    let _ = fs::remove_file(journal(path));
    let _ = write_meta(&dest, ms, name);
    Ok(dest)
}
pub fn rescue(path: &Path) -> Result<PathBuf> {
    let dest = path.with_extension("").with_extension("recovered.mp4");
    qr_muxer::recover(path, &dest)?;
    let _ = qr_muxer::finalize(&dest);
    let _ = fs::remove_file(journal(path));
    Ok(dest)
}
fn metadata(p: &Path) -> PathBuf {
    p.parent()
        .unwrap()
        .join(".screenrec")
        .join(format!("{}.json", p.file_name().unwrap().to_string_lossy()))
}
pub fn write_meta(p: &Path, ms: u64, name: &str) -> Result<()> {
    let m = metadata(p);
    fs::create_dir_all(m.parent().unwrap())?;
    fs::write(
        m,
        serde_json::to_vec(
            &serde_json::json!({"durationMs":ms,"sourceName":name,"createdAt":millis()}),
        )?,
    )?;
    Ok(())
}
#[derive(Debug, Clone)]
pub struct Item {
    pub path: PathBuf,
    pub secs: u64,
    pub bytes: u64,
    pub date: u64,
}
pub fn library(dir: &Path) -> Vec<Item> {
    let mut v = Vec::new();
    for f in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = f.path();
        let ext = p
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        if !matches!(ext.as_str(), "mp4" | "webm" | "gif")
            || p.to_string_lossy().ends_with(".partial.mp4")
            || !f.file_type().is_ok_and(|m| m.is_file())
        {
            continue;
        }
        let Ok(m) = f.metadata() else { continue };
        let secs = fs::read(metadata(&p))
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|j| j["durationMs"].as_u64())
            .unwrap_or_default()
            / 1000;
        v.push(Item {
            path: p,
            secs,
            bytes: m.len(),
            date: m
                .modified()
                .unwrap_or(UNIX_EPOCH)
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        })
    }
    v.sort_by_key(|i| std::cmp::Reverse(i.date));
    v
}
pub fn rename(p: &Path, name: &str) -> Result<PathBuf> {
    let n = name.trim();
    ensure!(
        !n.is_empty()
            && !n.contains(['/', '\\', ':', '?', '*', '"', '|', '<', '>'])
            && !n.ends_with('.')
            && !n.chars().any(char::is_control),
        "Invalid file name"
    );
    let dest = p.with_file_name(format!(
        "{}.{}",
        n,
        p.extension().unwrap().to_string_lossy()
    ));
    if dest == p {
        return Ok(dest);
    }
    ensure!(!dest.exists(), "A file with that name already exists");
    fs::rename(p, &dest)?;
    let _ = fs::rename(metadata(p), metadata(&dest));
    Ok(dest)
}
#[test]
fn safe_rename() {
    assert!(rename(Path::new("x.mp4"), "../escape").is_err());
    assert!(rename(Path::new("x.mp4"), "C:escape").is_err());
}

#[test]
fn low_space() {
    assert!(check_space(128 * 1024 * 1024).is_err());
    assert!(check_space(129 * 1024 * 1024).is_ok());
}
#[test]
fn legacy_library() -> Result<()> {
    let root = std::env::temp_dir().join(format!(
        "quarkrec-store-{}-{}",
        std::process::id(),
        millis()
    ));
    fs::create_dir(&root)?;
    let old = root.join("clip.webm");
    let other = root.join("existing.webm");
    fs::write(&old, b"old recording")?;
    fs::write(&other, b"other")?;
    write_meta(&old, 4500, "monitor")?;
    assert_eq!(library(&root).iter().map(|i| i.secs).sum::<u64>(), 4);
    assert!(rename(&old, "existing").is_err());
    assert_eq!(fs::read(&other)?, b"other");
    let new = rename(&old, "saved")?;
    assert_eq!(fs::read(&new)?, b"old recording");
    assert!(metadata(&new).is_file());
    fs::remove_file(metadata(&new))?;
    fs::remove_file(new)?;
    fs::remove_file(other)?;
    fs::remove_dir(root.join(".screenrec"))?;
    fs::remove_dir(root)?;
    Ok(())
}
