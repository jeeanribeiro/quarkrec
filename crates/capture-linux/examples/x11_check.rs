#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    use qr_core::{Control, Crop, Job, Settings};
    anyhow::ensure!(
        std::env::var("QR_ISOLATED_XVFB").as_deref() == Ok("1"),
        "Run only in an isolated Xvfb session"
    );
    let src = qr_linux::sources(false)?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("No virtual display"))?;
    let path = std::env::temp_dir().join(format!("quarkrec-x11-{}.mp4", std::process::id()));
    let job = Job {
        source: src,
        crop: Crop {
            x: 4,
            y: 4,
            width: 640,
            height: 360,
        },
        path: path.clone(),
        settings: Settings {
            encoder: 2,
            ..Default::default()
        },
    };
    let ctl = Control::default();
    let stop = ctl.clone();
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        while !stop.running() && start.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
        stop.toggle();
        std::thread::sleep(std::time::Duration::from_millis(600));
        stop.toggle();
        std::thread::sleep(std::time::Duration::from_secs(2));
        stop.stop();
    });
    qr_linux::run(&job, &ctl)?;
    anyhow::ensure!(path.metadata()?.len() > 500, "Empty video");
    let idx = qr_muxer::index(&path)?;
    anyhow::ensure!(idx.fragments >= 2, "Insufficient fragments {idx:?}");
    println!(
        "Fragment index {idx:?}, converted {}",
        qr_muxer::finalize(&path)?
    );
    let check = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name,width,height,duration",
            "-of",
            "csv",
        ])
        .arg(&path)
        .output()?;
    let line = String::from_utf8_lossy(&check.stdout);
    println!("{} {line}", path.display());
    anyhow::ensure!(
        check.status.success() && line.contains("h264,640,360"),
        "Unexpected capture"
    );
    let duration: f64 = line.trim().rsplit(',').next().unwrap().parse()?;
    anyhow::ensure!(
        (3.6..4.6).contains(&duration),
        "Unexpected video duration {duration}"
    );
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(&path)
        .args(["-f", "null", "-"])
        .status()?;
    anyhow::ensure!(status.success(), "Cannot decode capture");
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn main() {}
