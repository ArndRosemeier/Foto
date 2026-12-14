//! Sources of photos that are plugged in rather than sent: phones on a USB
//! cable and camera cards.
//!
//! - [`wpd`] (Windows): phones as Windows sees them in Explorer, through the
//!   Windows Portable Devices API. Android phones in "File transfer" or "PTP"
//!   mode and iPhones (with the Apple Devices app or iTunes installed) both
//!   show up here.
//! - [`drives`]: any mounted drive with a `DCIM` folder (camera cards, card
//!   readers, cameras in mass-storage mode), on every system.
//!
//! A source lists and reads; the library decides what to keep. Some sources can
//! also add files to a device ([`Source::put_each`]), never removing anything.

use anyhow::Result;
use chrono::NaiveDateTime;
use std::io::Read;

pub mod drives;
#[cfg(windows)]
pub mod wpd;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceKind {
    /// A phone or tablet on a cable.
    Phone,
    /// A camera card, a camera, a USB stick.
    Drive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// Stable across reconnections where the system allows it.
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
}

#[derive(Debug, Clone)]
pub struct RemoteFile {
    /// The file's key on its device (object id, path).
    pub key: String,
    pub name: String,
    pub size: u64,
    pub modified: Option<NaiveDateTime>,
}

/// Called for each file with a reader on its bytes, or why it could not be opened.
pub type EachFile<'a> = dyn FnMut(&RemoteFile, Result<&mut dyn Read>) + 'a;

/// A library file to put on a device.
#[derive(Debug, Clone)]
pub struct PutFile {
    pub local: std::path::PathBuf,
    /// Where it goes under the destination folder, with `/` ("2024/2024-05 May/a.jpg").
    pub rel: String,
    pub size: u64,
}

/// What became of one file put on a device.
#[derive(Debug)]
pub enum Put {
    Added,
    /// A file of that name and size is there already.
    Already,
    Failed(anyhow::Error),
}

/// How far listing a device has got. The folder count grows as folders are found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Listing {
    pub files: usize,
    pub folders_done: usize,
    pub folders_known: usize,
}

pub trait Source: Send + Sync {
    /// The start of every device id this source hands out ("wpd:", "drive:").
    fn prefix(&self) -> &'static str;
    /// Devices connected now. One that cannot be read is left out.
    fn devices(&self) -> Vec<Device>;
    /// The photos and videos on a device. `progress` hears how far the listing is.
    fn files(&self, device: &str, progress: &mut dyn FnMut(Listing)) -> Result<Vec<RemoteFile>>;
    /// Where the file is on this computer's file system, when it is (a mounted
    /// card): lets the library recognise known photos without copying them.
    fn local_path(&self, _device: &str, _file: &RemoteFile) -> Option<std::path::PathBuf> {
        None
    }
    /// Opens the device once and hands each file's bytes to `each`, in order.
    fn read_each(&self, device: &str, files: &[RemoteFile], each: &mut EachFile) -> Result<()>;
    /// Whether [`Source::put_each`] can write to this device.
    fn can_put(&self, _device: &str) -> bool {
        false
    }
    /// Adds files under `dest` ("Pictures/Foto") on the device, keeping their
    /// sub-folders. Never overwrites or deletes: a name that is taken is left alone.
    fn put_each(
        &self,
        _device: &str,
        _dest: &str,
        _files: &[PutFile],
        _each: &mut dyn FnMut(&PutFile, Put),
    ) -> Result<()> {
        anyhow::bail!("Windows cannot write to this device")
    }
}

/// Every source this system has.
pub fn sources() -> Vec<Box<dyn Source>> {
    #[allow(unused_mut)]
    let mut out: Vec<Box<dyn Source>> = vec![Box::new(drives::Drives::system())];
    #[cfg(windows)]
    out.push(Box::new(wpd::Wpd));
    out
}

const MEDIA_EXT: &[&str] = &[
    "jpg", "jpeg", "png", "heic", "heif", "avif", "webp", "gif", "tif", "tiff", "bmp", "dng",
    "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf", "srw", "pef", "mp4", "mov", "m4v", "avi",
    "mkv", "3gp", "webm", "mts", "m2ts",
];

/// Whether Foto keeps files with this name (same list as foto-core's meta.rs).
pub fn is_media(name: &str) -> bool {
    match name.rsplit_once('.') {
        Some((_, ext)) => MEDIA_EXT.contains(&ext.to_lowercase().as_str()),
        None => false,
    }
}

/// Folders on a phone or card worth reading; everything else (apps, caches) is skipped.
pub fn is_photo_folder(name: &str) -> bool {
    let n = name.to_lowercase();
    ["dcim", "pictures", "movies"].contains(&n.as_str())
}
