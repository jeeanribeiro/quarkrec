//! Types shared by the UI, native capture engines and the file store.
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub frame_rate: u32,
    pub max_height: u32,
    pub quality: usize,
    pub encoder: usize,
    pub system_audio: bool,
    pub microphone: bool,
    pub cursor: bool,
    pub countdown: u32,
    pub save_directory: Option<PathBuf>,
    pub hotkey: String,
    pub portuguese: bool,
    pub dark: bool,
    pub microphone_device: String,
    pub mic_volume: u32,
    pub desktop_volume: u32,
    pub minimize: bool,
    pub notify: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            frame_rate: 30,
            max_height: 1080,
            quality: 1,
            encoder: 0,
            system_audio: false,
            microphone: false,
            cursor: true,
            countdown: 0,
            save_directory: None,
            hotkey: if cfg!(target_os = "macos") {
                "Super+Shift+R"
            } else {
                "Ctrl+Shift+R"
            }
            .into(),
            portuguese: false,
            dark: true,
            microphone_device: String::new(),
            mic_volume: 100,
            desktop_volume: 100,
            minimize: true,
            notify: true,
        }
    }
}
impl Settings {
    pub fn normalize(&mut self) {
        if ![15, 24, 30, 60].contains(&self.frame_rate) {
            self.frame_rate = 30
        }
        if ![0, 720, 1080, 1440, 2160].contains(&self.max_height) {
            self.max_height = 1080
        }
        if ![0, 3, 5, 10].contains(&self.countdown) {
            self.countdown = 0
        }
        self.quality = self.quality.min(2);
        self.encoder = self.encoder.min(2);
        self.mic_volume = self.mic_volume.min(100);
        self.desktop_volume = self.desktop_volume.min(100);
        if self
            .save_directory
            .as_ref()
            .is_some_and(|p| !p.is_absolute())
        {
            self.save_directory = None
        }
    }
    pub fn audio(&self) -> bool {
        self.system_audio || self.microphone
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Source {
    pub name: String,
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub window: bool,
}
#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug)]
pub struct Crop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}
impl Crop {
    pub fn checked(self, w: u32, h: u32) -> anyhow::Result<Self> {
        let mut c = if self.width == 0 && self.height == 0 {
            Self {
                x: 0,
                y: 0,
                width: w,
                height: h,
            }
        } else {
            self
        };
        c.width &= !1;
        c.height &= !1;
        anyhow::ensure!(
            c.width >= 16
                && c.height >= 16
                && c.x.saturating_add(c.width) <= w
                && c.y.saturating_add(c.height) <= h,
            "Region outside selected source ({w} × {h})"
        );
        Ok(c)
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub settings: Settings,
    pub source: Source,
    pub crop: Crop,
    pub path: PathBuf,
}
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Phase {
    Idle,
    Countdown,
    Starting,
    Recording,
    Paused,
    Saving,
}
#[derive(Default)]
struct Clock {
    started: Option<Instant>,
    pause: Option<Instant>,
    offset: Duration,
}
#[derive(Clone, Default)]
pub struct Control(Arc<Inner>);
#[derive(Default)]
struct Inner {
    stop: AtomicBool,
    encoder_failed: AtomicBool,
    clock: Mutex<Clock>,
    message: Mutex<String>,
    level: AtomicU8,
}
impl Control {
    pub fn phase(&self, pending: bool, live: bool) -> Phase {
        if pending {
            return Phase::Countdown;
        }
        if !live {
            return Phase::Idle;
        }
        if self.stopped() {
            return Phase::Saving;
        }
        if !self.running() {
            return Phase::Starting;
        }
        if self.paused() {
            return Phase::Paused;
        }
        Phase::Recording
    }
    pub fn start(&self) {
        let mut c = self.0.clock.lock().unwrap();
        c.started.get_or_insert_with(Instant::now);
    }
    pub fn mark_encoder_failed(&self) {
        self.0.encoder_failed.store(true, Ordering::Release);
    }
    pub fn encoder_failed(&self) -> bool {
        self.0.encoder_failed.load(Ordering::Acquire)
    }
    pub fn restart(&self) {
        self.0.encoder_failed.store(false, Ordering::Release);
        *self.0.clock.lock().unwrap() = Clock::default();
    }
    pub fn running(&self) -> bool {
        self.0.clock.lock().unwrap().started.is_some()
    }
    pub fn stop(&self) {
        self.0.stop.store(true, Ordering::Release)
    }
    pub fn stopped(&self) -> bool {
        self.0.stop.load(Ordering::Acquire)
    }
    pub fn paused(&self) -> bool {
        self.0.clock.lock().unwrap().pause.is_some()
    }
    pub fn toggle(&self) {
        let mut c = self.0.clock.lock().unwrap();
        if c.started.is_none() {
            return;
        }
        if let Some(p) = c.pause.take() {
            c.offset += p.elapsed()
        } else {
            c.pause = Some(Instant::now())
        }
    }
    pub fn elapsed(&self) -> Duration {
        let c = self.0.clock.lock().unwrap();
        c.started
            .map(|s| {
                c.pause
                    .unwrap_or_else(Instant::now)
                    .duration_since(s)
                    .saturating_sub(c.offset)
            })
            .unwrap_or_default()
    }
    pub fn warn(&self, s: impl ToString) {
        *self.0.message.lock().unwrap() = s.to_string();
    }
    pub fn message(&self) -> String {
        self.0.message.lock().unwrap().clone()
    }
    pub fn set_level(&self, n: u8) {
        self.0.level.store(n, Ordering::Relaxed)
    }
    pub fn level(&self) -> u8 {
        self.0.level.load(Ordering::Relaxed)
    }
}
pub fn timer(t: u64) -> String {
    format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lifecycle() {
        let c = Control::default();
        assert_eq!(c.phase(false, false), Phase::Idle);
        assert_eq!(c.phase(true, false), Phase::Countdown);
        c.toggle();
        assert_eq!(c.phase(false, true), Phase::Starting);
        c.start();
        assert_eq!(c.phase(false, true), Phase::Recording);
        c.toggle();
        assert_eq!(c.phase(false, true), Phase::Paused);
        c.toggle();
        c.mark_encoder_failed();
        assert!(c.encoder_failed());
        c.restart();
        assert!(!c.encoder_failed());
        c.start();
        c.stop();
        assert_eq!(c.phase(false, true), Phase::Saving);
        assert_eq!(c.phase(false, false), Phase::Idle);
    }
    #[test]
    fn bounds() {
        assert!(
            Crop {
                x: u32::MAX,
                width: 40,
                height: 50,
                y: 0
            }
            .checked(800, 600)
            .is_err()
        );
        assert_eq!(Crop::default().checked(801, 601).unwrap().width, 800)
    }
    #[test]
    fn clock() {
        let c = Control::default();
        c.start();
        c.toggle();
        let a = c.elapsed();
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(c.elapsed(), a);
        c.toggle();
        assert!(c.elapsed() >= a);
        c.stop();
        assert!(c.stopped());
        assert_eq!(timer(86401), "24:00:01")
    }
    #[test]
    fn appearance_preferences() {
        assert!(Settings::default().dark);
        let legacy: Settings = serde_json::from_str(r#"{"frameRate":30}"#).unwrap();
        assert!(legacy.dark);
        let light: Settings = serde_json::from_str(r#"{"dark":false}"#).unwrap();
        assert!(!light.dark);
    }
    #[test]
    fn v1() {
        let mut s: Settings = serde_json::from_str(
            r#"{"frameRate":24,"format":"gif","microphone":true,"quality":20}"#,
        )
        .unwrap();
        s.normalize();
        assert!(s.microphone);
        assert_eq!(s.frame_rate, 24);
        assert_eq!(s.quality, 2)
    }
}
