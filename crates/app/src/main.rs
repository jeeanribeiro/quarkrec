#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#[cfg(target_os = "linux")]
use qr_linux as backend;
#[cfg(target_os = "macos")]
use qr_macos as backend;
#[cfg(windows)]
use qr_windows as backend;
mod session;
use anyhow::{Context, Result, ensure};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use qr_core::{Control, Crop, Job, Settings, Source, timer};
use qr_storage as files;
use qr_ui::{Compact, MainWindow as Main, RecorderTray, Selector};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant},
};

const FPS: [u32; 4] = [15, 24, 30, 60];
const HEIGHT: [u32; 5] = [0, 2160, 1440, 1080, 720];
const COUNT: [u32; 4] = [0, 3, 5, 10];
fn pos(list: &[u32], n: u32) -> i32 {
    list.iter().position(|x| *x == n).unwrap_or_default() as _
}
fn strings(v: impl Iterator<Item = String>) -> ModelRc<SharedString> {
    Rc::new(VecModel::from(
        v.map(SharedString::from).collect::<Vec<_>>(),
    ))
    .into()
}
fn tr<'a>(w: &Main, en: &'a str, pt: &'a str) -> &'a str {
    if w.get_pt() { pt } else { en }
}
fn hint(w: &Main, s: impl ToString) {
    w.set_status(s.to_string().into())
}
fn shown(w: &Main) {
    let _ = w.show();
    w.window().set_minimized(false);
}
fn size(n: u64) -> String {
    format!("{:.1} MB", n as f64 / 1e6)
}
fn read_ui(w: &Main, s: &mut Settings, mics: &[String]) {
    s.portuguese = w.get_pt();
    s.dark = w.get_dark();
    s.microphone = w.get_mic();
    s.system_audio = w.get_sys();
    s.minimize = w.get_minimize();
    s.notify = w.get_notify();
    s.cursor = w.get_cursor();
    s.frame_rate = FPS[w.get_fps().clamp(0, 3) as usize];
    s.max_height = HEIGHT[w.get_resolution().clamp(0, 4) as usize];
    s.quality = w.get_quality().clamp(0, 2) as _;
    s.encoder = w.get_encoder().clamp(0, 2) as _;
    s.countdown = COUNT[w.get_countdown().clamp(0, 3) as usize];
    s.hotkey = w.get_shortcut().trim().to_string();
    s.mic_volume = w.get_mic_volume() as _;
    s.desktop_volume = w.get_sys_volume() as _;
    if w.get_mic_index() == 0 {
        s.microphone_device.clear()
    } else if let Some(name) = mics.get(w.get_mic_index().saturating_sub(1) as usize) {
        s.microphone_device = name.clone()
    }
    w.set_summary(
        format!(
            "{}  ·  {} fps  ·  MP4",
            if s.max_height == 0 {
                "Original".to_string()
            } else {
                format!("{}p", s.max_height)
            },
            s.frame_rate
        )
        .into(),
    );
}
fn populate(w: &Main, s: &Settings) {
    w.set_pt(s.portuguese);
    w.set_dark(s.dark);
    w.set_mic(s.microphone);
    w.set_sys(s.system_audio);
    w.set_cursor(s.cursor);
    w.set_notify(s.notify);
    w.set_minimize(s.minimize);
    w.set_fps(pos(&FPS, s.frame_rate));
    w.set_resolution(pos(&HEIGHT, s.max_height));
    w.set_countdown(pos(&COUNT, s.countdown));
    w.set_quality(s.quality as _);
    w.set_encoder(s.encoder as _);
    w.set_mic_volume(s.mic_volume as _);
    w.set_sys_volume(s.desktop_volume as _);
    w.set_shortcut(s.hotkey.clone().into());
    w.set_folder(files::folder(s).to_string_lossy().into_owned().into());
}
enum Notice {
    Saved(Result<PathBuf>, String),
    Segment(PathBuf),
    Converted(Result<PathBuf>),
    Meter(String),
    #[cfg(target_os = "linux")]
    Shortcut,
    #[cfg(target_os = "linux")]
    Warning(String),
    Sources(u64, Result<Vec<Source>>),
    Mics(Vec<String>),
}
struct RegionOrigin {
    mode: i32,
    index: i32,
    inputs: [SharedString; 4],
    sources: Vec<Source>,
}
struct App {
    request: u64,
    previous: Option<RegionOrigin>,
    s: Settings,
    sources: Vec<Source>,
    mics: Vec<String>,
    items: Vec<files::Item>,
    ctl: Control,
    monitor: Control,
    pending: Option<(Instant, Job)>,
    live: Option<PathBuf>,
    saving: bool,
    quitting: bool,
    tx: Sender<Notice>,
    rx: Receiver<Notice>,
    keys: Option<GlobalHotKeyManager>,
    key: Option<HotKey>,
    tray: RecorderTray,
    bar: Compact,
    selector: Selector,
    clipboard: Option<arboard::Clipboard>,
}
impl App {
    fn load_sources(&mut self, w: &Main) {
        let tx = self.tx.clone();
        let mode = w.get_mode();
        self.request += 1;
        let request = self.request;
        w.set_ready(false);
        self.sources.clear();
        w.set_sources(strings(std::iter::once(
            tr(w, "Finding sources…", "Buscando fontes…").into(),
        )));
        w.set_source_index(0);
        thread::spawn(move || {
            let _ = tx.send(Notice::Sources(request, backend::sources(mode == 1)));
        });
    }
    fn region(&mut self, w: &Main) {
        self.previous = Some(RegionOrigin {
            mode: w.get_mode(),
            index: w.get_source_index(),
            sources: self.sources.clone(),
            inputs: [
                w.get_crop_x(),
                w.get_crop_y(),
                w.get_crop_w(),
                w.get_crop_h(),
            ],
        });
        let reload = w.get_mode() == 1 || self.sources.is_empty();
        w.set_mode(2);
        if reload {
            self.load_sources(w);
        }
        w.set_page(3);
    }
    fn cancel_region(&mut self, w: &Main) {
        if let Some(old) = self.previous.take() {
            self.request += 1;
            w.set_mode(old.mode);
            let [x, y, width, height] = old.inputs;
            w.set_crop_x(x);
            w.set_crop_y(y);
            w.set_crop_w(width);
            w.set_crop_h(height);
            self.sources = old.sources;
            if self.sources.is_empty() {
                self.load_sources(w);
            } else {
                w.set_sources(strings(self.sources.iter().map(|s| s.name.clone())));
                w.set_source_index(old.index);
                w.set_ready(true);
            }
        }
        w.set_page(0);
    }
    fn set_key(&mut self) -> Result<()> {
        #[cfg(target_os = "linux")]
        if backend::portal() {
            return Ok(());
        }
        let Some(mgr) = self.keys.as_ref() else {
            anyhow::bail!("Global shortcuts unavailable")
        };
        let next: HotKey = self.s.hotkey.parse().context("Invalid shortcut")?;
        if self.key == Some(next) {
            return Ok(());
        }
        mgr.register(next)
            .context("Shortcut unavailable. Choose another.")?;
        if let Some(old) = self.key.replace(next) {
            let _ = mgr.unregister(old);
        }
        Ok(())
    }
    fn stop_meter(&mut self, w: &Main) {
        self.monitor.stop();
        w.set_testing(false);
        w.set_level(0)
    }
    fn start_meter(&mut self, w: &Main) {
        self.stop_meter(w);
        if !(w.get_mic() || w.get_sys()) {
            return;
        }
        self.monitor = Control::default();
        let c = self.monitor.clone();
        let tx = self.tx.clone();
        let s = self.s.clone();
        w.set_testing(true);
        thread::spawn(move || {
            if let Err(e) = backend::meter(s, c) {
                let _ = tx.send(Notice::Meter(e.to_string()));
            }
        });
    }
    fn item(&self, w: &Main) -> Result<&files::Item> {
        self.items
            .get(w.get_item() as usize)
            .context("Select a recording")
    }
    fn select(&self, w: &Main) {
        if let Ok(i) = self.item(w) {
            let name = i.path.file_name().unwrap().to_string_lossy();
            w.set_selected(name.into_owned().into());
            w.set_new_name(
                i.path
                    .file_stem()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
                    .into(),
            );
            let date = chrono::DateTime::from_timestamp(i.date as i64, 0)
                .map(|d| {
                    d.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d  %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            w.set_details(format!("{date}   ·   {}   ·   {}", timer(i.secs), size(i.bytes)).into());
        }
    }
    fn library(&mut self, w: &Main, focus: Option<PathBuf>) {
        self.stop_meter(w);
        w.set_renaming(false);
        self.items = files::library(&files::folder(&self.s));
        if let Some(p) = focus.as_ref() {
            if p.parent() != Some(files::folder(&self.s).as_path()) {
                self.items = files::library(p.parent().unwrap())
            }
        }
        let idx = self
            .items
            .iter()
            .position(|i| Some(&i.path) == focus.as_ref())
            .unwrap_or_default();
        w.set_files(strings(self.items.iter().map(|i| {
            i.path.file_name().unwrap().to_string_lossy().into_owned()
        })));
        w.set_item(idx as i32);
        self.select(w);
        w.set_page(2);
    }
    fn crop(&self, w: &Main) -> Result<Crop> {
        let c = Crop {
            x: w.get_crop_x().parse()?,
            y: w.get_crop_y().parse()?,
            width: w.get_crop_w().parse()?,
            height: w.get_crop_h().parse()?,
        };
        ensure!(
            c.width >= 16 && c.height >= 16,
            "Select a region at least 16 × 16"
        );
        let source = self
            .sources
            .get(w.get_source_index() as usize)
            .context("Select a display")?;
        if source.width > 0 {
            c.checked(source.width, source.height)
        } else {
            Ok(c)
        }
    }
    fn begin(&mut self, w: &Main) -> Result<()> {
        let src = self
            .sources
            .get(w.get_source_index() as usize)
            .context("Select a source first")?
            .clone();
        let crop = if w.get_mode() == 2 {
            self.crop(w)?
        } else {
            Crop::default()
        };
        self.stop_meter(w);
        files::save(&self.s)?;
        let path = files::allocate(&files::folder(&self.s))?;
        self.ctl = Control::default();
        self.saving = false;
        self.previous = None;
        self.tray.set_active(true);
        self.pending = Some((
            Instant::now() + Duration::from_secs(self.s.countdown as u64),
            Job {
                path,
                source: src,
                settings: self.s.clone(),
                crop,
            },
        ));
        w.set_busy(true);
        w.set_page(0);
        w.set_timer("00:00:00".into());
        w.set_size("".into());
        w.set_rec_label(tr(w, "Preparing…", "Preparando…").into());
        Ok(())
    }
    fn end(&mut self, w: &Main) {
        if let Some((_, j)) = self.pending.take() {
            let _ = std::fs::remove_file(files::journal(&j.path));
            self.reset(w);
            return;
        }
        self.ctl.stop();
        self.saving = true;
        w.set_saving(true);
        let _ = self.bar.hide();
        w.set_rec_label(tr(w, "Saving…", "Salvando…").into());
    }
    fn reset(&mut self, w: &Main) {
        self.live = None;
        self.saving = false;
        self.tray.set_active(false);
        self.tray.set_paused(false);
        w.set_busy(false);
        w.set_saving(false);
        w.set_active(false);
        w.set_paused(false);
        let _ = self.bar.hide();
        w.set_recover(!files::pending(&files::folder(&self.s)).is_empty());
        if self.quitting {
            let _ = slint::quit_event_loop();
        }
    }
    fn handle(&mut self, w: &Main, act: &str) -> Result<()> {
        hint(w, "");
        match act {
            "toggle" | "pause" if self.saving => return Ok(()),
            "toggle" if w.get_busy() => {
                self.end(w);
                return Ok(());
            }
            "open" => {
                shown(w);
                return Ok(());
            }
            "quit" => {
                self.quitting = true;
                if w.get_busy() {
                    self.end(w)
                } else {
                    slint::quit_event_loop()?
                }
                return Ok(());
            }
            "pause" if w.get_active() => {
                self.ctl.toggle();
                return Ok(());
            }
            _ if w.get_busy() => return Ok(()),
            _ => {}
        }
        read_ui(w, &mut self.s, &self.mics);
        match act {
            "toggle" => self.begin(w)?,
            "source" => self.load_sources(w),
            "region" => self.region(w),
            "cancel-region" => self.cancel_region(w),
            "settings" => {
                self.stop_meter(w);
                w.set_page(1);
                let tx = self.tx.clone();
                thread::spawn(move || {
                    let _ = tx.send(Notice::Mics(backend::microphones()));
                });
            }
            "audio" => {
                self.start_meter(w);
                files::save(&self.s)?
            }
            "select" => {}
            "back" => {
                let test_audio = w.get_page() == 1 && w.get_section() == 1;
                if w.get_page() == 3 {
                    let checked = self.crop(w)?;
                    w.set_crop_w(checked.width.to_string().into());
                    w.set_crop_h(checked.height.to_string().into());
                    self.previous = None;
                }
                if w.get_page() == 1 {
                    self.set_key().unwrap_or_else(|e| hint(w, e));
                }
                files::save(&self.s)?;
                self.tray.set_pt(self.s.portuguese);
                w.set_page(0);
                if test_audio {
                    self.start_meter(w);
                }
            }
            "choose" => {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    files::check_disk(&dir)?;
                    w.set_folder(dir.display().to_string().into());
                    self.s.save_directory = Some(dir);
                }
            }
            "drag" => {
                let src = self
                    .sources
                    .get(w.get_source_index() as usize)
                    .context("Select a monitor")?;
                ensure!(
                    src.width > 0,
                    "The system picker requests permission at start. Enter the region in pixels."
                );
                self.selector.set_tip(
                    tr(
                        w,
                        "Drag a rectangle   ·   Esc to cancel",
                        "Arraste para selecionar   ·   Esc para sair",
                    )
                    .into(),
                );
                #[cfg(windows)]
                {
                    let (x, y) = backend::origin(src.id);
                    self.selector
                        .window()
                        .set_position(slint::PhysicalPosition::new(x, y));
                }
                self.selector.window().set_fullscreen(true);
                self.selector.show()?;
                w.hide()?;
            }
            "updates" => {
                open::that("https://github.com/jeeanribeiro/electron-screen-recorder/releases")?;
            }
            "library" => self.library(w, None),
            "item" => self.select(w),
            "folder" => {
                let dir = files::folder(&self.s);
                std::fs::create_dir_all(&dir)?;
                open::that(dir)?;
            }
            "play" => {
                open::that(&self.item(w)?.path)?;
            }
            "copy" => {
                let f = self.item(w)?.path.clone();
                if self.clipboard.is_none() {
                    self.clipboard = Some(arboard::Clipboard::new()?)
                }
                self.clipboard.as_mut().unwrap().set().file_list(&[f])?;
                hint(w, tr(w, "File copied", "Arquivo copiado"));
            }
            "trash" => {
                let file = self.item(w)?.path.clone();
                if rfd::MessageDialog::new()
                    .set_title("QuarkRec")
                    .set_description(tr(
                        w,
                        "Move the selected file to Trash?",
                        "Mover o arquivo para a lixeira?",
                    ))
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show()
                    == rfd::MessageDialogResult::Yes
                {
                    trash::delete(file)?;
                    self.library(w, None)
                }
            }
            "rename" => {
                let f = files::rename(&self.item(w)?.path, &w.get_new_name())?;
                w.set_renaming(false);
                self.library(w, Some(f))
            }
            "recover" => {
                let mut last = None;
                for p in files::pending(&files::folder(&self.s)) {
                    match files::rescue(&p) {
                        Ok(f) => last = Some(f),
                        Err(e) => hint(w, e),
                    }
                }
                w.set_recover(!files::pending(&files::folder(&self.s)).is_empty());
                self.library(w, last);
            }
            "gif" | "webm" | "mp4" => {
                let file = self.item(w)?.path.clone();
                let target = act.to_string();
                let tx = self.tx.clone();
                hint(w, tr(w, "Converting locally…", "Convertendo localmente…"));
                thread::spawn(move || {
                    let _ = tx.send(Notice::Converted(session::convert(&file, &target)));
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn tick(&mut self, w: &Main) -> Result<()> {
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.state == HotKeyState::Pressed && self.key.is_some_and(|k| k.id() == ev.id) {
                self.handle(w, "toggle")?;
            }
        }
        while let Ok(note) = self.rx.try_recv() {
            match note {
                #[cfg(target_os = "linux")]
                Notice::Shortcut => self.handle(w, "toggle")?,
                Notice::Mics(names) => {
                    self.mics = names;
                    w.set_mics(strings(
                        std::iter::once(tr(w, "Default", "Padrão").to_owned())
                            .chain(self.mics.clone()),
                    ));
                    w.set_mic_index(
                        self.mics
                            .iter()
                            .position(|n| n == &self.s.microphone_device)
                            .map_or(0, |i| i + 1) as _,
                    );
                }
                Notice::Sources(request, data) => {
                    if request == self.request {
                        if data.is_err() {
                            w.set_sources(ModelRc::default());
                        }
                        self.sources = data?;
                        w.set_ready(!self.sources.is_empty());
                        w.set_sources(strings(self.sources.iter().map(|s| s.name.clone())));
                        w.set_source_index(0);
                        if self.sources.is_empty() {
                            hint(
                                w,
                                tr(
                                    w,
                                    "No sources found. Try again.",
                                    "Nenhuma fonte disponível.",
                                ),
                            )
                        }
                    }
                }
                #[cfg(target_os = "linux")]
                Notice::Warning(t) => hint(w, t),
                Notice::Meter(t) => {
                    w.set_testing(false);
                    hint(w, t)
                }
                Notice::Segment(path) => {
                    self.live = Some(path);
                }
                Notice::Saved(r, warning) => {
                    self.reset(w);
                    if self.s.notify || r.is_err() || !warning.is_empty() {
                        shown(w)
                    } else {
                        w.show()?;
                        w.window().set_minimized(true)
                    }
                    match r {
                        Ok(f) => {
                            self.library(w, Some(f));
                            hint(
                                w,
                                if warning.is_empty() {
                                    tr(w, "Recording saved", "Gravação salva")
                                } else {
                                    &warning
                                },
                            )
                        }
                        Err(e) => hint(w, format!("{e:#}")),
                    }
                }
                Notice::Converted(r) => match r {
                    Ok(f) => {
                        self.library(w, Some(f));
                        hint(w, tr(w, "Conversion complete", "Conversão concluída"))
                    }
                    Err(e) => hint(w, e),
                },
            }
        }
        if w.get_testing() {
            w.set_level(self.monitor.level().min(100) as i32)
        }
        if let Some((at, _)) = &self.pending {
            if *at > Instant::now() {
                w.set_timer(
                    format!(
                        "{}",
                        at.saturating_duration_since(Instant::now()).as_secs() + 1
                    )
                    .into(),
                );
                return Ok(());
            }
            let (_, job) = self.pending.take().unwrap();
            let tx = self.tx.clone();
            self.live = Some(job.path.clone());
            w.set_rec_label(tr(w, "Starting…", "Iniciando…").into());
            let c = self.ctl.clone();
            if self.s.minimize {
                w.window().set_minimized(true);
            }
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(230));
                let r = session::run(&job, &c);
                let mut message = c.message();
                let mut r = r;
                if !c.stopped()
                    && c.running()
                    && job.settings.encoder == 0
                    && c.encoder_failed()
                    && (r.is_err() || message.starts_with("Interrupted."))
                {
                    let next = (|| -> Result<PathBuf> {
                        let mut retry = job.clone();
                        retry.settings.encoder = 2;
                        retry.path = files::allocate(job.path.parent().unwrap())?;
                        let _ = tx.send(Notice::Segment(retry.path.clone()));
                        c.warn("Encoder error. Started a new software segment.");
                        c.restart();
                        session::run(&retry, &c)
                    })();
                    message = format!("First segment: {message} • restarted with software encoder");
                    r = next;
                }
                let _ = tx.send(Notice::Saved(r, message));
            });
        }
        if let Some(path) = &self.live {
            if !self.saving && self.ctl.stopped() {
                self.saving = true;
                w.set_saving(true);
                w.set_rec_label(tr(w, "Saving…", "Salvando…").into());
            }
            let phase = self.ctl.phase(self.pending.is_some(), true);
            if phase == qr_core::Phase::Recording && !w.get_active() && !self.saving {
                w.set_active(true);
                if self.s.minimize {
                    self.bar.set_pt(self.s.portuguese);
                    #[cfg(windows)]
                    {
                        self.bar.show()?;
                        if !backend::exclude_controls() {
                            self.bar.hide()?;
                        }
                    }
                    #[cfg(target_os = "macos")]
                    self.bar.show()?;
                    #[cfg(target_os = "linux")]
                    if w.get_mode() == 1 {
                        self.bar.show()?;
                    }
                }
            }
            if !self.saving && w.get_active() {
                let p = phase == qr_core::Phase::Paused;
                w.set_paused(p);
                self.tray.set_paused(p);
                self.bar.set_paused(p);
                w.set_rec_label(
                    if p {
                        tr(w, "Paused", "Pausado")
                    } else {
                        tr(w, "Recording", "Gravando")
                    }
                    .into(),
                );
            }
            let time = timer(self.ctl.elapsed().as_secs());
            w.set_timer(time.clone().into());
            self.bar.set_timer(time.into());
            let bytes = size(path.metadata().map(|m| m.len()).unwrap_or_default());
            w.set_size(bytes.clone().into());
            self.bar.set_size(bytes.into());
            let msg = self.ctl.message();
            if !msg.is_empty() {
                hint(w, msg)
            }
        }
        Ok(())
    }
}
fn dispatch(app: &Rc<RefCell<App>>, w: &Main, action: &str) {
    if let Ok(mut a) = app.try_borrow_mut() {
        if let Err(e) = a.handle(w, action) {
            hint(w, format!("{e:#}"));
            shown(w)
        }
    }
}
fn run() -> Result<()> {
    // Preview runs use defaults and never claim a user's normal instance lock
    // or register their global shortcut.
    let preview = cfg!(debug_assertions)
        && (std::env::var_os("QUARKREC_SNAPSHOT").is_some()
            || (cfg!(windows) && std::env::var_os("QUARKREC_WGC_TEST").is_some()));
    let _lock = if preview {
        None
    } else {
        Some(files::singleton()?)
    };
    let w = Main::new()?;
    let s = if preview {
        Settings::default()
    } else {
        files::read_settings()
    };
    populate(&w, &s);
    let (tx, rx) = channel();
    let tray = RecorderTray::new()?;
    tray.set_pt(s.portuguese);
    let bar = Compact::new()?;
    let selector = Selector::new()?;
    let mut keys = None;
    #[cfg(target_os = "linux")]
    let use_native = !backend::portal();
    #[cfg(not(target_os = "linux"))]
    let use_native = true;
    w.set_portal(!use_native);
    if use_native && !preview {
        keys = GlobalHotKeyManager::new().ok();
    }
    #[cfg(target_os = "linux")]
    if !use_native && !preview {
        let tx = tx.clone();
        thread::spawn(move || {
            let tx2 = tx.clone();
            if let Err(e) = backend::shortcuts(move || {
                let _ = tx2.send(Notice::Shortcut);
            }) {
                let _ = tx.send(Notice::Warning(format!(
                    "Global shortcut unavailable • {e}"
                )));
            }
        });
    }
    let mut a = App {
        request: 0,
        previous: None,
        s,
        sources: vec![],
        mics: vec![],
        items: vec![],
        ctl: Control::default(),
        monitor: Control::default(),
        pending: None,
        live: None,
        saving: false,
        quitting: false,
        tx,
        rx,
        keys,
        key: None,
        tray,
        bar,
        selector,
        clipboard: None,
    };
    w.set_mics(strings(std::iter::once(
        tr(&w, "Default", "Padrão").to_string(),
    )));
    w.set_mic_index(if a.s.microphone_device.is_empty() {
        0
    } else {
        -1
    });
    read_ui(&w, &mut a.s, &[]);
    if !preview {
        w.set_recover(!files::pending(&files::folder(&a.s)).is_empty());
        if let Err(e) = a.set_key() {
            hint(&w, e)
        }
    }
    a.load_sources(&w);
    let app = Rc::new(RefCell::new(a));
    macro_rules! bind {
        ($obj:expr) => {{
            let weak = Rc::downgrade(&app);
            let win = w.as_weak();
            $obj.on_action(move |action| {
                if let (Some(app), Some(w)) = (weak.upgrade(), win.upgrade()) {
                    if !preview
                        || matches!(
                            action.as_str(),
                            "region" | "cancel-region" | "source" | "select" | "item"
                        )
                    {
                        dispatch(&app, &w, &action)
                    }
                }
            });
        }};
    }
    bind!(w);
    bind!(app.borrow().bar);
    bind!(app.borrow().tray);
    let weak = Rc::downgrade(&app);
    let win = w.as_weak();
    app.borrow().selector.on_chosen(move |x, y, width, height| {
        if let (Some(a), Some(w)) = (weak.upgrade(), win.upgrade()) {
            let a = a.borrow();
            let _ = a.selector.hide();
            shown(&w);
            if let Some(src) = a.sources.get(w.get_source_index() as usize) {
                let px =
                    |v: f32, dim: u32| ((v.clamp(0., 1.) * dim as f32) as u32).to_string().into();
                w.set_crop_x(px(x, src.width));
                w.set_crop_y(px(y, src.height));
                w.set_crop_w(px(width, src.width));
                w.set_crop_h(px(height, src.height));
            }
        }
    });
    let sel = app.borrow().selector.as_weak();
    let win = w.as_weak();
    app.borrow().selector.on_cancel(move || {
        if let Some(s) = sel.upgrade() {
            let _ = s.hide();
        }
        if let Some(w) = win.upgrade() {
            shown(&w);
        }
    });
    let win = w.as_weak();
    app.borrow().bar.window().on_close_requested(move || {
        if let Some(w) = win.upgrade() {
            shown(&w)
        }
        slint::CloseRequestResponse::HideWindow
    });
    let weak = Rc::downgrade(&app);
    let win = w.as_weak();
    w.window().on_close_requested(move || {
        if let (Some(a), Some(w)) = (weak.upgrade(), win.upgrade()) {
            dispatch(&a, &w, "quit")
        }
        slint::CloseRequestResponse::KeepWindowShown
    });
    let ticker = Timer::default();
    let win = w.as_weak();
    let weak = Rc::downgrade(&app);
    ticker.start(TimerMode::Repeated, Duration::from_millis(120), move || {
        if let (Some(a), Some(w)) = (weak.upgrade(), win.upgrade()) {
            if let Ok(mut a) = a.try_borrow_mut() {
                if let Err(e) = a.tick(&w) {
                    hint(&w, format!("{e:#}"));
                    shown(&w)
                }
            }
        }
    });
    w.show()?;
    if !preview {
        let _ = app.borrow().tray.show();
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--benchmark-idle")) {
        Timer::single_shot(Duration::from_secs(12), || {
            let _ = slint::quit_event_loop();
        });
    }
    #[cfg(all(windows, debug_assertions))]
    if let Some(out) = std::env::var_os("QUARKREC_WGC_TEST") {
        let out = PathBuf::from(out);
        // The self-test only records this process. Reflect its real clock and
        // pause state without starting a second capture via the UI.
        w.set_dark(true);
        w.set_pt(false);
        let demo = w.as_weak();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(1));
            let test = (|| -> Result<()> {
                let source = backend::own_source()?;
                for mode in [0, 2] {
                    let ctl = Control::default();
                    let stop = ctl.clone();
                    let job = Job {
                        source: source.clone(),
                        path: files::allocate(&out)?,
                        settings: Settings {
                            encoder: mode,
                            frame_rate: 30,
                            ..Default::default()
                        },
                        crop: if mode == 2 {
                            Crop {
                                x: 24,
                                y: 24,
                                width: 240,
                                height: 240,
                            }
                        } else {
                            Crop::default()
                        },
                    };
                    thread::spawn(move || {
                        let t = Instant::now();
                        while !stop.running() && t.elapsed().as_secs() < 15 {
                            thread::sleep(Duration::from_millis(100))
                        }
                        thread::sleep(Duration::from_millis(1700));
                        stop.toggle();
                        thread::sleep(Duration::from_millis(500));
                        stop.toggle();
                        thread::sleep(Duration::from_millis(2400));
                        stop.stop();
                    });
                    let view = demo.clone();
                    let watch = ctl.clone();
                    let path = job.path.clone();
                    thread::spawn(move || {
                        while !watch.stopped() {
                            let showing = watch.running() && watch.elapsed().as_millis() > 650;
                            let time = timer(watch.elapsed().as_secs());
                            let bytes = size(path.metadata().map(|v| v.len()).unwrap_or_default());
                            let paused = watch.paused();
                            let _ = view.upgrade_in_event_loop(move |w| {
                                w.set_busy(showing);
                                w.set_active(showing);
                                w.set_paused(paused);
                                w.set_timer(time.into());
                                w.set_size(bytes.into());
                                w.set_rec_label(if paused { "Paused" } else { "Recording" }.into());
                            });
                            thread::sleep(Duration::from_millis(80));
                        }
                    });
                    let result = session::run(&job, &ctl);
                    eprintln!("mode={mode} {result:?} {}", ctl.message());
                    result?;
                }
                Ok(())
            })();
            eprintln!("WGC self-test {test:?}");
            let _ = slint::quit_event_loop();
        });
    }
    #[cfg(debug_assertions)]
    let _qa = qa::attach(&w);
    slint::run_event_loop()?;
    app.borrow().monitor.stop();
    Ok(())
}
fn main() {
    if let Err(err) = run() {
        eprintln!("QuarkRec: {err:#}");
        #[cfg(debug_assertions)]
        if std::env::var_os("QUARKREC_WGC_TEST").is_some()
            || std::env::var_os("QUARKREC_SNAPSHOT").is_some()
        {
            std::process::exit(1);
        }
        let _ = rfd::MessageDialog::new()
            .set_title("QuarkRec")
            .set_description(format!("{err:#}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}
#[cfg(debug_assertions)]
mod qa {
    use super::*;
    fn click(w: &Main, x: f32, y: f32) {
        use slint::platform::{PointerEventButton, WindowEvent};
        let position = slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            w.window().dispatch_event(event);
        }
    }
    fn key(w: &Main, k: slint::platform::Key) {
        use slint::platform::WindowEvent;
        let text: SharedString = k.into();
        w.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        w.window().dispatch_event(WindowEvent::KeyReleased { text });
    }
    pub fn attach(w: &Main) -> Option<Timer> {
        let dir = std::env::var_os("QUARKREC_SNAPSHOT").map(PathBuf::from)?;
        w.set_dark(true);
        w.set_pt(false);
        w.set_folder("Videos / Screen Recordings".into());
        let win = w.as_weak();
        let t = Timer::default();
        let mut n = 0;
        t.start(TimerMode::Repeated, Duration::from_millis(650), move || {
            let Some(w) = win.upgrade() else { return };
            if let Ok(b) = w.window().take_snapshot() {
                let path = dir.join(format!("{n}-{}-{}.rgba", b.width(), b.height()));
                let _ = std::fs::write(path, b.as_bytes());
            }
            n += 1;
            match n {
                1 => w.set_dark(false),
                2 => {
                    w.set_dark(true);
                    w.set_page(1);
                }
                3 => {
                    w.set_pt(true);
                    w.set_page(3);
                }
                4 => {
                    w.set_page(1);
                    w.set_section(1);
                    w.set_mic(true);
                }
                5 => w.set_section(2),
                6 => {
                    w.set_page(2);
                    w.set_pt(false);
                }
                7 => {
                    w.set_files(strings(
                        [
                            "Screen recording.mp4",
                            "Design review.mp4",
                            "QuarkRec-1797191045002-16680.mp4",
                        ]
                        .map(str::to_owned)
                        .into_iter(),
                    ));
                    w.set_item(0);
                    w.set_selected("Screen recording.mp4".into());
                    w.set_details("2026-12-13  16:00   ·   00:04:32   ·   38.2 MB".into());
                }
                8 => {
                    w.set_page(0);
                    w.set_busy(true);
                    w.set_active(true);
                    w.set_timer("00:04:32".into());
                    w.set_size("38.2 MB".into());
                    w.set_rec_label("Recording".into());
                }
                9 => {
                    w.set_paused(true);
                    w.set_rec_label("Paused".into());
                }
                10 => {
                    w.set_busy(false);
                    w.set_pt(true);
                    w.set_recover(true);
                    w.set_testing(true);
                    w.set_level(26);
                    w.set_status("O microfone foi desconectado.".into());
                }
                11 => {
                    w.set_active(false);
                    w.set_paused(false);
                    w.set_recover(false);
                    w.set_status("".into());
                    w.set_testing(false);
                    w.set_mic(false);
                    w.set_pt(false);
                    w.set_section(0);
                    w.set_page(1);
                }
                12 => click(&w, 260., 150.),
                13 => {
                    key(&w, slint::platform::Key::DownArrow);
                    key(&w, slint::platform::Key::Return);
                }
                14 => {
                    assert_eq!(w.get_resolution(), 4);
                    eprintln!(
                        "Video selection after clicking the field and pressing down: {}",
                        w.get_resolution()
                    );
                    click(&w, 193., 99.);
                }
                15 => {
                    assert_eq!(w.get_section(), 1);
                    w.set_page(0);
                }
                16 => click(&w, 327., 105.),
                17 => {
                    assert_eq!(w.get_page(), 3);
                    w.set_crop_w("48".into());
                    click(&w, 40., 40.);
                }
                _ => {
                    assert_eq!(w.get_mode(), 0);
                    assert_eq!(w.get_page(), 0);
                    assert_eq!(w.get_crop_w().as_str(), "640");
                    eprintln!("Preview navigation and region cancellation passed");
                    let _ = slint::quit_event_loop();
                }
            }
        });
        Some(t)
    }
}
