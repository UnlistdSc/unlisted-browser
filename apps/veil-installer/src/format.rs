//! Unlisted installer payload format. Plain `std`, no dependencies: `xtask` includes this file
//! with `#[path]` to write payloads, the installer uses it to read them.
//!
//! ```text
//! Unlisted-Setup.exe = [installer exe][payload][footer]
//! footer  (64 bytes, at end of file)
//!   0..8    payload offset            u64 LE
//!   8..16   payload length            u64 LE
//!   16..48  SHA-256 of the payload bytes
//!   48..56  reserved (0)
//!   56..64  magic "VEILSFX1"
//! payload = one zstd stream (content checksum on) of
//!   "VEILPAK1"
//!   u16 len + UTF-8   product version
//!   u32               entry count
//!   u64               total uncompressed file bytes
//!   per entry: u16 len + UTF-8 relative path ('/' separated), u64 size
//!   file contents, in entry order
//! ```

use std::io::{self, Read, Write};

/// The magics keep the VEIL-era spelling (D-040): nobody sees them, and every setup only ever
/// reads its own footer, so there is nothing to gain from a format change.
pub const FOOTER_MAGIC: &[u8; 8] = b"VEILSFX1";
pub const PAK_MAGIC: &[u8; 8] = b"VEILPAK1";
pub const FOOTER_LEN: u64 = 64;
/// Upper bounds that keep a corrupted or hostile index from allocating without limit.
pub const MAX_ENTRIES: u32 = 100_000;
pub const MAX_PATH_BYTES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Footer {
    pub offset: u64,
    pub len: u64,
    pub sha256: [u8; 32],
}

impl Footer {
    pub fn encode(&self) -> [u8; FOOTER_LEN as usize] {
        let mut b = [0u8; FOOTER_LEN as usize];
        b[0..8].copy_from_slice(&self.offset.to_le_bytes());
        b[8..16].copy_from_slice(&self.len.to_le_bytes());
        b[16..48].copy_from_slice(&self.sha256);
        b[56..64].copy_from_slice(FOOTER_MAGIC);
        b
    }

    /// Parses the footer; `file_len` is the length of the whole file it was read from.
    pub fn decode(b: &[u8], file_len: u64) -> Option<Footer> {
        if b.len() != FOOTER_LEN as usize || &b[56..64] != FOOTER_MAGIC {
            return None;
        }
        let offset = u64::from_le_bytes(b[0..8].try_into().ok()?);
        let len = u64::from_le_bytes(b[8..16].try_into().ok()?);
        let mut sha256 = [0u8; 32];
        sha256.copy_from_slice(&b[16..48]);
        // The payload must sit exactly between the stub and the footer.
        if offset.checked_add(len)? != file_len.checked_sub(FOOTER_LEN)? || offset == 0 {
            return None;
        }
        Some(Footer { offset, len, sha256 })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    pub version: String,
    pub total: u64,
    pub entries: Vec<Entry>,
}

impl Index {
    pub fn write(&self, w: &mut impl Write) -> io::Result<()> {
        w.write_all(PAK_MAGIC)?;
        write_str(w, &self.version)?;
        w.write_all(&(self.entries.len() as u32).to_le_bytes())?;
        w.write_all(&self.total.to_le_bytes())?;
        for e in &self.entries {
            write_str(w, &e.path)?;
            w.write_all(&e.size.to_le_bytes())?;
        }
        Ok(())
    }

