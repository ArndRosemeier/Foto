//! What a media file is and when it was taken: EXIF for photos, the `mvhd`
//! box for MP4/MOV videos.

use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Photo,
    Video,
}

impl MediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MediaKind::Photo => "photo",
            MediaKind::Video => "video",
        }
    }
    pub fn parse(s: &str) -> MediaKind {
        if s == "video" {
            MediaKind::Video
        } else {
            MediaKind::Photo
        }
    }
}

const PHOTO_EXT: &[&str] = &[
    "jpg", "jpeg", "png", "heic", "heif", "avif", "webp", "gif", "tif", "tiff", "bmp", "dng",
    "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf", "srw", "pef",
];
const VIDEO_EXT: &[&str] = &[
    "mp4", "mov", "m4v", "avi", "mkv", "3gp", "webm", "mts", "m2ts",
];

/// Lowercase extension of a file name, without the dot.
pub fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// The kind of media a file name is, or `None` when Foto does not keep it.
pub fn kind_of(name: &str) -> Option<MediaKind> {
    let ext = extension(name);
    if PHOTO_EXT.contains(&ext.as_str()) {
        Some(MediaKind::Photo)
    } else if VIDEO_EXT.contains(&ext.as_str()) {
        Some(MediaKind::Video)
    } else {
        None
    }
}

/// MIME type for serving a file.
pub fn mime_of(name: &str) -> &'static str {
    match extension(name).as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" | "heif" => "image/heic",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "3gp" => "video/3gpp",
        "avi" => "video/x-msvideo",
        _ => "application/octet-stream",
    }
}

#[derive(Debug, Clone, Default)]
pub struct Meta {
    /// When it was taken, in local wall-clock time.
    pub taken: Option<NaiveDateTime>,
    /// "Make Model", tidied.
    pub camera: Option<String>,
}

pub fn read_meta(path: &Path, kind: MediaKind) -> Meta {
    match kind {
        MediaKind::Photo => read_exif(path).unwrap_or_default(),
        MediaKind::Video => Meta {
            taken: read_mp4_created(path),
            camera: None,
        },
    }
}

fn read_exif(path: &Path) -> Option<Meta> {
    let file = File::open(path).ok()?;
    let exif = exif::Reader::new()
        .read_from_container(&mut BufReader::new(file))
        .ok()?;
    let text = |tag| {
        exif.get_field(tag, exif::In::PRIMARY)
            .map(|f| {
                f.display_value()
                    .to_string()
                    .trim_matches('"')
                    .trim()
                    .to_string()
            })
            .filter(|s| !s.is_empty())
    };
    let taken = [
        exif::Tag::DateTimeOriginal,
        exif::Tag::DateTimeDigitized,
        exif::Tag::DateTime,
    ]
    .into_iter()
    .find_map(|t| text(t).and_then(|s| parse_exif_date(&s)));
    let make = text(exif::Tag::Make);
    let model = text(exif::Tag::Model);
    Some(Meta {
        taken,
        camera: camera_name(make.as_deref(), model.as_deref()),
    })
}

/// EXIF dates come as `2024:05:17 14:03:22` (display_value gives `2024-05-17 14:03:22`).
pub fn parse_exif_date(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    for fmt in ["%Y-%m-%d %H:%M:%S", "%Y:%m:%d %H:%M:%S"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(s.get(..19)?, fmt) {
            return Some(d);
        }
    }
    None
}

/// "Apple" + "iPhone 15 Pro" -> "iPhone 15 Pro"; "SONY" + "ILCE-7M3" -> "Sony ILCE-7M3".
pub fn camera_name(make: Option<&str>, model: Option<&str>) -> Option<String> {
    let model = model.map(str::trim).filter(|m| !m.is_empty());
    let make = make.map(str::trim).filter(|m| !m.is_empty());
    let pretty_make = make.map(|m| {
        let m = m
            .trim_end_matches(" CORPORATION")
            .trim_end_matches(" Corporation");
        if m.chars().all(|c| !c.is_lowercase()) && m.len() > 3 {
            let mut c = m.chars();
            c.next()
                .map(|f| f.to_string() + &c.as_str().to_lowercase())
                .unwrap_or_default()
        } else {
            m.to_string()
        }
    });
    match (pretty_make, model) {
        (Some(mk), Some(md)) if md.to_lowercase().starts_with(&mk.to_lowercase()) => {
            Some(md.to_string())
        }
        (Some(mk), Some(md)) if mk == "Apple" => Some(md.to_string()),
        (Some(mk), Some(md)) => Some(format!("{mk} {md}")),
        (None, Some(md)) => Some(md.to_string()),
        (Some(mk), None) => Some(mk),
        (None, None) => None,
    }
}

/// Creation time from an MP4/QuickTime `moov/mvhd` box, in local time.
pub fn read_mp4_created(path: &Path) -> Option<NaiveDateTime> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let (moov_start, moov_end) = find_box(&mut f, 0, len, b"moov")?;
    let (mvhd_start, _) = find_box(&mut f, moov_start, moov_end, b"mvhd")?;
    f.seek(SeekFrom::Start(mvhd_start)).ok()?;
    let mut vf = [0u8; 4];
    f.read_exact(&mut vf).ok()?;
    let secs_1904 = if vf[0] == 1 {
        let mut b = [0u8; 8];
        f.read_exact(&mut b).ok()?;
        u64::from_be_bytes(b)
    } else {
        let mut b = [0u8; 4];
        f.read_exact(&mut b).ok()?;
        u32::from_be_bytes(b) as u64
    };
    // Seconds between 1904-01-01 and 1970-01-01.
    let unix = secs_1904.checked_sub(2_082_844_800)? as i64;
    if unix <= 0 {
        return None;
    }
    let utc: DateTime<Utc> = Utc.timestamp_opt(unix, 0).single()?;
    Some(utc.with_timezone(&Local).naive_local())
}

/// Finds a child box by type between `start` and `end`; returns its payload range.
fn find_box(f: &mut File, start: u64, end: u64, kind: &[u8; 4]) -> Option<(u64, u64)> {
    let mut pos = start;
    while pos + 8 <= end {
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut hdr = [0u8; 8];
        f.read_exact(&mut hdr).ok()?;
        let mut size = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let mut header = 8;
        if size == 1 {
            let mut b = [0u8; 8];
            f.read_exact(&mut b).ok()?;
            size = u64::from_be_bytes(b);
            header = 16;
        } else if size == 0 {
            size = end - pos;
        }
        if size < header {
            return None;
        }
        if &hdr[4..8] == kind {
            return Some((pos + header, (pos + size).min(end)));
        }
        pos += size;
    }
    None
}

/// A file's modification time as local wall-clock time.
pub fn file_mtime(path: &Path) -> Option<NaiveDateTime> {
    let m = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(DateTime::<Local>::from(m).naive_local())
}
