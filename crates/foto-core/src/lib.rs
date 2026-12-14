//! Foto's media library.
//!
//! A [`Library`] is a folder on disk plus a catalog in `<root>/.foto/`. Every
//! photo or video in it is known by the BLAKE3 hash of its bytes, and the
//! catalog refuses a second copy of any hash: nothing is stored twice, ever.
//!
//! Files arrive three ways, all through [`Library::ingest`]:
//! - phone uploads, written chunk by chunk to `.foto/incoming` ([`uploads`]);
//! - imports from a folder on this computer (a camera card), copied and verified;
//! - files already in the library folder, indexed in place by [`Library::scan`].
//!
//! A file only ever appears at its final path complete and verified: it is
//! written next to its destination under a temporary name, synced, checked
//! against its hash, then renamed.

pub mod db;
pub mod devices;
pub mod hash;
pub mod meta;
pub mod phones;
pub mod template;
pub mod thumbs;
pub mod uploads;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{Local, NaiveDateTime};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub use meta::MediaKind;
pub use template::Layout;

/// Folder inside the library root that holds Foto's own files.
pub const FOTO_DIR: &str = ".foto";
const DATE_FMT: &str = "%Y-%m-%dT%H:%M:%S";

pub struct Library {
    root: PathBuf,
    conn: Mutex<Connection>,
    /// Serialises the check-then-store step of every ingest.
    ingest_lock: Mutex<()>,
    pub(crate) upload_locks: uploads::Locks,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaItem {
    pub id: i64,
    pub hash: String,
    pub size: u64,
    pub rel_path: String,
    pub original_name: String,
    pub kind: MediaKind,
    pub taken_at: String,
    pub camera: Option<String>,
    pub source: String,
    pub imported_at: String,
    pub missing: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum Outcome {
    /// Stored as a new item.
    Imported { item: MediaItem },
    /// The library already had these exact bytes; nothing was stored.
    Duplicate { existing: MediaItem },
}

/// How a file reaches the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    /// The source is Foto's own temporary file (in `.foto/incoming`): move it.
    Move,
    /// The source belongs to someone else (a camera card): copy it, leave it.
    Copy,
}

#[derive(Debug, Clone)]
pub struct Incoming<'a> {
    pub path: &'a Path,
    pub original_name: &'a str,
    /// Where it came from: a phone's name, "Import", ...
    pub source: &'a str,
    /// Used when the file has no date of its own (the phone's last-modified time).
    pub fallback_time: Option<NaiveDateTime>,
    /// The hash the sender computed; a mismatch rejects the file as corrupt.
    pub expected_hash: Option<&'a str>,
    pub transfer: Transfer,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Stats {
    pub photos: u64,
    pub videos: u64,
    pub bytes: u64,
    pub missing: u64,
    pub first: Option<String>,
    pub last: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ScanReport {
    pub indexed: u64,
    pub already_known: u64,
    /// Files in the folder whose bytes are already in the catalog under another path.
    pub duplicates: Vec<DuplicateFile>,
    pub missing: u64,
    pub skipped: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DuplicateFile {
    pub path: String,
    pub same_as: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ImportReport {
    pub imported: u64,
    pub duplicates: u64,
    pub skipped: u64,
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlannedMove {
    pub id: i64,
    pub from: String,
    pub to: String,
}

impl Library {
    /// Opens (or creates) the library at `root`.
    pub fn open(root: impl Into<PathBuf>) -> Result<Library> {
        let root: PathBuf = root.into();
        fs::create_dir_all(root.join(FOTO_DIR).join("incoming"))
            .with_context(|| format!("cannot create the library folder {}", root.display()))?;
        fs::create_dir_all(root.join(FOTO_DIR).join("thumbs"))?;
        let conn = db::open(&root.join(FOTO_DIR).join("catalog.db"))?;
        let lib = Library {
            root,
            conn: Mutex::new(conn),
            ingest_lock: Mutex::new(()),
            upload_locks: Default::default(),
        };
        lib.finish_interrupted_moves()?;
        lib.drop_stale_uploads(chrono::Duration::days(14))?;
        Ok(lib)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn foto_dir(&self) -> PathBuf {
        self.root.join(FOTO_DIR)
    }

    pub(crate) fn conn(&self) -> parking_lot::MutexGuard<'_, Connection> {
        self.conn.lock()
    }

    // ---- settings ------------------------------------------------------------

    pub fn layout(&self) -> Result<Layout> {
        let v: Option<String> = self
            .conn()
            .query_row("SELECT value FROM settings WHERE key = 'layout'", [], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(v.and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default())
    }

    pub fn set_layout(&self, layout: &Layout) -> Result<()> {
        layout.validate()?;
        self.conn().execute(
            "INSERT INTO settings(key, value) VALUES('layout', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [serde_json::to_string(layout)?],
        )?;
        Ok(())
    }

    /// A setting stored in the library (JSON), or `None`.
    pub fn setting<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let v: Option<String> = self
            .conn()
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(v.and_then(|v| serde_json::from_str(&v).ok()))
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.conn().execute(
            "INSERT INTO settings(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    // ---- queries -------------------------------------------------------------

    pub fn stats(&self) -> Result<Stats> {
        let c = self.conn();
        let mut s = Stats::default();
        c.query_row(
            "SELECT
               COALESCE(SUM(kind = 'photo' AND missing = 0), 0),
               COALESCE(SUM(kind = 'video' AND missing = 0), 0),
               COALESCE(SUM(CASE WHEN missing = 0 THEN size ELSE 0 END), 0),
               COALESCE(SUM(missing), 0),
               MIN(taken_at), MAX(taken_at)
             FROM media",
            [],
            |r| {
                s.photos = r.get::<_, i64>(0)? as u64;
                s.videos = r.get::<_, i64>(1)? as u64;
                s.bytes = r.get::<_, i64>(2)? as u64;
                s.missing = r.get::<_, i64>(3)? as u64;
                s.first = r.get(4)?;
                s.last = r.get(5)?;
                Ok(())
            },
        )?;
        Ok(s)
    }

    /// Items newest first.
    pub fn list(&self, offset: u64, limit: u64) -> Result<Vec<MediaItem>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {COLS} FROM media ORDER BY taken_at DESC, id DESC LIMIT ?1 OFFSET ?2"
        ))?;
        let rows = st.query_map(params![limit as i64, offset as i64], row_item)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get(&self, id: i64) -> Result<Option<MediaItem>> {
        let c = self.conn();
        Ok(c.query_row(
            &format!("SELECT {COLS} FROM media WHERE id = ?1"),
            [id],
            row_item,
        )
        .optional()?)
    }

    pub fn by_hash(&self, hash: &str) -> Result<Option<MediaItem>> {
        let c = self.conn();
        Ok(c.query_row(
            &format!("SELECT {COLS} FROM media WHERE hash = ?1"),
            [hash],
            row_item,
        )
        .optional()?)
    }

    /// Whether some item has this size and quick fingerprint. True means "very
    /// probably known": the phone skips sending it. False means certainly new.
    pub fn probably_known(&self, size: u64, quick: &str) -> Result<bool> {
        let c = self.conn();
        let n: i64 = c.query_row(
            "SELECT COUNT(*) FROM media WHERE size = ?1 AND quick = ?2",
            params![size as i64, quick],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    pub fn abs_path(&self, item: &MediaItem) -> PathBuf {
        self.root.join(rel_to_native(&item.rel_path))
    }

    // ---- ingest --------------------------------------------------------------

    /// Brings one file into the library, or reports that its bytes are already there.
    pub fn ingest(&self, inc: &Incoming) -> Result<Outcome> {
        let kind = meta::kind_of(inc.original_name)
            .ok_or_else(|| anyhow!("{} is not a photo or video Foto keeps", inc.original_name))?;
        let (hash, size) = hash::hash_file(inc.path)?;
        if let Some(expected) = inc.expected_hash {
            if !expected.eq_ignore_ascii_case(&hash) {
                if inc.transfer == Transfer::Move {
                    let _ = fs::remove_file(inc.path);
                }
                bail!(CorruptFile {
                    name: inc.original_name.to_string()
                });
            }
        }
        let quick = hash::quick_fingerprint(inc.path)?;
        let meta = meta::read_meta(inc.path, kind);
        let taken = meta
            .taken
            .or(inc.fallback_time)
            .or_else(|| meta::file_mtime(inc.path))
            .unwrap_or_else(|| Local::now().naive_local());
        let layout = self.layout()?;
        let wanted = layout.render(&template::Fill {
            taken,
            camera: meta.camera.as_deref(),
            kind,
            original_name: inc.original_name,
            source: inc.source,
        });

        let _guard = self.ingest_lock.lock();
        if let Some(existing) = self.by_hash(&hash)? {
            if inc.transfer == Transfer::Move {
                let _ = fs::remove_file(inc.path);
            }
            return Ok(Outcome::Duplicate { existing });
        }
        let rel = self.free_path(&wanted)?;
        let dest = self.root.join(&rel);
        fs::create_dir_all(dest.parent().unwrap())?;
        place_file(inc.path, &dest, &hash, inc.transfer)?;
        let rel_s = native_to_rel(&rel);
        let insert = self.conn().execute(
            "INSERT INTO media(hash, quick, size, rel_path, original_name, kind, taken_at, camera, source, imported_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                hash,
                quick,
                size as i64,
                rel_s,
                inc.original_name,
                kind.as_str(),
                taken.format(DATE_FMT).to_string(),
                meta.camera,
                inc.source,
                Local::now().naive_local().format(DATE_FMT).to_string()
            ],
        );
        if let Err(e) = insert {
            // Keep the disk and the catalog in agreement: take the file back out.
            let _ = fs::remove_file(&dest);
            return Err(e.into());
        }
        let item = self
            .by_hash(&hash)?
            .ok_or_else(|| anyhow!("stored item vanished"))?;
        Ok(Outcome::Imported { item })
    }

    /// A relative path that neither the disk nor the catalog uses yet:
    /// `IMG_1.jpg`, then `IMG_1 (2).jpg`, ...
    fn free_path(&self, wanted: &Path) -> Result<PathBuf> {
        let stem = wanted
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let ext = wanted.extension().map(|s| s.to_string_lossy().to_string());
        let parent = wanted.parent().map(Path::to_path_buf).unwrap_or_default();
        for n in 1..100_000 {
            let name = match (n, &ext) {
                (1, Some(e)) => format!("{stem}.{e}"),
                (1, None) => stem.clone(),
                (n, Some(e)) => format!("{stem} ({n}).{e}"),
                (n, None) => format!("{stem} ({n})"),
            };
            let cand = parent.join(name);
            let taken_on_disk = self.root.join(&cand).exists()
                || self
                    .root
                    .join(&cand)
                    .with_extension(part_ext(&cand))
                    .exists();
            let in_catalog: i64 = self.conn().query_row(
                "SELECT COUNT(*) FROM media WHERE rel_path = ?1",
                [native_to_rel(&cand)],
                |r| r.get(0),
            )?;
            if !taken_on_disk && in_catalog == 0 {
                return Ok(cand);
            }
        }
        bail!("no free file name for {}", wanted.display())
    }

    /// Copies every photo and video under `folder` (a camera card, a backup) into the library.
    pub fn import_folder(
        &self,
        folder: &Path,
        source: &str,
        mut progress: impl FnMut(&Path, &Result<Outcome>),
    ) -> ImportReport {
        let mut report = ImportReport::default();
        for entry in walkdir::WalkDir::new(folder)
            .follow_links(false)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if path.starts_with(self.root.join(FOTO_DIR)) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if meta::kind_of(&name).is_none() {
                report.skipped += 1;
                continue;
            }
            let res = self.ingest(&Incoming {
                path,
                original_name: &name,
                source,
                fallback_time: None,
                expected_hash: None,
                transfer: Transfer::Copy,
            });
            match &res {
                Ok(Outcome::Imported { .. }) => report.imported += 1,
                Ok(Outcome::Duplicate { .. }) => report.duplicates += 1,
                Err(e) => report.failed.push(format!("{}: {e:#}", path.display())),
            }
            progress(path, &res);
        }
        report
    }

    /// Brings the catalog in line with the library folder: indexes files put
    /// there by hand (in place, not moved), reports duplicates among them, and
    /// marks catalog items whose file has gone.
    pub fn scan(&self) -> Result<ScanReport> {
        let mut report = ScanReport::default();
        // Items whose file is gone first, so a file moved by hand is followed below.
        let all: Vec<(i64, String)> = {
            let c = self.conn();
            let mut st = c.prepare("SELECT id, rel_path FROM media WHERE missing = 0")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (id, rel) in all {
            if !self.root.join(rel_to_native(&rel)).exists() {
                self.conn()
                    .execute("UPDATE media SET missing = 1 WHERE id = ?1", [id])?;
                report.missing += 1;
            }
        }
        let foto = self.root.join(FOTO_DIR);
        for entry in walkdir::WalkDir::new(&self.root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| e.path() != foto)
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(kind) = meta::kind_of(&name) else {
                report.skipped += 1;
                continue;
            };
            let rel = native_to_rel(entry.path().strip_prefix(&self.root)?);
            let known: Option<i64> = self
                .conn()
                .query_row("SELECT id FROM media WHERE rel_path = ?1", [&rel], |r| {
                    r.get(0)
                })
                .optional()?;
            if let Some(id) = known {
                self.conn()
                    .execute("UPDATE media SET missing = 0 WHERE id = ?1", [id])?;
                report.already_known += 1;
                continue;
            }
            let (hash, size) = hash::hash_file(entry.path())?;
            let _guard = self.ingest_lock.lock();
            if let Some(existing) = self.by_hash(&hash)? {
                if existing.missing {
                    // The file was moved by hand: follow it.
                    self.conn().execute(
                        "UPDATE media SET rel_path = ?1, missing = 0 WHERE id = ?2",
                        params![rel, existing.id],
                    )?;
                    report.already_known += 1;
                    report.missing = report.missing.saturating_sub(1);
                } else {
                    report.duplicates.push(DuplicateFile {
                        path: rel,
                        same_as: existing.rel_path,
                    });
                }
                continue;
            }
            let quick = hash::quick_fingerprint(entry.path())?;
            let m = meta::read_meta(entry.path(), kind);
            let taken = m
                .taken
                .or_else(|| meta::file_mtime(entry.path()))
                .unwrap_or_else(|| Local::now().naive_local());
            self.conn().execute(
                "INSERT INTO media(hash, quick, size, rel_path, original_name, kind, taken_at, camera, source, imported_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'Library folder', ?9)",
                params![
                    hash,
                    quick,
                    size as i64,
                    rel,
                    name,
                    kind.as_str(),
                    taken.format(DATE_FMT).to_string(),
                    m.camera,
                    Local::now().naive_local().format(DATE_FMT).to_string()
                ],
            )?;
            report.indexed += 1;
        }
        Ok(report)
    }

    // ---- reorganize ----------------------------------------------------------

    /// Where every item would go under `layout`, for the ones that would move.
    pub fn plan_reorganize(&self, layout: &Layout) -> Result<Vec<PlannedMove>> {
        layout.validate()?;
        let items = self.list(0, i64::MAX as u64)?;
        let mut claimed = std::collections::HashSet::new();
        let mut plan = Vec::new();
        for it in items.iter().filter(|i| !i.missing) {
            let taken = NaiveDateTime::parse_from_str(&it.taken_at, DATE_FMT)
                .unwrap_or_else(|_| Local::now().naive_local());
            let wanted = layout.render(&template::Fill {
                taken,
                camera: it.camera.as_deref(),
                kind: it.kind,
                original_name: &it.original_name,
                source: &it.source,
            });
            let mut to = native_to_rel(&wanted);
            if to.eq_ignore_ascii_case(&it.rel_path) {
                claimed.insert(to.to_lowercase());
                continue;
            }
            let stem = wanted
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let ext = wanted
                .extension()
                .map(|s| format!(".{}", s.to_string_lossy()))
                .unwrap_or_default();
            let parent = wanted.parent().map(native_to_rel).unwrap_or_default();
            let mut n = 2;
            while claimed.contains(&to.to_lowercase()) || self.occupied_by_other(&to, it.id)? {
                let name = format!("{stem} ({n}){ext}");
                to = if parent.is_empty() {
                    name
                } else {
                    format!("{parent}/{name}")
                };
                n += 1;
            }
            claimed.insert(to.to_lowercase());
            plan.push(PlannedMove {
                id: it.id,
                from: it.rel_path.clone(),
                to,
            });
        }
        Ok(plan)
    }

    fn occupied_by_other(&self, rel: &str, id: i64) -> Result<bool> {
        let other: Option<i64> = self
            .conn()
            .query_row("SELECT id FROM media WHERE rel_path = ?1", [rel], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(match other {
            Some(o) => o != id,
            None => self.root.join(rel_to_native(rel)).exists(),
        })
    }

    /// Moves files to match `layout` and makes it the library's layout. Each
    /// move is written to a journal first, so a crash mid-way is finished on
    /// the next open.
    pub fn reorganize(
        &self,
        layout: &Layout,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<usize> {
        let plan = self.plan_reorganize(layout)?;
        // Moves into a path another planned move is leaving go through a temporary name.
        let total = plan.len();
        {
            let c = self.conn();
            let tx = c.unchecked_transaction()?;
            for m in &plan {
                tx.execute(
                    "INSERT OR REPLACE INTO moves(media_id, from_rel, to_rel) VALUES (?1, ?2, ?3)",
                    params![m.id, m.from, m.to],
                )?;
            }
            tx.commit()?;
        }
        // First every file to a name nobody wants, then to its target: no move
        // can land on a file that has not left yet.
        let staged: Vec<(i64, String, String, String)> = plan
            .iter()
            .map(|m| {
                (
                    m.id,
                    m.from.clone(),
                    format!("{}.foto-move-{}", m.from, m.id),
                    m.to.clone(),
                )
            })
            .collect();
        for (id, from, tmp, _) in &staged {
            fs::rename(
                self.root.join(rel_to_native(from)),
                self.root.join(rel_to_native(tmp)),
            )?;
            let c = self.conn();
            c.execute(
                "UPDATE media SET rel_path = ?1 WHERE id = ?2",
                params![tmp, id],
            )?;
            c.execute(
                "UPDATE moves SET from_rel = ?1 WHERE media_id = ?2",
                params![tmp, id],
            )?;
        }
        for (i, (id, _, tmp, to)) in staged.iter().enumerate() {
            let dest = self.root.join(rel_to_native(to));
            fs::create_dir_all(dest.parent().unwrap())?;
            fs::rename(self.root.join(rel_to_native(tmp)), &dest)?;
            let c = self.conn();
            c.execute(
                "UPDATE media SET rel_path = ?1 WHERE id = ?2",
                params![to, id],
            )?;
            c.execute("DELETE FROM moves WHERE media_id = ?1", [id])?;
            drop(c);
            progress(i + 1, total);
        }
        self.set_layout(layout)?;
        for m in &plan {
            remove_empty_dirs(&self.root, &self.root.join(rel_to_native(&m.from)));
        }
        Ok(total)
    }

    fn finish_interrupted_moves(&self) -> Result<()> {
        let pending: Vec<(i64, String, String)> = {
            let c = self.conn();
            let mut st = c.prepare("SELECT media_id, from_rel, to_rel FROM moves")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (id, from, to) in pending {
            let src = self.root.join(rel_to_native(&from));
            let dst = self.root.join(rel_to_native(&to));
            let c = self.conn();
            if src.exists() && !dst.exists() {
                // Finish the move that was cut short.
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::rename(&src, &dst)?;
            }
            if dst.exists() {
                c.execute(
                    "UPDATE media SET rel_path = ?1 WHERE id = ?2",
                    params![to, id],
                )?;
            } else if src.exists() {
                c.execute(
                    "UPDATE media SET rel_path = ?1 WHERE id = ?2",
                    params![from, id],
                )?;
            }
            c.execute("DELETE FROM moves WHERE media_id = ?1", [id])?;
        }
        Ok(())
    }
}

/// Error for a file whose bytes do not match the hash its sender computed.
#[derive(Debug)]
pub struct CorruptFile {
    pub name: String,
}
impl std::fmt::Display for CorruptFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} arrived damaged (its checksum does not match) and was not stored",
            self.name
        )
    }
}
impl std::error::Error for CorruptFile {}

const COLS: &str =
    "id, hash, size, rel_path, original_name, kind, taken_at, camera, source, imported_at, missing";

fn row_item(r: &rusqlite::Row) -> rusqlite::Result<MediaItem> {
    Ok(MediaItem {
        id: r.get(0)?,
        hash: r.get(1)?,
        size: r.get::<_, i64>(2)? as u64,
        rel_path: r.get(3)?,
        original_name: r.get(4)?,
        kind: MediaKind::parse(&r.get::<_, String>(5)?),
        taken_at: r.get(6)?,
        camera: r.get(7)?,
        source: r.get(8)?,
        imported_at: r.get(9)?,
        missing: r.get::<_, i64>(10)? != 0,
    })
}

/// Catalog paths always use `/`.
pub fn native_to_rel(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

pub fn rel_to_native(rel: &str) -> PathBuf {
    rel.split('/').collect()
}

fn part_ext(p: &Path) -> String {
    match p.extension() {
        Some(e) => format!("{}.foto-part", e.to_string_lossy()),
        None => "foto-part".into(),
    }
}

/// Puts `src` at `dest` so that `dest` only ever exists complete and verified.
fn place_file(src: &Path, dest: &Path, hash: &str, transfer: Transfer) -> Result<()> {
    if dest.exists() {
        bail!("{} already exists", dest.display());
    }
    if transfer == Transfer::Move && fs::rename(src, dest).is_ok() {
        // Same volume: the bytes we hashed are the bytes now at dest.
        return Ok(());
    }
    let part = dest.with_extension(part_ext(dest));
    let result = (|| -> Result<()> {
        let mut input = fs::File::open(src)?;
        let mut out = fs::File::create(&part)?;
        let mut hasher = blake3::Hasher::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            hasher.update(&buf[..n]);
        }
        out.sync_all()?;
        drop(out);
        // Read the copy back: the disk must hold what we hashed.
        let (written, _) = hash::hash_file(&part)?;
        if written != hash || hasher.finalize().to_hex().as_str() != hash {
            bail!("the copy of {} does not match the original", src.display());
        }
        if let Ok(m) = fs::metadata(src).and_then(|m| m.modified()) {
            let _ = fs::File::options()
                .write(true)
                .open(&part)
                .and_then(|f| f.set_modified(m));
        }
        fs::rename(&part, dest)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    } else if transfer == Transfer::Move {
        let _ = fs::remove_file(src);
    }
    result
}

/// Removes now-empty folders from `file`'s parent up to (not including) `root`.
fn remove_empty_dirs(root: &Path, file: &Path) {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d == root || !d.starts_with(root) || fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

#[cfg(test)]
mod tests;
