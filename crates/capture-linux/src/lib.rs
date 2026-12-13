#![cfg(target_os = "linux")]
use anyhow::{Context, Result, bail, ensure};
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use gst::prelude::*;
use gstreamer as gst;
use qr_core::{Control, Job, Settings, Source};
use std::os::fd::AsRawFd;
use x11rb::{
    connection::Connection,
    protocol::{randr::ConnectionExt as RandrExt, xproto::*},
};

pub fn portal() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some() || std::path::Path::new("/.flatpak-info").exists()
}
pub fn sources(window: bool) -> Result<Vec<Source>> {
    if portal() {
        return Ok(vec![Source {
            name: "System picker · PipeWire".into(),
            window,
            ..Default::default()
        }]);
    }
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    if !window {
        let info = conn.randr_get_monitors(root, true)?.reply()?;
        return Ok(info
            .monitors
            .iter()
            .enumerate()
            .map(|(i, m)| Source {
                id: ((m.x as u16 as u64) << 16) | m.y as u16 as u64,
                name: format!("Display {} · {} × {}", i + 1, m.width, m.height),
                window: false,
                width: m.width.into(),
                height: m.height.into(),
            })
            .collect());
    }
    let atom = |s: &[u8]| -> Result<u32> { Ok(conn.intern_atom(false, s)?.reply()?.atom) };
    let list = conn
        .get_property(
            false,
            root,
            atom(b"_NET_CLIENT_LIST")?,
            AtomEnum::WINDOW,
            0,
            4096,
        )?
        .reply()?;
    let title = atom(b"_NET_WM_NAME")?;
    let mut out = Vec::new();
    for id in list.value32().into_iter().flatten() {
        let Ok(g) = conn.get_geometry(id)?.reply() else {
            continue;
        };
        let Ok(t) = conn
            .get_property(false, id, title, AtomEnum::ANY, 0, 512)?
            .reply()
        else {
            continue;
        };
        let name = String::from_utf8_lossy(&t.value).to_string();
        if name.is_empty() || name.starts_with("QuarkRec") {
            continue;
        }
        out.push(Source {
            name,
            id: id.into(),
            width: g.width as _,
            height: g.height as _,
            window: true,
        })
    }
    Ok(out)
}
fn init() -> Result<()> {
    gst::init()?;
    Ok(())
}
pub fn microphones() -> Vec<String> {
    if init().is_err() {
        return vec![];
    }
    let monitor = gst::DeviceMonitor::new();
    monitor.add_filter(Some("Audio/Source"), None);
    if monitor.start().is_err() {
        return vec![];
    }
    let devices = monitor
        .devices()
        .iter()
        .filter_map(|d| d.properties()?.get::<String>("device.name").ok())
        .filter(|n| !n.ends_with(".monitor"))
        .collect();
    monitor.stop();
    devices
}
pub fn meter(s: Settings, c: Control) -> Result<()> {
    init()?;
    let pipeline = gst::parse::launch("pulsesrc name=source ! level interval=80000000 ! fakesink")?
        .downcast::<gst::Pipeline>()
        .unwrap();
    if !s.microphone {
        pipeline
            .by_name("source")
            .unwrap()
            .set_property("device", "@DEFAULT_MONITOR@")
    } else if !s.microphone_device.is_empty() {
        pipeline
            .by_name("source")
            .unwrap()
            .set_property("device", &s.microphone_device)
    }
    let _guard = Guard(pipeline.clone());
    pipeline.set_state(gst::State::Playing)?;
    let bus = pipeline.bus().unwrap();
    while !c.stopped() {
        if let Some(m) = bus.timed_pop(gst::ClockTime::from_mseconds(100)) {
            level(&m, &c);
            if let gst::MessageView::Error(e) = m.view() {
                bail!("{}", e.error())
            }
        }
    }
    Ok(())
}
fn level(m: &gst::MessageRef, c: &Control) {
    if let Some(s) = m.structure() {
        if s.name() == "level" {
            if let Ok(v) = s.get::<gst::glib::ValueArray>("peak") {
                if let Some(value) = v.first().and_then(|x| x.get::<f64>().ok()) {
                    c.set_level((100. * 10f64.powf(value / 20.)) as u8);
                }
            }
        }
    }
}
pub fn run(j: &Job, c: &Control) -> Result<()> {
    init()?;
    if !portal() {
        return encode(j, c, None);
    }
    tokio::runtime::Runtime::new()?.block_on(async {
        let p = Screencast::new().await?;
        let session = p.create_session(Default::default()).await?;
        let cursor = if j.settings.cursor {
            CursorMode::EMBEDDED
        } else {
            CursorMode::HIDDEN
        };
        let kind = if j.source.window {
            SourceType::WINDOW
        } else {
            SourceType::MONITOR
        };
        ensure!(
            p.available_source_types().await?.contains(kind),
            "Desktop portal does not support the selected source"
        );
        let mut opt = SelectSourcesOptions::default()
            .set_sources(kind)
            .set_multiple(false);
        if p.available_cursor_modes().await?.contains(cursor) {
            opt = opt.set_cursor_mode(cursor)
        }
        p.select_sources(&session, opt).await?.response()?;
        let response = p
            .start(&session, None, Default::default())
            .await?
            .response()?;
        let stream = response.streams().first().context("No source selected")?;
        let fd = p
            .open_pipe_wire_remote(&session, Default::default())
            .await?;
        let mut local = j.clone();
        if let Some((w, h)) = stream.size() {
            local.source.width = w as _;
            local.source.height = h as _;
        }
        let res = encode(
            &local,
            c,
            Some((fd.as_raw_fd(), stream.pipe_wire_node_id())),
        );
        let _ = session.close().await;
        res
    })
}
fn encode(j: &Job, c: &Control, pipe: Option<(i32, u32)>) -> Result<()> {
    let mut err = anyhow::anyhow!(
        "No H.264 encoder available. Install GStreamer OpenH264 and libav or use the Flatpak."
    );
    for &hw in qr_encoder::attempts(j.settings.encoder) {
        let names: &[&str] = if hw {
            &["vah264enc", "nvh264enc", "vaapih264enc"]
        } else {
            &["x264enc", "openh264enc"]
        };
        for &name in names {
            if gst::ElementFactory::find(name).is_none() {
                continue;
            }
            match record(j, c, pipe, name) {
                Ok(()) => return Ok(()),
                Err(e) if !c.running() && !c.stopped() => err = e,
                Err(e) => return Err(e),
            }
        }
    }
    Err(err)
}
struct Guard(gst::Pipeline);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}
fn record(j: &Job, c: &Control, pipe: Option<(i32, u32)>, enc: &str) -> Result<()> {
    let s = &j.settings;
    let fps = s.frame_rate;
    let source = if let Some((fd, id)) = pipe {
        format!("pipewiresrc fd={fd} path={id} do-timestamp=true")
    } else if j.source.window {
        format!(
            "ximagesrc xid={} use-damage=false show-pointer={}",
            j.source.id, s.cursor
        )
    } else {
        let x = j.source.id >> 16;
        let y = j.source.id & 65535;
        format!(
            "ximagesrc startx={x} starty={y} endx={} endy={} use-damage=false show-pointer={}",
            x + j.source.width as u64 - 1,
            y + j.source.height as u64 - 1,
            s.cursor
        )
    };
    let (w, h) = if j.source.width == 0 {
        (1920, 1080)
    } else {
        (j.source.width, j.source.height)
    };
    let crop = j.crop.checked(w, h)?;
    let (ow, oh, br) = qr_encoder::output(s, crop.width, crop.height);
    let area = if j.crop.width == 0 {
        String::new()
    } else {
        format!(
            "videocrop left={} top={} right={} bottom={} ! ",
            crop.x,
            crop.y,
            w - crop.x - crop.width,
            h - crop.y - crop.height
        )
    };
    let kb = br / 1000;
    let encoder = match enc {
        "vah264enc" => format!("vah264enc bitrate={kb} key-int-max={fps}"),
        "nvh264enc" => format!("nvh264enc bitrate={kb} gop-size={fps}"),
        "vaapih264enc" => format!("vaapih264enc bitrate={kb} keyframe-period={fps}"),
        "x264enc" => {
            format!("x264enc tune=zerolatency speed-preset=veryfast bitrate={kb} key-int-max={fps}")
        }
        _ => format!("openh264enc bitrate={br} gop-size={fps}"),
    };
    let mut description = format!(
        "mp4mux name=mux fragment-duration=1000 ! filesink name=out sync=false {source} ! queue max-size-buffers=3 leaky=downstream ! {area} videorate ! videoscale add-borders=true ! videoconvert ! video/x-raw,width={ow},height={oh},framerate={fps}/1,pixel-aspect-ratio=1/1 ! {encoder} ! h264parse config-interval=-1 ! queue ! mux."
    );
    if s.audio() {
        let aac = if gst::ElementFactory::find("avenc_aac").is_some() {
            "avenc_aac"
        } else {
            "voaacenc"
        };
        description += &format!(
            " audiomixer name=mix ! audioconvert ! audioresample ! audio/x-raw,rate=48000,channels=2 ! level interval=100000000 ! {aac} bitrate=160000 ! aacparse ! queue ! mux."
        );
        if s.microphone {
            description += &format!(
                " pulsesrc name=mic ! queue ! audioconvert ! audioresample ! volume volume={} ! mix.",
                s.mic_volume as f64 / 100.
            );
        }
        if s.system_audio {
            description += &format!(
                " pulsesrc name=desktop ! queue ! audioconvert ! audioresample ! volume volume={} ! mix.",
                s.desktop_volume as f64 / 100.
            );
        }
    }
    let p = gst::parse::launch(&description)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("Pipeline not available"))?;
    let _guard = Guard(p.clone());
    p.by_name("out")
        .unwrap()
        .set_property("location", j.path.to_str().context("Invalid filename")?);
    if let Some(m) = p.by_name("mic") {
        if !s.microphone_device.is_empty() {
            m.set_property("device", &s.microphone_device)
        }
    }
    if let Some(d) = p.by_name("desktop") {
        d.set_property("device", "@DEFAULT_MONITOR@")
    }
    let bus = p.bus().unwrap();
    p.set_state(gst::State::Playing)?;
    let opened = std::time::Instant::now();
    let mut paused = false;
    let mut stopping = None;
    loop {
        if c.stopped() && stopping.is_none() {
            p.set_state(gst::State::Playing)?;
            p.send_event(gst::event::Eos::new());
            stopping = Some(std::time::Instant::now())
        }
        if let Some(t) = stopping {
            ensure!(t.elapsed().as_secs() < 10, "Timeout saving video")
        } else if c.paused() != paused {
            paused = c.paused();
            p.set_state(if paused {
                gst::State::Paused
            } else {
                gst::State::Playing
            })?;
        }
        if !c.running() {
            ensure!(opened.elapsed().as_secs() < 12, "No input video frames");
            if p.current_state() == gst::State::Playing {
                c.start()
            }
        }
        if let Some(m) = bus.timed_pop(gst::ClockTime::from_mseconds(50)) {
            level(&m, c);
            match m.view() {
                gst::MessageView::Eos(_) => break,
                gst::MessageView::Error(e) => {
                    if e.src().is_some_and(|o| o.name().starts_with(enc)) {
                        c.mark_encoder_failed();
                    }
                    bail!("{enc}: {}", e.error())
                }
                _ => {}
            }
        }
    }
    Ok(())
}
pub fn shortcuts(emit: impl Fn() + Send + 'static) -> Result<()> {
    use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
    use futures_util::StreamExt;
    tokio::runtime::Runtime::new()?.block_on(async {
        let p = GlobalShortcuts::new().await?;
        let session = p.create_session(Default::default()).await?;
        let mut events = p.receive_activated().await?;
        p.bind_shortcuts(
            &session,
            &[NewShortcut::new("record", "Start or stop QuarkRec")
                .preferred_trigger("CTRL+SHIFT+r")],
            None,
            Default::default(),
        )
        .await?
        .response()?;
        while events.next().await.is_some() {
            emit()
        }
        Ok(())
    })
}
