//! Files that come from a device (a phone on a USB cable, a camera card) or
//! appear in a watched folder (the Bluetooth inbox).
//!
//! Every file such a source gives is remembered by the source's id, the file's
//! key on it (an object id, a path) and its size. The next import skips those
//! files without reading a byte, so plugging the phone in again only copies
//! what is new. The library's own duplicate guard still applies to everything.

use anyhow::Result;
use chrono::NaiveDateTime;
use rusqlite::{params, OptionalExtension};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use crate::{Incoming, Library, Outcome, Transfer};

/// One file offered by a device.
#[derive(Debug, Clone)]
pub struct DeviceFile<'a> {
    /// The device or folder it comes from, stable across connections.
    pub device: &'a str,
    /// The file's key on that device: an object id or a path.
    pub key: &'a str,
    pub name: &'a str,
    pub size: u64,
    pub modified: Option<NaiveDateTime>,
    /// Shown as the item's source: "Pixel 8 (USB)", "Bluetooth".
    pub source: &'a str,
}

impl Library {
    /// Whether this exact file (device, key, size) was imported before.
    pub fn device_file_known(&self, device: &str, key: &str, size: u64) -> Result<bool> {
        let hit: Option<String> = self
            .conn()
            .query_row(
                "SELECT hash FROM device_files WHERE device = ?1 AND key = ?2 AND size = ?3",
                params![device, key, size as i64],
                |r| r.get(0),
            )
            .optional()?;
        Ok(hit.is_some())
    }

    fn remember_device_file(&self, f: &DeviceFile, hash: &str) -> Result<()> {
        self.conn().execute(
            "INSERT OR REPLACE INTO device_files(device, key, size, hash) VALUES (?1, ?2, ?3, ?4)",
            params![f.device, f.key, f.size as i64, hash],
        )?;
        Ok(())
    }

    /// Copies a file from a device's byte stream into the library. The bytes
    /// go to a temporary file first; a short read (cable pulled) is an error
    /// and leaves nothing behind.
    pub fn import_from_device(&self, f: &DeviceFile, reader: &mut dyn Read) -> Result<Outcome> {
        let tmp = self
            .foto_dir()
            .join("incoming")
            .join(format!("dev-{:032x}.part", rand::random::<u128>()));
        let res = (|| -> Result<Outcome> {
            let mut out = fs::File::create(&tmp)?;
            let mut buf = vec![0u8; 1 << 20];
            let mut total = 0u64;
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                total += n as u64;
            }
            out.sync_all()?;
            drop(out);
            if total != f.size {
                anyhow::bail!(
                    "{} stopped after {total} of {} bytes (was the device disconnected?)",
                    f.name,
                    f.size
                );
            }
            self.ingest(&Incoming {
                path: &tmp,
                original_name: f.name,
                source: f.source,
                fallback_time: f.modified,
                expected_hash: None,
                transfer: Transfer::Move,
            })
        })();
        let _ = fs::remove_file(&tmp);
        let outcome = res?;
        self.remember_device_file(f, outcome_hash(&outcome))?;
        Ok(outcome)
    }

    /// Imports a file that appeared in a watched folder. With `take`, the
    /// original is deleted once the library holds its bytes (an inbox).
    pub fn import_watched(
        &self,
        folder_id: &str,
        path: &Path,
        key: &str,
        source: &str,
        take: bool,
    ) -> Result<Outcome> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let size = fs::metadata(path)?.len();
        let outcome = self.ingest(&Incoming {
            path,
            original_name: &name,
            source,
            fallback_time: None,
            expected_hash: None,
            transfer: Transfer::Copy,
        })?;
        let f = DeviceFile {
            device: folder_id,
            key,
            name: &name,
            size,
            modified: None,
            source,
        };
        self.remember_device_file(&f, outcome_hash(&outcome))?;
        if take {
            fs::remove_file(path)?;
        }
        Ok(outcome)
    }
}

fn outcome_hash(o: &Outcome) -> &str {
    match o {
        Outcome::Imported { item } => &item.hash,
        Outcome::Duplicate { existing } => &existing.hash,
    }
}
