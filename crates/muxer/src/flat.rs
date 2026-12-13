//! Convert a completed, native fragmented capture to indexed MP4 in place.
//! Media bytes never move. After persisting the replacement sample tables,
//! one extended mdat header hides the fragment headers, preserving offsets.
//! Files that already have sample tables or unsupported layouts stay as-is.
use anyhow::{Context, Result, ensure};
use mp4_atom::{
    Co64, CttsEntry, Edts, Elst, ElstEntry, FixedPoint, Header, Moof, Moov, ReadFrom, StscEntry,
    Stss, StszSamples, SttsEntry, WriteTo,
};
use std::{
    fs::OpenOptions,
    io::{BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};

fn movie(input: &mut (impl Read + Seek), end: u64) -> Result<(u64, Vec<u8>)> {
    let mut init = None::<Moov>;
    let mut start = 0;
    let mut count = 0usize;
    let mut implicit = 0;
    while input.stream_position()? < end {
        let pos = input.stream_position()?;
        let head = Header::read_from(input)?;
        let len = head.size.context("Open-ended atom")? as u64;
        let next = input
            .stream_position()?
            .checked_add(len)
            .context("Bad atom")?;
        ensure!(next <= end, "Truncated atom");
        let kind: [u8; 4] = head.kind.into();
        match &kind {
            b"moov" => {
                ensure!(init.is_none() && len < 16_777_216, "Unexpected MP4 header");
                start = pos;
                input.seek(SeekFrom::Start(pos))?;
                let mut m = Moov::read_from(input)?;
                ensure!(
                    m.mvex.is_some() && !m.trak.is_empty() && m.mvhd.timescale != 0,
                    "Not fragmented"
                );
                for track in &mut m.trak {
                    let tab = &mut track.mdia.minf.stbl;
                    ensure!(
                        tab.stts.entries.is_empty() && track.mdia.mdhd.timescale != 0,
                        "Already indexed"
                    );
                    tab.stco = None;
                    tab.co64 = Some(Co64::default());
                    tab.stss = Some(Stss::default());
                    tab.stsz.samples = StszSamples::default();
                    tab.ctts = Some(Default::default());
                    track.mdia.mdhd.duration = 0;
                }
                init = Some(m);
            }
            b"moof" => {
                ensure!(len < 16_777_216, "Oversized fragment");
                let m = init.as_mut().context("Missing initialization")?;
                input.seek(SeekFrom::Start(pos))?;
                let fragment = parse_fragment(input, (next - pos) as usize)?;
                for (i, part) in fragment.traf.into_iter().enumerate() {
                    let h = part.tfhd;
                    let id = h.track_id;
                    let t = m
                        .trak
                        .iter_mut()
                        .find(|t| t.tkhd.track_id == id)
                        .context("Unknown track")?;
                    let defaults = m
                        .mvex
                        .as_ref()
                        .unwrap()
                        .trex
                        .iter()
                        .find(|x| x.track_id == id)
                        .context("Track defaults")?;
                    let st = &mut t.mdia.minf.stbl;
                    let StszSamples::Different { sizes } = &mut st.stsz.samples else {
                        unreachable!()
                    };
                    let offsets = &mut st.co64.as_mut().unwrap().entries;
                    let base = h
                        .base_data_offset
                        .unwrap_or(if h.default_base_is_moof || i == 0 {
                            pos
                        } else {
                            implicit
                        });
                    implicit = base;
                    for run in part.trun {
                        let n = run.samples.len();
                        if n == 0 {
                            continue;
                        }
                        count = count.checked_add(n).context("Too many samples")?;
                        ensure!(count <= 12_000_000, "Keep long recording fragmented");
                        if let Some(d) = run.data_offset {
                            implicit = base
                                .checked_add_signed(d as i64)
                                .context("Invalid offset")?;
                        }
                        ensure!(implicit >= next && implicit < end, "Invalid media offset");
                        offsets.push(implicit);
                        let desc = h
                            .sample_description_index
                            .unwrap_or(defaults.default_sample_description_index);
                        if !st.stsc.entries.last().is_some_and(|last| {
                            last.samples_per_chunk == n as u32
                                && last.sample_description_index == desc
                        }) {
                            st.stsc.entries.push(StscEntry {
                                first_chunk: offsets.len() as u32,
                                samples_per_chunk: n as u32,
                                sample_description_index: desc,
                            });
                        }
                        for sample in run.samples.iter() {
                            let size = sample
                                .size
                                .or(h.default_sample_size)
                                .unwrap_or(defaults.default_sample_size);
                            let dur = sample
                                .duration
                                .or(h.default_sample_duration)
                                .unwrap_or(defaults.default_sample_duration);
                            let flags = sample
                                .flags
                                .or(h.default_sample_flags)
                                .unwrap_or(defaults.default_sample_flags);
                            ensure!(dur > 0 && size > 0, "Missing sample size or duration");
                            implicit = implicit.checked_add(size as u64).context("Overflow")?;
                            ensure!(implicit <= end, "Sample outside file");
                            t.mdia.mdhd.duration += dur as u64;
                            sizes.push(size);
                            if flags & 0x10000 == 0 {
                                st.stss.as_mut().unwrap().entries.push(sizes.len() as u32)
                            }
                            if let Some(last) =
                                st.stts.entries.last_mut().filter(|x| x.sample_delta == dur)
                            {
                                last.sample_count += 1
                            } else {
                                st.stts.entries.push(SttsEntry {
                                    sample_count: 1,
                                    sample_delta: dur,
                                })
                            }
                            let ct = &mut st.ctts.as_mut().unwrap().entries;
                            let cts = sample.cts.unwrap_or(0);
                            if let Some(last) = ct.last_mut().filter(|x| x.sample_offset == cts) {
                                last.sample_count += 1
                            } else {
                                ct.push(CttsEntry {
                                    sample_count: 1,
                                    sample_offset: cts,
                                })
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        input.seek(SeekFrom::Start(next))?;
    }
    let mut m = init.context("Missing movie")?;
    m.mvex = None;
    m.mvhd.duration = 0;
    for t in &mut m.trak {
        let st = &mut t.mdia.minf.stbl;
        let StszSamples::Different { sizes } = &st.stsz.samples else {
            unreachable!()
        };
        ensure!(!sizes.is_empty(), "Missing samples");
        if st
            .stss
            .as_ref()
            .is_some_and(|s| s.entries.len() == sizes.len() || s.entries.is_empty())
        {
            st.stss = None;
        }
        let ct = st.ctts.as_ref().unwrap();
        let delay = ct.entries[0].sample_offset.max(0) as u64;
        if ct.entries.iter().all(|x| x.sample_offset == 0) {
            st.ctts = None;
        }
        let duration = t
            .mdia
            .mdhd
            .duration
            .checked_mul(m.mvhd.timescale as u64)
            .context("Oversized duration")?
            / t.mdia.mdhd.timescale as u64;
        t.tkhd.duration = duration;
        m.mvhd.duration = m.mvhd.duration.max(duration);
        t.edts = if delay == 0 {
            None
        } else {
            Some(Edts {
                elst: Some(Elst {
                    entries: vec![ElstEntry {
                        segment_duration: duration,
                        media_time: Some(delay),
                        media_rate: FixedPoint::new(1, 0),
                    }],
                }),
            })
        };
    }
    let mut bytes = Vec::new();
    m.write_to(&mut bytes)?;
    let verified = Moov::read_from(&mut bytes.as_slice())?;
    ensure!(
        verified.trak.len() == m.trak.len(),
        "Invalid regenerated index"
    );
    Ok((start, bytes))
}
pub fn finalize(path: &Path) -> Result<bool> {
    let mut f = OpenOptions::new().read(true).write(true).open(path)?;
    let end = f.metadata()?.len();
    let (start, index) = match movie(&mut BufReader::new(&mut f), end) {
        Ok(m) => m,
        Err(e) => {
            #[cfg(debug_assertions)]
            eprintln!("Preserved native MP4: {e:#}");
            let _ = e;
            return Ok(false);
        }
    };
    let mut prev = [0u8; 16];
    f.seek(SeekFrom::Start(start))?;
    f.read_exact(&mut prev)?;
    let mut header = *b"\0\0\0\x01mdat\0\0\0\0\0\0\0\0";
    header[8..].copy_from_slice(&(end - start).to_be_bytes());
    f.seek(SeekFrom::End(0))?;
    if let Err(e) = f.write_all(&index).and_then(|_| f.sync_all()) {
        f.set_len(end)?;
        return Err(e.into());
    }
    f.seek(SeekFrom::Start(start))?;
    if let Err(e) = f.write_all(&header).and_then(|_| f.sync_all()) {
        f.seek(SeekFrom::Start(start))?;
        f.write_all(&prev)?;
        f.set_len(end)?;
        f.sync_all()?;
        return Err(e.into());
    }
    Ok(true)
}

// Windows' fragmented sink sometimes pads tfhd with four unflagged zero
// bytes. Decode a normalized scratch copy, leaving all file offsets unchanged.
fn parse_fragment(reader: &mut impl Read, size: usize) -> Result<Moof> {
    let mut raw = vec![0; size];
    reader.read_exact(&mut raw)?;
    if let Ok(m) = Moof::read_from(&mut raw.as_slice()) {
        return Ok(m);
    }
    let u32at = |s: &[u8], i: usize| -> u32 { u32::from_be_bytes(s[i..i + 4].try_into().unwrap()) };
    let mut cursor = 8;
    while cursor + 8 <= raw.len() {
        let n = u32at(&raw, cursor) as usize;
        ensure!(n >= 8 && cursor + n <= raw.len(), "Bad fragment child");
        if &raw[cursor + 4..cursor + 8] == b"traf" && n >= 36 {
            let tf = cursor + 8;
            if &raw[tf + 4..tf + 8] == b"tfhd" {
                let len = u32at(&raw, tf) as usize;
                let flags = u32at(&raw, tf + 8);
                let needed =
                    16 + 8 * ((flags & 1) as usize) + 4 * ((flags & 0x3a).count_ones() as usize);
                ensure!(len >= needed && tf + len <= cursor + n, "Bad track header");
                if len > needed {
                    ensure!(
                        raw[tf + needed..tf + len].iter().all(|b| *b == 0),
                        "Unexpected track header extension"
                    );
                    raw.drain(tf + needed..tf + len);
                    raw[tf..tf + 4].copy_from_slice(&(needed as u32).to_be_bytes());
                    raw[cursor..cursor + 4]
                        .copy_from_slice(&((n + needed - len) as u32).to_be_bytes());
                    cursor += n + needed - len;
                    continue;
                }
            }
        }
        cursor += n;
    }
    let n = raw.len() as u32;
    raw[..4].copy_from_slice(&n.to_be_bytes());
    Ok(Moof::read_from(&mut raw.as_slice())?)
}
