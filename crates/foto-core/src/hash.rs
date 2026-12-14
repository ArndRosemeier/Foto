//! Content hashes. A file's identity in Foto is the BLAKE3 hash of its bytes:
//! two files with the same hash are the same photo, whatever their names.
//!
//! The *quick fingerprint* lets a phone ask "do you have this already?" before
//! sending a byte: BLAKE3 of the first and last 64 KiB. It only ever narrows the
//! search; the full hash decides. The phone web app computes the same value, so
//! keep [`QUICK_SPAN`] and the layout in step with `web/src/lib/fingerprint.ts`.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Bytes read from each end of a file for the quick fingerprint.
pub const QUICK_SPAN: u64 = 64 * 1024;

/// Full BLAKE3 hash of a file (hex) and its size.
pub fn hash_file(path: &Path) -> std::io::Result<(String, u64)> {
    let mut f = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        hasher.update(&buf[..n]);
    }
    Ok((hasher.finalize().to_hex().to_string(), size))
}

/// The ranges hashed for the quick fingerprint of a file of `size` bytes:
/// the head `[0, min(span, size))` and the tail `[max(head_end, size - span), size)`.
pub fn quick_ranges(size: u64) -> ((u64, u64), (u64, u64)) {
    let head_end = size.min(QUICK_SPAN);
    let tail_start = head_end.max(size.saturating_sub(QUICK_SPAN));
    ((0, head_end), (tail_start, size))
}

/// Quick fingerprint (hex) of a file: BLAKE3 over head bytes then tail bytes.
pub fn quick_fingerprint(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let ((h0, h1), (t0, t1)) = quick_ranges(size);
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; (h1 - h0) as usize];
    f.read_exact(&mut buf)?;
    hasher.update(&buf);
    if t1 > t0 {
        f.seek(SeekFrom::Start(t0))?;
        let mut buf = vec![0u8; (t1 - t0) as usize];
        f.read_exact(&mut buf)?;
        hasher.update(&buf);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// Quick fingerprint of bytes in memory (tests, and the reference for the web app).
pub fn quick_of_bytes(bytes: &[u8]) -> String {
    let ((h0, h1), (t0, t1)) = quick_ranges(bytes.len() as u64);
    let mut hasher = blake3::Hasher::new();
    hasher.update(&bytes[h0 as usize..h1 as usize]);
    hasher.update(&bytes[t0 as usize..t1 as usize]);
    hasher.finalize().to_hex().to_string()
}

/// BLAKE3 of a byte slice, hex.
pub fn hash_bytes(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}
