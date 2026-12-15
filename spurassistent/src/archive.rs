//! Reads the `.scs` archives of the game (HashFS, version 2). Read only.

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::os::windows::fs::FileExt;
use std::path::Path;

const K0: u64 = 0xc3a5_c85c_97cb_3127;
const K1: u64 = 0xb492_b66f_be98_f273;
const K2: u64 = 0x9ae1_6a3b_2f90_404f;
const K3: u64 = 0xc949_d7c7_509e_6557;

fn f64le(s: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(s[i..i + 8].try_into().unwrap())
}

fn f32le(s: &[u8], i: usize) -> u64 {
    u32::from_le_bytes(s[i..i + 4].try_into().unwrap()) as u64
}

fn mix(v: u64) -> u64 {
    v ^ (v >> 47)
}

fn h16(u: u64, v: u64) -> u64 {
    const MUL: u64 = 0x9ddf_ea08_eb38_2d69;
    let a = mix((u ^ v).wrapping_mul(MUL));
    mix((v ^ a).wrapping_mul(MUL)).wrapping_mul(MUL)
}

fn weak(s: &[u8], i: usize, a: u64, b: u64) -> (u64, u64) {
    let (w, x, y, z) = (f64le(s, i), f64le(s, i + 8), f64le(s, i + 16), f64le(s, i + 24));
    let mut a = a.wrapping_add(w);
    let mut b = b.wrapping_add(a).wrapping_add(z).rotate_right(21);
    let c = a;
    a = a.wrapping_add(x).wrapping_add(y);
    b = b.wrapping_add(a.rotate_right(44));
    (a.wrapping_add(z), b.wrapping_add(c))
}

/// CityHash64 in the variant that the game uses to store its paths.
pub fn city(s: &[u8]) -> u64 {
    let n = s.len();
    let len = n as u64;
    match n {
        0 => K2,
        1..=3 => {
            let y = s[0] as u64 + ((s[n >> 1] as u64) << 8);
            let z = len + ((s[n - 1] as u64) << 2);
            mix(y.wrapping_mul(K2) ^ z.wrapping_mul(K3)).wrapping_mul(K2)
        }
        4..=8 => h16(len + (f32le(s, 0) << 3), f32le(s, n - 4)),
        9..=16 => {
            let (a, b) = (f64le(s, 0), f64le(s, n - 8));
            h16(a, b.wrapping_add(len).rotate_right(n as u32)) ^ b
        }
        17..=32 => {
            let a = f64le(s, 0).wrapping_mul(K1);
            let b = f64le(s, 8);
            let c = f64le(s, n - 8).wrapping_mul(K2);
            let d = f64le(s, n - 16).wrapping_mul(K0);
            h16(
                a.wrapping_sub(b).rotate_right(43).wrapping_add(c.rotate_right(30)).wrapping_add(d),
                a.wrapping_add((b ^ K3).rotate_right(20)).wrapping_sub(c).wrapping_add(len),
            )
        }
        33..=64 => {
            let mut z = f64le(s, 24);
            let mut a = f64le(s, 0).wrapping_add(len.wrapping_add(f64le(s, n - 16)).wrapping_mul(K0));
            let mut b = a.wrapping_add(z).rotate_right(52);
            let mut c = a.rotate_right(37);
            a = a.wrapping_add(f64le(s, 8));
            c = c.wrapping_add(a.rotate_right(7));
            a = a.wrapping_add(f64le(s, 16));
            let vf = a.wrapping_add(z);
            let vs = b.wrapping_add(a.rotate_right(31)).wrapping_add(c);
            a = f64le(s, 16).wrapping_add(f64le(s, n - 32));
            z = f64le(s, n - 8);
            b = a.wrapping_add(z).rotate_right(52);
            c = a.rotate_right(37);
            a = a.wrapping_add(f64le(s, n - 24));
            c = c.wrapping_add(a.rotate_right(7));
            a = a.wrapping_add(f64le(s, n - 16));
            let wf = a.wrapping_add(z);
            let ws = b.wrapping_add(a.rotate_right(31)).wrapping_add(c);
            let r = mix(vf.wrapping_add(ws).wrapping_mul(K2).wrapping_add(wf.wrapping_add(vs).wrapping_mul(K0)));
            mix(r.wrapping_mul(K0).wrapping_add(vs)).wrapping_mul(K2)
        }
        _ => {
            let mut x = f64le(s, n - 40);
            let mut y = f64le(s, n - 16).wrapping_add(f64le(s, n - 56));
            let mut z = h16(f64le(s, n - 48).wrapping_add(len), f64le(s, n - 24));
            let mut v = weak(s, n - 64, len, z);
            let mut w = weak(s, n - 32, y.wrapping_add(K1), x);
            x = x.wrapping_mul(K1).wrapping_add(f64le(s, 0));
            let mut i = 0;
            let mut rest = (n - 1) & !63;
            while rest > 0 {
                x = x.wrapping_add(y).wrapping_add(v.0).wrapping_add(f64le(s, i + 8)).rotate_right(37).wrapping_mul(K1);
                y = y.wrapping_add(v.1).wrapping_add(f64le(s, i + 48)).rotate_right(42).wrapping_mul(K1);
                x ^= w.1;
                y = y.wrapping_add(v.0).wrapping_add(f64le(s, i + 40));
                z = z.wrapping_add(w.0).rotate_right(33).wrapping_mul(K1);
                v = weak(s, i, v.1.wrapping_mul(K1), x.wrapping_add(w.0));
                w = weak(s, i + 32, z.wrapping_add(w.1), y.wrapping_add(f64le(s, i + 16)));
                std::mem::swap(&mut z, &mut x);
                i += 64;
                rest -= 64;
            }
            h16(
                h16(v.0, w.0).wrapping_add(mix(y).wrapping_mul(K1)).wrapping_add(z),
                h16(v.1, w.1).wrapping_add(x),
            )
        }
    }
}

