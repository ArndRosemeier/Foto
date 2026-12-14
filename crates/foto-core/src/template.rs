//! The user's folder layout: two templates, one for the folder and one for the
//! file name, with `{tokens}` filled from each photo.
//!
//! Default: `{year}/{year}-{month} {month_name}` and `{name}`, so a photo taken
//! on 17 May 2024 named IMG_1234.HEIC lands in `2024/2024-05 May/IMG_1234.heic`.

use anyhow::{bail, Result};
use chrono::{Datelike, NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::meta::MediaKind;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub folder: String,
    pub file: String,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            folder: "{year}/{year}-{month} {month_name}".into(),
            file: "{name}".into(),
        }
    }
}

/// Every token a template may use, with what it means (shown in the settings UI).
pub const TOKENS: &[(&str, &str)] = &[
    ("year", "Year taken, 2024"),
    ("month", "Month, 05"),
    ("month_name", "Month name, May"),
    ("day", "Day, 17"),
    ("date", "Date, 2024-05-17"),
    ("time", "Time, 14-03-22"),
    ("weekday", "Weekday, Friday"),
    ("camera", "Camera, iPhone 15 Pro"),
    ("kind", "Photos or Videos"),
    ("name", "Original file name without extension"),
    ("source", "Where it came from, such as the phone's name"),
];

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// What a template is filled from.
#[derive(Debug, Clone)]
pub struct Fill<'a> {
    pub taken: NaiveDateTime,
    pub camera: Option<&'a str>,
    pub kind: MediaKind,
    /// Original file name, with extension.
    pub original_name: &'a str,
    pub source: &'a str,
}

impl Layout {
    /// Checks both templates for unknown tokens, unbalanced braces and escapes.
    pub fn validate(&self) -> Result<()> {
        if self.file.contains('/') || self.file.contains('\\') {
            bail!("the file name template cannot contain folders; put them in the folder template");
        }
        if self.file.trim().is_empty() {
            bail!("the file name template is empty");
        }
        for t in [&self.folder, &self.file] {
            for tok in tokens_in(t)? {
                if !TOKENS.iter().any(|(n, _)| *n == tok) {
                    bail!("unknown token {{{tok}}}");
                }
            }
        }
        if self.folder.split(['/', '\\']).any(|s| s.trim() == "..") {
            bail!("the folder template cannot climb out of the library with ..");
        }
        Ok(())
    }

    /// Relative path (folder + file name + extension) for a photo.
    pub fn render(&self, fill: &Fill) -> PathBuf {
        let mut path = PathBuf::new();
        for seg in self.folder.split(['/', '\\']) {
            let s = sanitize(&expand(seg, fill));
            if !s.is_empty() {
                path.push(s);
            }
        }
        let ext = crate::meta::extension(fill.original_name);
        let mut stem = sanitize(&expand(&self.file, fill));
        if stem.is_empty() {
            stem = "photo".into();
        }
        path.push(if ext.is_empty() {
            stem
        } else {
            format!("{stem}.{ext}")
        });
        path
    }
}

fn tokens_in(t: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut rest = t;
    while let Some(open) = rest.find(['{', '}']) {
        if rest.as_bytes()[open] == b'}' {
            bail!("a closing }} without an opening {{");
        }
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            bail!("a {{ without its closing }}")
        };
        let tok = &after[..close];
        if tok.contains('{') {
            bail!("a {{ without its closing }}");
        }
        out.push(tok.to_string());
        rest = &after[close + 1..];
    }
    Ok(out)
}

fn expand(t: &str, f: &Fill) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        out.push_str(&value(&after[..close], f));
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

fn value(tok: &str, f: &Fill) -> String {
    let d = f.taken;
    match tok {
        "year" => format!("{:04}", d.year()),
        "month" => format!("{:02}", d.month()),
        "month_name" => MONTHS[d.month0() as usize].to_string(),
        "day" => format!("{:02}", d.day()),
        "date" => d.format("%Y-%m-%d").to_string(),
        "time" => format!("{:02}-{:02}-{:02}", d.hour(), d.minute(), d.second()),
        "weekday" => d.format("%A").to_string(),
        "camera" => f.camera.unwrap_or("Unknown camera").to_string(),
        "kind" => match f.kind {
            MediaKind::Photo => "Photos".into(),
            MediaKind::Video => "Videos".into(),
        },
        "name" => std::path::Path::new(f.original_name)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default(),
        "source" => f.source.to_string(),
        _ => String::new(),
    }
}

/// Makes one path segment safe on Windows, macOS and Linux.
pub fn sanitize(seg: &str) -> String {
    let mut s: String = seg
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    s = s.trim().trim_end_matches(['.', ' ']).to_string();
    if s == "." || s == ".." {
        return String::new();
    }
    let upper = s.split('.').next().unwrap_or("").to_uppercase();
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&upper.as_str()) {
        s.insert(0, '_');
    }
    // Keep segments well under the 255-byte limit, on a char boundary.
    while s.len() > 120 {
        s.pop();
    }
    s
}