    pub fn read(r: &mut impl Read) -> io::Result<Index> {
        let mut magic = [0u8; 8];
        r.read_exact(&mut magic)?;
        if &magic != PAK_MAGIC {
            return Err(invalid("not an Unlisted package"));
        }
        let version = read_str(r)?;
        let count = read_u32(r)?;
        if count > MAX_ENTRIES {
            return Err(invalid("too many entries"));
        }
        let total = read_u64(r)?;
        let mut entries = Vec::with_capacity(count as usize);
        let mut sum = 0u64;
        for _ in 0..count {
            let path = read_str(r)?;
            if !is_safe_relative_path(&path) {
                return Err(invalid("unsafe path in package"));
            }
            let size = read_u64(r)?;
            sum = sum.checked_add(size).ok_or_else(|| invalid("size overflow"))?;
            entries.push(Entry { path, size });
        }
        if sum != total {
            return Err(invalid("index sizes do not add up"));
        }
        Ok(Index { version, total, entries })
    }
}

/// A relative path that cannot escape the install directory on Windows: '/' separated,
/// no empty, `.` or `..` components, no drive letters, colons (alternate data streams),
/// backslashes, control characters, trailing dots/spaces or reserved device names.
pub fn is_safe_relative_path(p: &str) -> bool {
    if p.is_empty() || p.len() > MAX_PATH_BYTES {
        return false;
    }
    p.split('/').all(|c| {
        !c.is_empty()
            && c != "."
            && c != ".."
            && !c.ends_with('.')
            && !c.ends_with(' ')
            && !c.chars().any(|ch| ch.is_control() || matches!(ch, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
            && !is_reserved_name(c)
    })
}

fn is_reserved_name(c: &str) -> bool {
    let stem = c.split('.').next().unwrap_or(c).to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
}

fn write_str(w: &mut impl Write, s: &str) -> io::Result<()> {
    let len = u16::try_from(s.len()).map_err(|_| invalid("string too long"))?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(s.as_bytes())
}

fn read_str(r: &mut impl Read) -> io::Result<String> {
    let mut l = [0u8; 2];
    r.read_exact(&mut l)?;
    let len = u16::from_le_bytes(l) as usize;
    if len > MAX_PATH_BYTES {
        return Err(invalid("string too long"));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    String::from_utf8(buf).map_err(|_| invalid("invalid UTF-8"))
}

fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_u64(r: &mut impl Read) -> io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footer_roundtrip_and_bounds() {
        let f = Footer { offset: 100, len: 50, sha256: [7; 32] };
        let b = f.encode();
        assert_eq!(Footer::decode(&b, 100 + 50 + FOOTER_LEN), Some(f));
        assert_eq!(Footer::decode(&b, 100 + 51 + FOOTER_LEN), None, "length mismatch");
        let mut bad = b;
        bad[60] ^= 1;
        assert_eq!(Footer::decode(&bad, 214), None, "magic");
        assert_eq!(Footer::decode(&b, 10), None, "file shorter than footer claims");
    }

    #[test]
    fn index_roundtrip() {
        let idx = Index {
            version: "0.1.0".into(),
            total: 3,
            entries: vec![Entry { path: "veil.exe".into(), size: 1 }, Entry { path: "locales/en-US.pak".into(), size: 2 }],
        };
        let mut buf = Vec::new();
        idx.write(&mut buf).unwrap();
        assert_eq!(Index::read(&mut buf.as_slice()).unwrap(), idx);
        // Totals must add up.
        let mut wrong = idx.clone();
        wrong.total = 4;
        let mut buf = Vec::new();
        wrong.write(&mut buf).unwrap();
        assert!(Index::read(&mut buf.as_slice()).is_err());
    }

    #[test]
    fn unsafe_paths_rejected() {
        for p in [
            "", "/abs", "a//b", "../x", "a/../b", "./a", "C:/x", "c:x", "a\\b", "a/b.", "a/b ", "file:stream", "CON",
            "con.txt", "a/LPT1", "COM9.log", "a/\u{1}", "x?",
        ] {
            assert!(!is_safe_relative_path(p), "{p:?} should be rejected");
        }
        for p in ["veil.exe", "locales/en-US.pak", "filters/easylist.txt", "a.b/c", "COM", "console.dll"] {
            assert!(is_safe_relative_path(p), "{p:?} should be accepted");
        }
    }
}
