//! Plugged-in sources and watched folders, kept up to date in the background.
//!
//! - Every few seconds the connected devices (phones on a cable, camera cards)
//!   are listed. A new one is scanned for files the library has not had from
//!   it yet, and imported right away if the user said so for that device.
//! - Watched folders (the Bluetooth inbox) are checked for new photos and
//!   videos; a file is taken in once it has stopped growing.

use anyhow::Result;
use foto_core::{devices::DeviceFile, Outcome};
use foto_devices::{DeviceKind, RemoteFile};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::{Event, Shared};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    /// "phone" or "drive".
    pub kind: &'static str,
    /// "scanning", "ready", "importing" or "error".
    pub state: &'static str,
    /// Photos and videos on it.
    pub total: u64,
    /// Of those, ones this library has not had from it.
    pub new: u64,
    pub done: u64,
    /// While listing: folders read, and folders found so far.
    pub folders_done: u64,
    pub folders_known: u64,
    pub message: Option<String>,
    /// Import new files as soon as it is plugged in.
    pub auto: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WatchFolder {
    pub path: PathBuf,
    /// Shown as the source of what it brings in ("Bluetooth").
    pub label: String,
    /// Delete each original once the library holds its bytes.
    pub take: bool,
}

pub const WATCH_KEY: &str = "watch_folders";
const AUTO_KEY: &str = "auto_import_devices";

/// The folder Windows' Bluetooth receive wizard should save into.
pub fn default_inbox() -> PathBuf {
    dirs::picture_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Foto Inbox")
}

pub fn watch_folders(st: &Shared) -> Vec<WatchFolder> {
    let lib = st.library();
    match lib.setting::<Vec<WatchFolder>>(WATCH_KEY) {
        Ok(Some(v)) => v,
        _ => {
            let inbox = WatchFolder {
                path: default_inbox(),
                label: "Bluetooth".into(),
                take: true,
            };
            let _ = std::fs::create_dir_all(&inbox.path);
            let v = vec![inbox];
            let _ = lib.set_setting(WATCH_KEY, &v);
            v
        }
    }
}

pub fn check_watch_folders(st: &Shared, folders: &[WatchFolder]) -> Result<()> {
    let root = st.library().root().to_path_buf();
    for f in folders {
        if !f.path.is_absolute() {
            anyhow::bail!("{} is not a full path", f.path.display());
        }
        if f.path.starts_with(&root) || root.starts_with(&f.path) {
            anyhow::bail!(
                "{} overlaps the library folder; pick a folder outside it",
                f.path.display()
            );
        }
    }
    Ok(())
}

fn auto_ids(st: &Shared) -> Vec<String> {
    st.library()
        .setting::<Vec<String>>(AUTO_KEY)
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub fn set_auto(st: &Shared, id: &str, on: bool) -> Result<()> {
    let mut ids = auto_ids(st);
    ids.retain(|i| i != id);
    if on {
        ids.push(id.to_string());
    }
    st.library().set_setting(AUTO_KEY, &ids)?;
    st.devices
        .lock()
        .entry(id.to_string())
        .and_modify(|d| d.auto = on);
    publish(st);
    Ok(())
}

fn publish(st: &Shared) {
    let devices: Vec<DeviceView> = st.devices.lock().values().cloned().collect();
    st.emit(Event::Devices { devices });
}

fn update(st: &Shared, id: &str, f: impl FnOnce(&mut DeviceView)) {
    if let Some(d) = st.devices.lock().get_mut(id) {
        f(d);
    }
    publish(st);
}

/// Runs forever: device list and watched folders.
pub async fn run(st: Shared) {
    let mut tick = tokio::time::interval(Duration::from_secs(3));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let s = st.clone();
        let _ = tokio::task::spawn_blocking(move || {
            poll_devices(&s);
            poll_watch_folders(&s);
        })
        .await;
    }
}

