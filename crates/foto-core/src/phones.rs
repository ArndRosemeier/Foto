//! Putting photos back onto phones, without ever taking anything away.
//!
//! A *phone set* says which part of the library belongs on a phone: a list of
//! library folders ("2024", "2023/2023-05 May"). What the phone is missing is
//! the set minus everything that phone ever gave the library and everything
//! Foto put on it before, both known by content hash.
//!
//! - iPhone: Windows may only read from iPhones. Foto fills a folder that the
//!   Apple Devices app syncs ([`Library::fill_folder`]), with hard links so it
//!   costs no disk space when it is on the library's drive.
//! - Android: written to the phone over the cable by the device source.

use anyhow::Result;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::{rel_to_native, Library, MediaItem};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PhoneSet {
    /// The device id the phone has when plugged in.
    pub device: String,
    pub name: String,
    /// "folder" (iPhone: a folder that Apple Devices syncs) or "device" (written over the cable).
    pub mode: String,
    /// Library folders to put on the phone, as catalog paths ("2024", "2023/2023-05 May").
    pub include: Vec<String>,
    /// For mode "folder": where the photos go.
    pub folder: Option<PathBuf>,
}

pub const SETS_KEY: &str = "phone_sets";

#[derive(Debug, Clone, Serialize)]
pub struct FolderCount {
    /// Catalog path of the folder ("2024/2024-05 May").
    pub path: String,
    pub depth: usize,
    /// Photos and videos in it and below.
    pub count: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct FillReport {
    pub added: u64,
    pub already: u64,
    pub failed: Vec<String>,
    /// Added as hard links (no extra disk space) rather than copies.
    pub linked: u64,
}

/// Whether a catalog path lies in one of the included folders.
pub fn included(rel: &str, include: &[String]) -> bool {
    let rel = rel.to_lowercase();
    include.iter().any(|f| {
        let f = f.trim_matches('/').to_lowercase();
        f.is_empty() || rel.starts_with(&format!("{f}/"))
    })
}

impl Library {
    /// Every folder in the library with how much it holds, in path order.
    pub fn folders(&self) -> Result<Vec<FolderCount>> {
        let mut map: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        for it in self.list(0, i64::MAX as u64)?.iter().filter(|i| !i.missing) {
            let parts: Vec<&str> = it.rel_path.split('/').collect();
            for n in 1..parts.len() {
                let e = map.entry(parts[..n].join("/")).or_default();
                e.0 += 1;
                e.1 += it.size;
            }
        }
        Ok(map
            .into_iter()
            .map(|(path, (count, bytes))| FolderCount {
                depth: path.matches('/').count(),
                path,
                count,
                bytes,
            })
            .collect())
    }

    /// Hashes a device gave the library or was given by it.
    pub fn hashes_of_device(&self, device: &str) -> Result<HashSet<String>> {
        let c = self.conn();
        let mut st = c.prepare("SELECT hash FROM device_files WHERE device = ?1")?;
        let rows = st.query_map([device], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Notes that the device now holds these bytes (Foto put them there).
    pub fn remember_put(&self, device: &str, item: &MediaItem) -> Result<()> {
        self.conn().execute(
            "INSERT OR REPLACE INTO device_files(device, key, size, hash) VALUES (?1, ?2, ?3, ?4)",
            params![
                device,
                format!("put:{}", item.hash),
                item.size as i64,
                item.hash
            ],
        )?;
        Ok(())
    }

    /// The items of a set the phone does not have.
    pub fn missing_on_phone(&self, set: &PhoneSet) -> Result<Vec<MediaItem>> {
        let has = self.hashes_of_device(&set.device)?;
        Ok(self
            .list(0, i64::MAX as u64)?
            .into_iter()
            .filter(|i| !i.missing && included(&i.rel_path, &set.include) && !has.contains(&i.hash))
            .collect())
    }

    /// Adds the set's missing items to `folder`, in the library's layout.
    /// Never deletes or overwrites anything there.
    pub fn fill_folder(
        &self,
        set: &PhoneSet,
        folder: &Path,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<FillReport> {
        fs::create_dir_all(folder)?;
        let items = self.missing_on_phone(set)?;
        let total = items.len() as u64;
        let mut r = FillReport::default();
        for (n, it) in items.iter().enumerate() {
            let src = self.abs_path(it);
            let dest = folder.join(rel_to_native(&it.rel_path));
            let res = (|| -> Result<bool> {
                if let Ok(m) = fs::metadata(&dest) {
                    if m.len() == it.size {
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "{} is already there with other content; left alone",
                        dest.display()
                    );
                }
                fs::create_dir_all(dest.parent().unwrap())?;
                if fs::hard_link(&src, &dest).is_ok() {
                    r.linked += 1;
                } else {
                    let tmp = dest.with_extension("foto-part");
                    fs::copy(&src, &tmp)?;
                    fs::rename(&tmp, &dest)?;
                }
                Ok(true)
            })();
            match res {
                Ok(true) => r.added += 1,
                Ok(false) => r.already += 1,
                Err(e) => {
                    r.failed.push(format!("{e:#}"));
                    continue;
                }
            }
            // Once in the synced folder it counts as on the phone.
            self.remember_put(&set.device, it)?;
            progress(n as u64 + 1, total);
        }
        Ok(r)
    }
}
