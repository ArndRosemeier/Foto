//! Resumable, verified uploads from phones.
//!
//! A phone opens an upload for a file (named by a key it can rebuild later:
//! name, size and last-modified time), then sends chunks in order. Each chunk
//! carries its BLAKE3 hash and is only counted once it has been checked,
//! written and synced; the count lives in the catalog, so the phone can
//! reconnect, reload the page, or the computer can restart, and the upload
//! goes on from the last good byte. At the end the phone sends the hash of the
//! whole file and the library compares it with what it holds.

use anyhow::{anyhow, Result};
use chrono::Local;
use parking_lot::Mutex;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::Arc;

use crate::{hash, Incoming, Library, Outcome, Transfer};

/// Largest chunk a phone may send at once.
pub const MAX_CHUNK: u64 = 16 * 1024 * 1024;

pub(crate) type Locks = Mutex<HashMap<String, Arc<Mutex<()>>>>;

#[derive(Debug, Clone, Serialize)]
pub struct UploadState {
    pub id: String,
    pub name: String,
    pub size: u64,
    /// Bytes received and verified so far: the next chunk starts here.
    pub received: u64,
    pub device: String,
}

#[derive(Debug, Clone)]
pub struct NewUpload<'a> {
    pub client_key: &'a str,
    pub name: &'a str,
    pub size: u64,
    /// Milliseconds since 1970, from the phone's file.
    pub last_modified: Option<i64>,
    pub quick: &'a str,
    pub device: &'a str,
}

/// Why a chunk was refused.
#[derive(Debug)]
pub enum ChunkError {
    /// No upload with that id (finished, or dropped as stale).
    Unknown,
    /// The chunk does not start where the upload stands; resend from `received`.
    WrongOffset {
        received: u64,
    },
    /// The bytes do not match the hash sent with them (damaged on the way).
    Damaged,
    /// More bytes than the file has, or a chunk over [`MAX_CHUNK`].
    TooLarge,
    Io(anyhow::Error),
}

impl std::fmt::Display for ChunkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChunkError::Unknown => write!(f, "unknown upload"),
            ChunkError::WrongOffset { received } => {
                write!(f, "expected the chunk at byte {received}")
            }
            ChunkError::Damaged => write!(f, "the chunk was damaged on the way"),
            ChunkError::TooLarge => write!(f, "the chunk is too large"),
            ChunkError::Io(e) => write!(f, "{e:#}"),
        }
    }
}
impl std::error::Error for ChunkError {}

impl Library {
    fn part_path(&self, id: &str) -> PathBuf {
        self.foto_dir().join("incoming").join(format!("{id}.part"))
    }

    fn lock_for(&self, id: &str) -> Arc<Mutex<()>> {
        self.upload_locks
            .lock()
            .entry(id.to_string())
            .or_default()
            .clone()
    }

