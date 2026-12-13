//! Media Foundation stays on its own MTA worker. All buffers handed to WriteSample
//! are owned by MF or retain the input D3D texture through COM.
use anyhow::{Context, Result};
use qr_core::Settings;
use std::path::Path;
use windows::{
    Win32::{Graphics::Direct3D11::*, Media::MediaFoundation::*, System::Com::*},
    core::{GUID, HSTRING, Interface},
};

pub struct Runtime;
impl Runtime {
    pub fn init() -> Result<Self> {
        // SAFETY: only called on a fresh recorder worker, balanced by Drop.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            MFStartup(MF_VERSION, 0)?;
        }
        Ok(Self)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize()
        }
    }
}

pub struct Sink {
    writer: IMFSinkWriter,
    video: u32,
    audio: Option<u32>,
    _manager: Option<IMFDXGIDeviceManager>,
    finished: bool,
}
fn media(major: &GUID, sub: &GUID) -> Result<IMFMediaType> {
    // SAFETY: Media Foundation initialized, returned COM reference remains owned.
    unsafe {
        let m = MFCreateMediaType()?;
        m.SetGUID(&MF_MT_MAJOR_TYPE, major)?;
        m.SetGUID(&MF_MT_SUBTYPE, sub)?;
        Ok(m)
    }
}
fn video(sub: &GUID, w: u32, h: u32, fps: u32) -> Result<IMFMediaType> {
    let m = media(&MFMediaType_Video, sub)?;
    unsafe {
        m.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        m.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
        m.SetUINT64(&MF_MT_FRAME_RATE, (fps as u64) << 32 | 1)?;
        m.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
    }
    Ok(m)
}
fn audio(aac: bool) -> Result<IMFMediaType> {
    let m = media(
        &MFMediaType_Audio,
        if aac {
            &MFAudioFormat_AAC
        } else {
            &MFAudioFormat_PCM
        },
    )?;
    unsafe {
        m.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        m.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48000)?;
        m.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        m.SetUINT32(
            &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
            if aac { 20000 } else { 192000 },
        )?;
        if !aac {
            m.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        }
    }
    Ok(m)
}
fn memory(bytes: &[u8]) -> Result<IMFMediaBuffer> {
    // SAFETY: allocate exactly bytes.len(), unlock once before MF takes the sample.
    let len = u32::try_from(bytes.len())?;
    unsafe {
        let b = MFCreateMemoryBuffer(len)?;
        let mut dst = std::ptr::null_mut();
        b.Lock(&mut dst, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        b.Unlock()?;
        b.SetCurrentLength(len)?;
        Ok(b)
    }
}
impl Sink {
    pub fn create(
        path: &Path,
        s: &Settings,
        w: u32,
        h: u32,
        device: Option<&ID3D11Device>,
        hardware: bool,
    ) -> Result<Self> {
        let (ow, oh, bits) = qr_encoder::output(s, w, h);
        // SAFETY: typed attributes and D3D manager live through BeginWriting. The
        // selected writer owns all encoders and the output stream until Finalize.
        unsafe {
            let mut attr = None;
            MFCreateAttributes(&mut attr, 6)?;
            let attr = attr.unwrap();
            attr.SetGUID(
                &MF_TRANSCODE_CONTAINERTYPE,
                &MFTranscodeContainerType_FMPEG4,
            )?;
            attr.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, hardware as u32)?;
            let mut manager = None;
            if let Some(d) = device {
                let mut token = 0;
                MFCreateDXGIDeviceManager(&mut token, &mut manager)
                    .context("MFCreateDXGIDeviceManager")?;
                let m = manager.as_ref().unwrap();
                m.ResetDevice(d, token).context("ResetDevice")?;
                attr.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, m)?;
            }
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attr)
                .context("Creating fragmented MP4")?;
            let out = video(&MFVideoFormat_H264, ow, oh, s.frame_rate)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bits)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            let v = writer.AddStream(&out)?;
            let a = if s.audio() {
                Some(writer.AddStream(&audio(true)?)?)
            } else {
                None
            };
            let rgb = if device.is_some() {
                video(&MFVideoFormat_NV12, ow, oh, s.frame_rate)?
            } else {
                let m = video(&MFVideoFormat_RGB32, w, h, s.frame_rate)?;
                m.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4)?;
                m
            };
            writer
                .SetInputMediaType(v, &rgb, None)
                .context("Configuring H.264 input")?;
            if let Some(i) = a {
                writer
                    .SetInputMediaType(i, &audio(false)?, None)
                    .context("Configuring AAC input")?;
            }
            writer.BeginWriting().context("Starting encoder")?;
            Ok(Self {
                writer,
                video: v,
                audio: a,
                _manager: manager,
                finished: false,
            })
        }
    }
    fn write(&self, stream: u32, b: &IMFMediaBuffer, pts: i64, duration: i64) -> Result<()> {
        unsafe {
            let sample = MFCreateSample()?;
            sample.AddBuffer(b)?;
            sample.SetSampleTime(pts)?;
            sample.SetSampleDuration(duration)?;
            self.writer
                .WriteSample(stream, &sample)
                .context("Writing encoded sample")?;
        }
        Ok(())
    }
    pub fn pixels(&self, bytes: &[u8], t: i64, dt: i64) -> Result<()> {
        self.write(self.video, &memory(bytes)?, t, dt)
    }
    pub fn texture(&self, x: &ID3D11Texture2D, t: i64, dt: i64) -> Result<()> {
        // SAFETY: WGC frames are copied to immutable, device-matched NV12 textures.
        unsafe {
            let b = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, x, 0, false)?;
            let twod: IMF2DBuffer = b.cast()?;
            b.SetCurrentLength(twod.GetContiguousLength().context("GPU buffer size")?)
                .context("GPU buffer length")?;
            self.write(self.video, &b, t, dt)
        }
    }
    pub fn pcm(&self, pcm: &[i16], start: u64) -> Result<()> {
        if let Some(i) = self.audio {
            // SAFETY: Windows is little endian. This immutable byte view shares the slice lifetime.
            let bytes = unsafe {
                std::slice::from_raw_parts(pcm.as_ptr().cast::<u8>(), std::mem::size_of_val(pcm))
            };
            self.write(
                i,
                &memory(bytes)?,
                (start * 10_000_000 / 48000) as i64,
                (pcm.len() as i64 * 5_000_000 / 48000).max(1),
            )?;
        }
        Ok(())
    }
    pub fn finish(&mut self) -> Result<()> {
        self.finished = true;
        unsafe { self.writer.Finalize().context("Finalizing MP4") }
    }
}
impl Drop for Sink {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.finish();
        }
    }
}

