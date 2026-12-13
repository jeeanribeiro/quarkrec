//! Native muxers append fragments. Only scan headers, never load media payloads.
use anyhow::{Result, ensure};
use mp4_atom::{Header, ReadFrom};
use std::{
    fs::{File, OpenOptions},
    io::{BufReader, Seek, SeekFrom, Write},
    path::Path,
};

#[derive(Default, Debug)]
pub struct Index {
    pub scanned: u64,
    pub committed: u64,
    pub fragments: u64,
    init: bool,
    pending: bool,
    media: bool,
}
impl Index {
    pub fn advance(&mut self, file: &File) -> Result<()> {
        let end = file.metadata()?.len();
        if end < self.scanned {
            *self = Self::default()
        }
        let mut r = BufReader::new(file);
        r.seek(SeekFrom::Start(self.scanned))?;
        while self.scanned + 8 <= end {
            let Ok(header) = Header::read_from(&mut r) else {
                break;
            };
            let Some(n) = header.size else { break };
            let Some(next) = r.stream_position()?.checked_add(n as u64) else {
                break;
            };
            if next > end {
                break;
            }
            let name: [u8; 4] = header.kind.into();
            match &name {
                b"moov" if n > 0 => {
                    self.init = true;
                    if self.media && !self.pending {
                        self.committed = next
                    }
                }
                b"moof" if self.init => self.pending = true,
                b"mdat" if n > 0 => {
                    self.media = true;
                    if self.init {
                        if self.pending {
                            self.fragments += 1
                        }
                        self.committed = next;
                        self.pending = false;
                    }
                }
                b"mfra" if self.committed > 0 => self.committed = next,
                _ => {}
            }
            self.scanned = next;
            r.seek(SeekFrom::Start(next))?;
        }
        Ok(())
    }
}
pub fn index(path: &Path) -> Result<Index> {
    let mut i = Index::default();
    i.advance(&File::open(path)?)?;
    Ok(i)
}
/// Never alter the crashed file. A second interruption leaves the original available.
pub fn recover(path: &Path, dest: &Path) -> Result<u64> {
    let n = index(path)?.committed;
    ensure!(n > 0, "No complete MP4 fragments yet");
    use std::io::Read;
    let mut input = File::open(path)?.take(n);
    let mut out = OpenOptions::new().write(true).create_new(true).open(dest)?;
    let copied = std::io::copy(&mut input, &mut out)?;
    ensure!(n == copied, "Short read");
    out.flush()?;
    out.sync_all()?;
    Ok(n)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn truncate() {
        let p = std::env::temp_dir().join(format!("qr-index-{}.test", std::process::id()));
        let q = p.with_extension("copy");
        let _ = std::fs::remove_file(&q);
        let mut file = File::create(&p).unwrap();
        for kind in [b"ftyp", b"moov", b"moof", b"mdat", b"moof"] {
            file.write_all(&12u32.to_be_bytes()).unwrap();
            file.write_all(kind).unwrap();
            file.write_all(&[1, 2, 3, 4]).unwrap();
        }
        file.write_all(b"\0\0\0\x30mdatbad").unwrap();
        drop(file);
        let i = index(&p).unwrap();
        assert_eq!(i.fragments, 1);
        assert_eq!(i.committed, 48);
        assert_eq!(recover(&p, &q).unwrap(), 48);
        assert!(recover(&p, &q).is_err());
        assert!(std::fs::metadata(&p).unwrap().len() > 48);
        for f in [p, q] {
            std::fs::remove_file(f).unwrap();
        }
    }
}

mod flat;
pub use flat::finalize;