    /// Opens an upload, or picks up the one already open for the same file.
    pub fn begin_upload(&self, n: &NewUpload) -> Result<UploadState> {
        let now = Local::now().naive_local().to_string();
        let existing: Option<(String, i64, i64)> = self
            .conn()
            .query_row(
                "SELECT id, size, received FROM uploads WHERE client_key = ?1",
                [n.client_key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((id, size, received)) = existing {
            if size as u64 == n.size {
                let lock = self.lock_for(&id);
                let _g = lock.lock();
                // Trust only what was counted: drop any bytes written after the last sync.
                let part = self.part_path(&id);
                let on_disk = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                let received = if on_disk < received as u64 {
                    0
                } else {
                    received as u64
                };
                let f = OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(false)
                    .open(&part)?;
                f.set_len(received)?;
                f.sync_all()?;
                self.conn().execute(
                    "UPDATE uploads SET received = ?1, updated_at = ?2, device = ?3 WHERE id = ?4",
                    params![received as i64, now, n.device, id],
                )?;
                return Ok(UploadState {
                    id,
                    name: n.name.into(),
                    size: n.size,
                    received,
                    device: n.device.into(),
                });
            }
            self.cancel_upload(&id)?;
        }
        let id = format!("{:032x}", rand::random::<u128>());
        fs::File::create(self.part_path(&id))?;
        self.conn().execute(
            "INSERT INTO uploads(id, client_key, name, size, last_modified, quick, device, received, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?8)",
            params![id, n.client_key, n.name, n.size as i64, n.last_modified, n.quick, n.device, now],
        )?;
        Ok(UploadState {
            id,
            name: n.name.into(),
            size: n.size,
            received: 0,
            device: n.device.into(),
        })
    }

    pub fn upload_state(&self, id: &str) -> Result<Option<UploadState>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT id, name, size, received, device FROM uploads WHERE id = ?1",
                [id],
                |r| {
                    Ok(UploadState {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        size: r.get::<_, i64>(2)? as u64,
                        received: r.get::<_, i64>(3)? as u64,
                        device: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    /// Uploads not finished yet (for the desktop's transfer list).
    pub fn open_uploads(&self) -> Result<Vec<UploadState>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT id, name, size, received, device FROM uploads ORDER BY updated_at DESC",
        )?;
        let rows = st.query_map([], |r| {
            Ok(UploadState {
                id: r.get(0)?,
                name: r.get(1)?,
                size: r.get::<_, i64>(2)? as u64,
                received: r.get::<_, i64>(3)? as u64,
                device: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds a verified chunk at `offset`. Returns the new received count.
    pub fn write_chunk(
        &self,
        id: &str,
        offset: u64,
        bytes: &[u8],
        chunk_hash: &str,
    ) -> Result<u64, ChunkError> {
        if bytes.len() as u64 > MAX_CHUNK {
            return Err(ChunkError::TooLarge);
        }
        let lock = self.lock_for(id);
        let _g = lock.lock();
        let st = self
            .upload_state(id)
            .map_err(ChunkError::Io)?
            .ok_or(ChunkError::Unknown)?;
        if offset != st.received {
            // A repeat of the chunk just counted (its answer was lost): say where we are.
            return Err(ChunkError::WrongOffset {
                received: st.received,
            });
        }
        if st.received + bytes.len() as u64 > st.size {
            return Err(ChunkError::TooLarge);
        }
        if !hash::hash_bytes(bytes).eq_ignore_ascii_case(chunk_hash) {
            return Err(ChunkError::Damaged);
        }
        let io = |e: std::io::Error| ChunkError::Io(e.into());
        let mut f = OpenOptions::new()
            .write(true)
            .open(self.part_path(id))
            .map_err(io)?;
        f.set_len(offset).map_err(io)?;
        f.seek(SeekFrom::Start(offset)).map_err(io)?;
        f.write_all(bytes).map_err(io)?;
        f.sync_data().map_err(io)?;
        let received = offset + bytes.len() as u64;
        self.conn()
            .execute(
                "UPDATE uploads SET received = ?1, updated_at = ?2 WHERE id = ?3",
                params![received as i64, Local::now().naive_local().to_string(), id],
            )
            .map_err(|e| ChunkError::Io(e.into()))?;
        Ok(received)
    }

    /// Checks the whole file against `full_hash` and stores it (or finds it is a duplicate).
    pub fn finish_upload(&self, id: &str, full_hash: &str) -> Result<Outcome> {
        let lock = self.lock_for(id);
        let _g = lock.lock();
        let (name, size, received, last_modified, device): (String, i64, i64, Option<i64>, String) =
            self.conn()
                .query_row(
                    "SELECT name, size, received, last_modified, device FROM uploads WHERE id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?
                .ok_or_else(|| anyhow!("unknown upload"))?;
        if received != size {
            anyhow::bail!("the upload is not complete: {received} of {size} bytes");
        }
        let fallback = last_modified
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|d| d.with_timezone(&Local).naive_local());
        let part = self.part_path(id);
        let res = self.ingest(&Incoming {
            path: &part,
            original_name: &name,
            source: &device,
            fallback_time: fallback,
            expected_hash: Some(full_hash),
            transfer: Transfer::Move,
        });
        // Stored, a duplicate, or damaged: either way this upload is over.
        // (A damaged file has been deleted by ingest; the phone starts it again.)
        self.conn()
            .execute("DELETE FROM uploads WHERE id = ?1", [id])?;
        let _ = fs::remove_file(&part);
        self.upload_locks.lock().remove(id);
        res
    }

    pub fn cancel_upload(&self, id: &str) -> Result<()> {
        self.conn()
            .execute("DELETE FROM uploads WHERE id = ?1", [id])?;
        let _ = fs::remove_file(self.part_path(id));
        self.upload_locks.lock().remove(id);
        Ok(())
    }

    /// Forgets uploads nobody touched for `age`, and stray part files.
    pub(crate) fn drop_stale_uploads(&self, age: chrono::Duration) -> Result<()> {
        let cutoff = (Local::now().naive_local() - age).to_string();
        let stale: Vec<String> = {
            let c = self.conn();
            let mut st = c.prepare("SELECT id FROM uploads WHERE updated_at < ?1")?;
            let rows = st.query_map([cutoff], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for id in stale {
            self.cancel_upload(&id)?;
        }
        let live: std::collections::HashSet<String> = self
            .open_uploads()?
            .into_iter()
            .map(|u| format!("{}.part", u.id))
            .collect();
        for e in fs::read_dir(self.foto_dir().join("incoming"))?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !live.contains(&name) {
                let _ = fs::remove_file(e.path());
            }
        }
        Ok(())
    }
}