pub fn poll_devices(st: &Shared) {
    let mut now = BTreeMap::new();
    for src in st.sources.iter() {
        for d in src.devices() {
            now.insert(d.id.clone(), d);
        }
    }
    let auto = auto_ids(st);
    let mut appeared = Vec::new();
    let changed = {
        let mut known = st.devices.lock();
        let before = known.len();
        known.retain(|id, _| now.contains_key(id));
        let mut changed = known.len() != before;
        for (id, d) in &now {
            if !known.contains_key(id) {
                known.insert(
                    id.clone(),
                    DeviceView {
                        id: id.clone(),
                        name: d.name.clone(),
                        kind: if d.kind == DeviceKind::Phone {
                            "phone"
                        } else {
                            "drive"
                        },
                        state: "scanning",
                        total: 0,
                        new: 0,
                        done: 0,
                        folders_done: 0,
                        folders_known: 0,
                        message: None,
                        auto: auto.contains(id),
                    },
                );
                appeared.push(id.clone());
                changed = true;
            }
        }
        changed
    };
    if changed {
        publish(st);
    }
    // A device that showed nothing (locked phone, Trust not yet tapped) is looked at again.
    let retry: Vec<String> = {
        let devs = st.devices.lock();
        let last = st.last_scan.lock();
        devs.values()
            .filter(|d| d.state == "error" || (d.state == "ready" && d.total == 0))
            .filter(|d| {
                last.get(&d.id)
                    .map(|t| t.elapsed() > Duration::from_secs(8))
                    .unwrap_or(true)
            })
            .map(|d| d.id.clone())
            .collect()
    };
    for id in retry {
        if !appeared.contains(&id) {
            scan(st, &id);
        }
    }
    for id in appeared {
        let s = st.clone();
        std::thread::spawn(move || {
            scan(&s, &id);
            let auto = s
                .devices
                .lock()
                .get(&id)
                .map(|d| d.auto && d.new > 0 && d.state == "ready")
                .unwrap_or(false);
            if auto {
                import(&s, &id);
            }
        });
    }
}

pub(crate) fn source_for(st: &Shared, id: &str) -> Option<usize> {
    st.sources.iter().position(|s| id.starts_with(s.prefix()))
}

/// The files on a device the library has not had from it.
fn new_files(st: &Shared, id: &str) -> Result<(usize, Vec<RemoteFile>)> {
    let src = source_for(st, id).ok_or_else(|| anyhow::anyhow!("unknown device"))?;
    let mut last = std::time::Instant::now();
    let files = st.sources[src].files(id, &mut |l| {
        // At most a few updates a second: a big phone lists tens of thousands.
        if last.elapsed() > Duration::from_millis(300) {
            last = std::time::Instant::now();
            update(st, id, |d| {
                d.done = l.files as u64;
                d.folders_done = l.folders_done as u64;
                d.folders_known = l.folders_known as u64;
            });
        }
    })?;
    let total = files.len();
    let lib = st.library();
    let source = &st.sources[src];
    let fresh = files
        .into_iter()
        .filter(|f| !lib.device_file_known(id, &f.key, f.size).unwrap_or(false))
        .filter(|f| {
            // A card on this computer: recognise photos the library has by their
            // fingerprint, as the phone page does, without copying them.
            match source.local_path(id, f) {
                Some(p) => !foto_core::hash::quick_fingerprint(&p)
                    .map(|q| lib.probably_known(f.size, &q).unwrap_or(false))
                    .unwrap_or(false),
                None => true,
            }
        })
        .collect();
    Ok((total, fresh))
}

pub fn scan(st: &Shared, id: &str) {
    st.last_scan
        .lock()
        .insert(id.to_string(), std::time::Instant::now());
    update(st, id, |d| {
        d.state = "scanning";
        d.done = 0;
        d.message = None;
    });
    match new_files(st, id) {
        Ok((total, fresh)) => update(st, id, |d| {
            d.state = "ready";
            d.done = 0;
            d.total = total as u64;
            d.new = fresh.len() as u64;
        }),
        Err(e) => update(st, id, |d| {
            d.state = "error";
            d.message = Some(format!("{e:#}"));
        }),
    }
}