#[test]
fn synthetic() -> Result<()> {
    let _rt = Runtime::init()?;
    let dir = std::env::temp_dir();
    let path = dir.join(format!("qr-synthetic-test-{}.mp4", std::process::id()));
    let s = Settings {
        microphone: true,
        ..Default::default()
    };
    let mut enc = Sink::create(&path, &s, 640, 360, None, false)?;
    let mut bgra = vec![50; 640 * 360 * 4];
    for n in 0..150i64 {
        // Synchronized flashes and 1 kHz pulses at seconds 1, 2, 3 and 4.
        let pulse = n > 0 && n % 30 == 0;
        bgra.fill(if pulse { 235 } else { 30 });
        let mut audio = [0i16; 3200];
        if pulse {
            for (k, frame) in audio.chunks_exact_mut(2).enumerate() {
                frame.fill((12000. * (std::f64::consts::TAU * k as f64 / 48.).sin()) as i16);
            }
        }
        enc.pixels(&bgra, n * 10_000_000 / 30, 10_000_000 / 30)?;
        enc.pcm(&audio, n as u64 * 1600)?;
    }
    enc.finish()?;
    drop(enc);
    assert!(std::fs::metadata(&path)?.len() > 500);
    let all = std::fs::read(&path)?;
    let partial = path.with_extension("partial.mp4");
    let dest = path.with_extension("recovered.mp4");
    std::fs::write(&partial, &all[..all.len() * 3 / 4])?;
    assert!(qr_muxer::index(&partial)?.fragments > 0);
    let n = qr_muxer::recover(&partial, &dest)?;
    assert!(n < all.len() as u64);
    assert_eq!(std::fs::read(&partial)?, &all[..all.len() * 3 / 4]);
    assert!(qr_muxer::finalize(&dest)?);
    assert!(qr_muxer::finalize(&path)?);
    assert!(!qr_muxer::finalize(&path)?);
    assert_eq!(qr_muxer::index(&path)?.fragments, 0);
    println!("{}", path.display());
    Ok(())
}

#[test]
#[ignore = "long-running Windows encoder suite"]
fn hundred_takes() -> Result<()> {
    let _rt = Runtime::init()?;
    let dir = std::env::temp_dir().join(format!("quarkrec-repeats-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    for i in 0..100 {
        let path = dir.join(format!("take-{i}.mp4"));
        let s = Settings {
            frame_rate: 30,
            microphone: i % 2 == 0,
            ..Default::default()
        };
        let mut enc = Sink::create(&path, &s, 320, 180, None, false)?;
        let bgra = vec![(i * 2) as u8; 320 * 180 * 4];
        for n in 0..30i64 {
            enc.pixels(&bgra, n * 10_000_000 / 30, 10_000_000 / 30)?;
            if s.microphone {
                enc.pcm(&[0; 3200], n as u64 * 1600)?;
            }
        }
        enc.finish()?;
        drop(enc);
        assert!(std::fs::metadata(&path)?.len() > 500);
    }
    println!("100 takes in {}", dir.display());
    Ok(())
}
