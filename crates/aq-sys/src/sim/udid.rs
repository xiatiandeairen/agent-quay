//! 把模拟器数据里写着的一个 UDID 换成另一个。iOS 把自己的 UDID 写进绝对路径，存在数据库、plist 和符号链接里；
//! 副本不换掉它，就会去读写种子的文件。写法有大小写各三种编码：ASCII、UTF-16 小端、大端，长度都不变，可以原地改。

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::FileExt;
use std::path::Path;

use memchr::memmem;

/// 每次读这么多，内存占用与文件大小无关。
const WINDOW: usize = 1 << 20;
/// 相邻两次读重叠的字节：UDID 最长写成 72 字节（UTF-16），少一个字节就保证跨界的那个完整落在其中一次里。
const OVERLAP: usize = 71;

fn forms(udid: &str) -> Vec<Vec<u8>> {
    [udid.to_ascii_uppercase(), udid.to_ascii_lowercase()]
        .iter()
        .flat_map(|t| {
            let wide = |f: fn(u16) -> [u8; 2]| t.encode_utf16().flat_map(f).collect::<Vec<u8>>();
            [t.as_bytes().to_vec(), wide(u16::to_le_bytes), wide(u16::to_be_bytes)]
        })
        .collect()
}

fn named_in(bytes: &[u8], forms: &[Vec<u8>]) -> bool {
    forms.iter().any(|f| memmem::find(bytes, f).is_some())
}

/// 原地替换，返回有没有改动。`to` 与 `from` 等长由 `Swap::new` 保证。
fn replace(bytes: &mut [u8], from: &[Vec<u8>], to: &[Vec<u8>]) -> bool {
    let mut changed = false;
    for (f, t) in from.iter().zip(to) {
        let at: Vec<usize> = memmem::find_iter(bytes, f).collect();
        for i in at {
            if let Some(slot) = bytes.get_mut(i..i + t.len()) {
                slot.copy_from_slice(t);
                changed = true;
            }
        }
    }
    changed
}

fn read_window(f: &File, start: u64) -> io::Result<Vec<u8>> {
    let mut buf = vec![0; WINDOW + OVERLAP];
    let mut n = 0;
    while let Some(rest) = buf.get_mut(n..).filter(|r| !r.is_empty()) {
        match f.read_at(rest, start + n as u64)? {
            0 => break,
            k => n += k,
        }
    }
    buf.truncate(n);
    Ok(buf)
}

/// 找一个 UDID。
pub struct Finder(Vec<Vec<u8>>);

impl Finder {
    pub fn new(udid: &str) -> Finder {
        Finder(forms(udid))
    }

    /// 这个文件的内容，或符号链接指向的路径里，写着它没有。
    pub fn named_by(&self, path: &Path, is_link: bool) -> io::Result<bool> {
        if is_link {
            return Ok(named_in(std::fs::read_link(path)?.as_os_str().as_bytes(), &self.0));
        }
        let f = File::open(path)?;
        let mut start = 0;
        loop {
            let w = read_window(&f, start)?;
            if named_in(&w, &self.0) {
                return Ok(true);
            }
            if w.len() <= WINDOW {
                return Ok(false);
            }
            start += WINDOW as u64;
        }
    }
}

pub struct Swap {
    from: Vec<Vec<u8>>,
    to: Vec<Vec<u8>>,
}

impl Swap {
    pub fn new(from: &str, to: &str) -> Result<Swap, String> {
        if from.len() != to.len() || !from.is_ascii() || !to.is_ascii() {
            return Err(format!("cannot swap {from} for {to}: different lengths"));
        }
        Ok(Swap { from: forms(from), to: forms(to) })
    }

    pub fn apply(&self, path: &Path, is_link: bool) -> io::Result<()> {
        if is_link {
            let mut target = std::fs::read_link(path)?.into_os_string().into_vec();
            if replace(&mut target, &self.from, &self.to) {
                std::fs::remove_file(path)?;
                std::os::unix::fs::symlink(std::ffi::OsString::from_vec(target), path)?;
            }
            return Ok(());
        }
        let f = OpenOptions::new().read(true).write(true).open(path)?;
        let mut start = 0;
        loop {
            let mut w = read_window(&f, start)?;
            if replace(&mut w, &self.from, &self.to) {
                f.write_all_at(&w, start)?;
            }
            if w.len() <= WINDOW {
                return Ok(());
            }
            start += WINDOW as u64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "0A1B2C3D-0000-4000-8000-0123456789AB";
    const B: &str = "FFFFFFFF-1111-4111-9111-CDEFCDEFCDEF";

    #[test]
    fn every_form_is_swapped_and_the_rest_is_untouched() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("f");
        let body = |u: &str| forms(u).join(&b"\x00|\xff"[..]);
        std::fs::write(&p, body(A)).unwrap();
        assert!(Finder::new(A).named_by(&p, false).unwrap());
        Swap::new(A, B).unwrap().apply(&p, false).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), body(B));
        assert!(!Finder::new(A).named_by(&p, false).unwrap());
    }

    #[test]
    fn a_udid_across_two_reads_is_found_and_swapped() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("f");
        for form in 0..6 {
            let len = forms(A)[form].len();
            for before in [len, len - 1, 1, 0] {
                let body = |u: &str| [vec![b'x'; WINDOW - before], forms(u)[form].clone(), vec![b'y'; WINDOW]].concat();
                std::fs::write(&p, body(A)).unwrap();
                assert!(Finder::new(A).named_by(&p, false).unwrap(), "form {form}, {before} bytes before the edge");
                Swap::new(A, B).unwrap().apply(&p, false).unwrap();
                assert!(std::fs::read(&p).unwrap() == body(B), "form {form}, {before} bytes before the edge");
            }
        }
    }

    #[test]
    fn links_are_repointed() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("l");
        std::os::unix::fs::symlink(format!("/Devices/{A}/data/x"), &p).unwrap();
        assert!(Finder::new(A).named_by(&p, true).unwrap());
        Swap::new(A, B).unwrap().apply(&p, true).unwrap();
        assert_eq!(std::fs::read_link(&p).unwrap().to_str().unwrap(), format!("/Devices/{B}/data/x"));
    }

    #[test]
    fn different_lengths_are_refused() {
        assert!(Swap::new(A, "short").is_err());
    }
}