fn error(text: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.into())
}

fn unpack(raw: &[u8], size: usize) -> io::Result<Vec<u8>> {
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(raw, size.max(1))
        .map_err(|e| error(format!("unpacking: {:?}", e.status)))
}

pub struct Archive {
    pub name: String,
    file: File,
    meta: Vec<u32>,
    index: HashMap<u64, (u32, u16)>,
}

impl Archive {
    pub fn open(route: &Path) -> io::Result<Archive> {
        let file = File::open(route)?;
        let length = file.metadata()?.len();
        let mut header = [0u8; 0x40];
        file.seek_read(&mut header, 0)?;
        let u32_at = |i: usize| f32le(&header, i) as usize;
        if &header[0..4] != b"SCS#" || u16::from_le_bytes([header[4], header[5]]) != 2 {
            return Err(error("not HashFS version 2"));
        }
        if u16::from_le_bytes([header[6], header[7]]) != 0 {
            return Err(error("archives with a salt are not supported"));
        }
        let (count, e_len, m_count, m_len) = (u32_at(12), u32_at(16), u32_at(20), u32_at(24));
        let (e_start, m_start) = (f64le(&header, 28), f64le(&header, 36));
        if e_start + e_len as u64 > length || m_start + m_len as u64 > length {
            return Err(error("table of contents is incomplete"));
        }
        let read_part = |start: u64, n: usize, full: usize| -> io::Result<Vec<u8>> {
            let mut b = vec![0u8; n];
            read_whole(&file, &mut b, start)?;
            unpack(&b, full)
        };
        let et = read_part(e_start, e_len, count * 16)?;
        let mt = read_part(m_start, m_len, m_count * 4)?;
        let meta = mt.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        let index = et
            .chunks_exact(16)
            .map(|c| (f64le(c, 0), (f32le(c, 8) as u32, u16::from_le_bytes([c[12], c[13]]))))
            .collect();
        let name = route.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Ok(Archive { name, file, meta, index })
    }

    /// Content of an entry; `true` if it is a directory.
    pub fn fetch(&self, hash: u64) -> Option<(bool, Vec<u8>)> {
        let &(first, count) = self.index.get(&hash)?;
        for k in 0..count as usize {
            let m = *self.meta.get(first as usize + k)?;
            let (kind, at) = (m >> 24, (m & 0xff_ffff) as usize);
            if kind != 128 && kind != 129 {
                continue;
            }
            let f = self.meta.get(at..at + 4)?;
            let (small, packed, big) = ((f[0] & 0x0fff_ffff) as usize, f[0] >> 28, (f[1] & 0x0fff_ffff) as usize);
            let mut b = vec![0u8; if packed != 0 { small } else { big }];
            read_whole(&self.file, &mut b, f[3] as u64 * 16).ok()?;
            let b = match packed {
                0 => b,
                1 => unpack(&b, big).ok()?,
                _ => return None,
            };
            return Some((kind == 129, b));
        }
        None
    }
}

fn read_whole(file: &File, mut b: &mut [u8], mut position: u64) -> io::Result<()> {
    while !b.is_empty() {
        let n = file.seek_read(b, position)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        b = &mut b[n..];
        position += n as u64;
    }
    Ok(())
}

/// All archives of the game in loading order; later ones cover earlier ones.
pub struct Game {
    pub archives: Vec<Archive>,
}

impl Game {
    pub fn open(folder: &Path) -> io::Result<Game> {
        let mut routes: Vec<_> = std::fs::read_dir(folder)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("scs")))
            .collect();
        routes.sort_by_key(|p| {
            let n = p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
            (n.starts_with("dlc_"), n)
        });
        let archives: Vec<_> = routes.iter().filter_map(|p| Archive::open(p).ok()).collect();
        if archives.is_empty() {
            return Err(error("no readable game archives found"));
        }
        Ok(Game { archives })
    }

    pub fn file(&self, route: &str) -> Option<Vec<u8>> {
        let h = city(route.trim_start_matches('/').as_bytes());
        self.archives.iter().rev().find_map(|a| a.fetch(h)).filter(|(folder, _)| !folder).map(|(_, b)| b)
    }

    pub fn text(&self, route: &str) -> Option<String> {
        self.file(route).map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    /// File names in a folder, separately for each archive
    pub fn folder(&self, route: &str) -> Vec<(usize, String)> {
        let h = city(route.trim_matches('/').as_bytes());
        let mut out = Vec::new();
        for (i, a) in self.archives.iter().enumerate() {
            let Some((true, b)) = a.fetch(h) else { continue };
            if b.len() < 4 {
                continue;
            }
            let n = f32le(&b, 0) as usize;
            let mut o = 4 + n;
            for k in 0..n {
                let Some(&l) = b.get(4 + k) else { break };
                let Some(s) = b.get(o..o + l as usize) else { break };
                out.push((i, String::from_utf8_lossy(s).into_owned()));
                o += l as usize;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::city;

    #[test]
    fn path_hash_as_in_the_game() {
        // Values from def.scs, see FEASIBILITY.md
        assert_eq!(city(b""), 0x9ae1_6a3b_2f90_404f);
        assert_eq!(city(b"def"), 0x2c6f_469e_fb31_c45a);
        assert_eq!(city(b"def/world"), 0x8b41_9af4_bcde_2c23);
    }
}