/// Copies every new file from a device into the library. Runs on the caller's thread.
pub fn import(st: &Shared, id: &str) {
    {
        let mut devs = st.devices.lock();
        match devs.get_mut(id) {
            Some(d) if d.state != "importing" => {
                d.state = "importing";
                d.done = 0;
                d.message = None;
            }
            _ => return,
        }
    }
    publish(st);
    let name = st
        .devices
        .lock()
        .get(id)
        .map(|d| d.name.clone())
        .unwrap_or_default();
    let label = format!("{name} (cable)");
    let res = (|| -> Result<(u64, u64, u64)> {
        let (_, fresh) = new_files(st, id)?;
        let total = fresh.len() as u64;
        update(st, id, |d| d.new = total);
        let src = source_for(st, id).ok_or_else(|| anyhow::anyhow!("unknown device"))?;
        let lib = st.library();
        let (mut imported, mut dups, mut failed, mut done) = (0u64, 0u64, 0u64, 0u64);
        st.sources[src].read_each(id, &fresh, &mut |f, reader| {
            let res = reader.and_then(|r| {
                lib.import_from_device(
                    &DeviceFile {
                        device: id,
                        key: &f.key,
                        name: &f.name,
                        size: f.size,
                        modified: f.modified,
                        source: &label,
                    },
                    r,
                )
            });
            match res {
                Ok(Outcome::Imported { item }) => {
                    imported += 1;
                    st.emit(Event::Imported {
                        item,
                        device: label.clone(),
                    });
                }
                Ok(Outcome::Duplicate { existing }) => {
                    dups += 1;
                    st.emit(Event::Duplicate {
                        name: f.name.clone(),
                        existing,
                        device: label.clone(),
                    });
                }
                Err(e) => {
                    failed += 1;
                    st.emit(Event::Failed {
                        name: f.name.clone(),
                        error: format!("{e:#}"),
                        device: label.clone(),
                    });
                }
            }
            done += 1;
            st.emit(Event::Task {
                kind: "device".into(),
                done,
                total,
                label: f.name.clone(),
            });
            update(st, id, |d| d.done = done);
        })?;
        Ok((imported, dups, failed))
    })();
    let summary = match &res {
        Ok((i, d, f)) => format!(
            "{name}: {i} new, {d} already in the library{}",
            if *f > 0 {
                format!(", {f} failed (plug in again to retry)")
            } else {
                String::new()
            }
        ),
        Err(e) => format!("{name}: {e:#}"),
    };
    st.emit(Event::TaskDone {
        kind: "device".into(),
        summary,
    });
    // Count again: what is left is what failed.
    if st.devices.lock().contains_key(id) {
        scan(st, id);
    }
}

/// Files seen on the previous poll, to tell a finished file from one still being written.
pub type Seen = std::collections::HashMap<PathBuf, (u64, SystemTime)>;

pub fn poll_watch_folders(st: &Shared) {
    let folders = watch_folders(st);
    let lib = st.library();
    let mut seen = st.watch_seen.lock();
    let mut still_there = std::collections::HashSet::new();
    for f in &folders {
        let folder_id = format!("folder:{}", f.path.display());
        for entry in walkdir::WalkDir::new(&f.path)
            .max_depth(4)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path().to_path_buf();
            let name = entry.file_name().to_string_lossy().to_string();
            if !foto_devices::is_media(&name) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let (size, mtime) = (
                meta.len(),
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            );
            still_there.insert(path.clone());
            let stable = seen.get(&path) == Some(&(size, mtime))
                && mtime
                    .elapsed()
                    .map(|e| e > Duration::from_secs(2))
                    .unwrap_or(true);
            seen.insert(path.clone(), (size, mtime));
            if !stable || size == 0 {
                continue;
            }
            let key = format!(
                "{}|{}",
                rel(&path, &f.path),
                mtime
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0)
            );
            if lib
                .device_file_known(&folder_id, &key, size)
                .unwrap_or(false)
            {
                continue;
            }
            match lib.import_watched(&folder_id, &path, &key, &f.label, f.take) {
                Ok(Outcome::Imported { item }) => st.emit(Event::Imported {
                    item,
                    device: f.label.clone(),
                }),
                Ok(Outcome::Duplicate { existing }) => st.emit(Event::Duplicate {
                    name,
                    existing,
                    device: f.label.clone(),
                }),
                Err(e) => st.emit(Event::Failed {
                    name,
                    error: format!("{e:#}"),
                    device: f.label.clone(),
                }),
            }
        }
    }
    seen.retain(|p, _| still_there.contains(p));
}

fn rel(path: &Path, base: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Opens Windows' "Receive files over Bluetooth" window.
pub fn bluetooth_receive() -> Result<()> {
    #[cfg(windows)]
    {
        std::process::Command::new("fsquirt.exe")
            .arg("-receive")
            .spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        anyhow::bail!("receiving over Bluetooth from Foto works on Windows; on this system, receive with the system's Bluetooth tool into the inbox folder")
    }
}

pub type Sources = Arc<Vec<Box<dyn foto_devices::Source>>>;
