//! Putting library photos onto phones, only ever adding.
//!
//! - iPhone: Windows may only read from it, so Foto fills a folder that the
//!   Apple Devices app syncs to the phone, then opens Apple Devices.
//! - Android (and anything else Windows can write to): copied over the cable
//!   into `Pictures/Foto`, keeping the library's folders.

use anyhow::{bail, Context, Result};
use foto_core::phones::{PhoneSet, SETS_KEY};
use foto_devices::{Put, PutFile};
use serde::Serialize;
use std::path::{Path, PathBuf};

use super::{Event, Shared};

/// Where on an Android phone Foto puts photos.
pub const PHONE_DEST: &str = "Pictures/Foto";

#[derive(Debug, Clone, Serialize)]
pub struct SetView {
    #[serde(flatten)]
    pub set: PhoneSet,
    pub missing: u64,
    pub missing_bytes: u64,
    /// Plugged in now.
    pub connected: bool,
}

pub fn sets(st: &Shared) -> Vec<PhoneSet> {
    st.library()
        .setting::<Vec<PhoneSet>>(SETS_KEY)
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub fn views(st: &Shared) -> Result<Vec<SetView>> {
    let lib = st.library();
    let devices = st.devices.lock().clone();
    sets(st)
        .into_iter()
        .map(|set| {
            let missing = lib.missing_on_phone(&set)?;
            Ok(SetView {
                connected: devices.contains_key(&set.device),
                missing: missing.len() as u64,
                missing_bytes: missing.iter().map(|i| i.size).sum(),
                set,
            })
        })
        .collect()
}

/// Whether a phone's name says it is an iPhone or iPad.
pub fn is_apple(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("iphone") || n.contains("ipad") || n.contains("apple")
}

/// Where the folder for an iPhone goes by default: beside the library, so hard
/// links work (same drive) and the library's own scan never sees it.
pub fn default_folder(library: &Path, phone: &str) -> PathBuf {
    let name: String = phone
        .chars()
        .map(|c| {
            if "<>:\"/\\|?*".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let leaf = format!("Foto for {}", name.trim());
    match library.parent() {
        Some(p) if p != library => p.join(leaf),
        _ => library.join(foto_core::FOTO_DIR).join(leaf),
    }
}

pub fn save(st: &Shared, sets: Vec<PhoneSet>) -> Result<()> {
    let lib = st.library();
    for s in &sets {
        if s.mode == "folder" {
            let f = s.folder.as_ref().context("choose a folder for the phone")?;
            if !f.is_absolute() {
                bail!("the folder for {} must be a full path", s.name);
            }
            let inside =
                f.starts_with(lib.root()) && !f.starts_with(lib.root().join(foto_core::FOTO_DIR));
            if inside || lib.root().starts_with(f) {
                bail!("the folder for {} must be outside the library", s.name);
            }
        } else if s.mode != "device" {
            bail!("unknown mode {}", s.mode);
        }
    }
    lib.set_setting(SETS_KEY, &sets)
}

fn emit(st: &Shared, device: &str, state: &str, done: u64, total: u64, message: Option<String>) {
    st.emit(Event::PhoneSend {
        device: device.to_string(),
        state: state.to_string(),
        done,
        total,
        message,
    });
}

/// Adds what the phone lacks. Runs on a worker thread; reports by events.
pub fn send(st: &Shared, device: &str, open_apple: bool) {
    let res = (|| -> Result<String> {
        let set = sets(st)
            .into_iter()
            .find(|s| s.device == device)
            .context("choose what goes on this phone first")?;
        let lib = st.library();
        if set.mode == "folder" {
            let folder = set.folder.clone().context("no folder chosen")?;
            let r = lib.fill_folder(&set, &folder, |d, t| {
                emit(st, device, "sending", d, t, None)
            })?;
            let mut msg = format!(
                "{} added to {}{}",
                r.added,
                folder.display(),
                if r.failed.is_empty() {
                    String::new()
                } else {
                    format!(", {} could not be added: {}", r.failed.len(), r.failed[0])
                }
            );
            if open_apple {
                if let Err(e) = open_apple_devices() {
                    msg.push_str(&format!(". {e:#}"));
                }
            }
            return Ok(msg);
        }
        let src = super::devices::source_for(st, device).context("plug the phone in first")?;
        let source = &st.sources[src];
        if !source.can_put(device) {
            bail!("Windows cannot write to this phone. For an iPhone, choose \"Through Apple Devices\"");
        }
        let missing = lib.missing_on_phone(&set)?;
        let files: Vec<PutFile> = missing
            .iter()
            .map(|i| PutFile {
                local: lib.abs_path(i),
                rel: i.rel_path.clone(),
                size: i.size,
            })
            .collect();
        let total = files.len() as u64;
        let (mut added, mut already, mut failed, mut first_err) = (0u64, 0u64, 0u64, None);
        let mut done = 0u64;
        source.put_each(device, PHONE_DEST, &files, &mut |f, r| {
            done += 1;
            let item = missing.iter().find(|i| i.rel_path == f.rel);
            match r {
                Put::Added | Put::Already => {
                    if matches!(r, Put::Added) {
                        added += 1
                    } else {
                        already += 1
                    }
                    if let Some(i) = item {
                        let _ = lib.remember_put(device, i);
                    }
                }
                Put::Failed(e) => {
                    failed += 1;
                    first_err.get_or_insert_with(|| format!("{e:#}"));
                }
            }
            emit(st, device, "sending", done, total, None);
        })?;
        let mut msg = format!("{added} added to the phone in {PHONE_DEST}");
        if already > 0 {
            msg.push_str(&format!(", {already} were there already"));
        }
        if let Some(e) = first_err {
            msg.push_str(&format!(", {failed} failed: {e}"));
        }
        Ok(msg)
    })();
    match res {
        Ok(m) => emit(st, device, "done", 0, 0, Some(m)),
        Err(e) => emit(st, device, "error", 0, 0, Some(format!("{e:#}"))),
    }
}

/// Opens the Apple Devices app (or iTunes), or its Store page when neither is installed.
pub fn open_apple_devices() -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        let find = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "(Get-StartApps | Where-Object { $_.Name -like 'Apple Devices*' -or $_.Name -like 'iTunes*' } | Select-Object -First 1).AppID",
            ])
            .creation_flags(NO_WINDOW)
            .output();
        let app = find
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty());
        let target = match app {
            Some(id) => format!("shell:AppsFolder\\{id}"),
            None => "ms-windows-store://pdp/?productid=9NP83LWLPZ9K".to_string(),
        };
        std::process::Command::new("explorer.exe")
            .arg(target)
            .spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        bail!("Apple Devices is a Windows app; on a Mac, sync the folder with Finder")
    }
}
