//! Phones on a USB cable, through Windows Portable Devices (WPD): the same API
//! Explorer uses to show "Pixel 8" or "Apple iPhone" under This PC.
//!
//! - Android: the phone must be unlocked and set to "File transfer" or "PTP"
//!   in its USB notification.
//! - iPhone: needs the Apple Devices app (or iTunes) for its driver, the phone
//!   unlocked and "Trust this computer" accepted. For original HEIC files set
//!   iPhone Settings > Photos > Transfer to Mac or PC > Keep Originals.
//!
//! Adding files (`put_each`) works on Android phones; iPhones only let Windows
//! read, so Foto refuses early with a pointer to Apple Devices.
//!
//! Only the photo folders (DCIM, Pictures, Movies) at the top of each storage
//! are read: walking a whole phone over MTP takes minutes.

use anyhow::{anyhow, bail, Context, Result};
use chrono::NaiveDateTime;
use std::io::Read;

use std::collections::HashMap;
use windows::core::{Interface, GUID, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, PROPERTYKEY};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToDouble};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IStream, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED, STGC_DEFAULT, STGM_READ,
};

use crate::{
    is_media, is_photo_folder, Device, DeviceKind, EachFile, Listing, Put, PutFile, RemoteFile,
    Source,
};

pub struct Wpd;

/// WPD needs COM on the calling thread; every call may come from a new worker thread.
fn com() {
    // S_FALSE (already initialised) and RPC_E_CHANGED_MODE are both fine to ignore:
    // WPD's free-threaded objects work from either apartment.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Takes a string WPD allocated, and frees it.
unsafe fn take(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const _));
    s
}

fn manager() -> Result<IPortableDeviceManager> {
    Ok(unsafe { CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER) }?)
}

fn device_ids(mgr: &IPortableDeviceManager) -> Result<Vec<String>> {
    unsafe {
        let _ = mgr.RefreshDeviceList();
        let mut count = 0u32;
        mgr.GetDevices(std::ptr::null_mut(), &mut count)?;
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut ids = vec![PWSTR::null(); count as usize];
        mgr.GetDevices(ids.as_mut_ptr(), &mut count)?;
        Ok(ids
            .into_iter()
            .take(count as usize)
            .map(|p| take(p))
            .collect())
    }
}

fn friendly_name(mgr: &IPortableDeviceManager, id: &str) -> String {
    let wid = wide(id);
    unsafe {
        let mut len = 0u32;
        if mgr
            .GetDeviceFriendlyName(PCWSTR(wid.as_ptr()), PWSTR::null(), &mut len)
            .is_err()
            || len == 0
        {
            return "Phone".into();
        }
        let mut buf = vec![0u16; len as usize];
        if mgr
            .GetDeviceFriendlyName(PCWSTR(wid.as_ptr()), PWSTR(buf.as_mut_ptr()), &mut len)
            .is_err()
        {
            return "Phone".into();
        }
        String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())])
    }
}

fn open(id: &str) -> Result<IPortableDevice> {
    open_for(id, GENERIC_READ.0)
}

fn open_for(id: &str, access: u32) -> Result<IPortableDevice> {
    unsafe {
        let info: IPortableDeviceValues =
            CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)?;
        let name = wide("Foto");
        info.SetStringValue(&WPD_CLIENT_NAME, PCWSTR(name.as_ptr()))?;
        info.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 1)?;
        info.SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 0)?;
        info.SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0)?;
        info.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, access)?;
        let device: IPortableDevice =
            CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER)?;
        let wid = wide(id);
        device
            .Open(PCWSTR(wid.as_ptr()), &info)
            .context("the phone did not let Foto in (is it unlocked, and set to File transfer?)")?;
        Ok(device)
    }
}

/// Children of a WPD object.
fn children(content: &IPortableDeviceContent, parent: &str) -> Result<Vec<String>> {
    let wparent = wide(parent);
    let mut out = Vec::new();
    unsafe {
        let en = content.EnumObjects(0, PCWSTR(wparent.as_ptr()), None)?;
        loop {
            let mut batch = [PWSTR::null(); 64];
            let mut fetched = 0u32;
            let hr: HRESULT = en.Next(&mut batch, &mut fetched);
            for p in batch.iter().take(fetched as usize) {
                out.push(take(*p));
            }
            if hr.is_err() {
                return Err(anyhow!(windows::core::Error::from(hr)));
            }
            if fetched == 0 || hr.0 == 1 {
                // S_FALSE: no more objects.
                break;
            }
        }
    }
    Ok(out)
}

struct ObjInfo {
    name: String,
    content_type: GUID,
    size: u64,
    modified: Option<NaiveDateTime>,
    unique: String,
}

fn keys() -> Result<IPortableDeviceKeyCollection> {
    unsafe {
        let k: IPortableDeviceKeyCollection =
            CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER)?;
        for key in [
            &WPD_OBJECT_NAME,
            &WPD_OBJECT_ORIGINAL_FILE_NAME,
            &WPD_OBJECT_CONTENT_TYPE,
            &WPD_OBJECT_SIZE,
            &WPD_OBJECT_DATE_MODIFIED,
            &WPD_OBJECT_PERSISTENT_UNIQUE_ID,
        ] {
            k.Add(key as *const PROPERTYKEY)?;
        }
        Ok(k)
    }
}

fn info(
    props: &IPortableDeviceProperties,
    keys: &IPortableDeviceKeyCollection,
    id: &str,
) -> Result<ObjInfo> {
    let wid = wide(id);
    unsafe {
        let v = props.GetValues(PCWSTR(wid.as_ptr()), keys)?;
        let name = v
            .GetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME)
            .map(|p| take(p))
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| v.GetStringValue(&WPD_OBJECT_NAME).map(|p| take(p)).ok())
            .unwrap_or_default();
        let content_type = v.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE).unwrap_or_default();
        let size = v
            .GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE)
            .unwrap_or(0);
        let modified = v
            .GetValue(&WPD_OBJECT_DATE_MODIFIED)
            .ok()
            .and_then(|mut pv| {
                let d = PropVariantToDouble(&pv).ok();
                let _ = PropVariantClear(&mut pv);
                d.and_then(ole_date)
            });
        let unique = v
            .GetStringValue(&WPD_OBJECT_PERSISTENT_UNIQUE_ID)
            .map(|p| take(p))
            .unwrap_or_default();
        Ok(ObjInfo {
            name,
            content_type,
            size,
            modified,
            unique,
        })
    }
}

/// OLE automation date (days since 1899-12-30) to wall-clock time.
fn ole_date(days: f64) -> Option<NaiveDateTime> {
    if !(1.0..2_958_465.0).contains(&days) {
        return None;
    }
    let base = chrono::NaiveDate::from_ymd_opt(1899, 12, 30)?.and_hms_opt(0, 0, 0)?;
    Some(base + chrono::Duration::milliseconds((days * 86_400_000.0).round() as i64))
}

fn values() -> Result<IPortableDeviceValues> {
    Ok(unsafe { CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER) }?)
}

/// Apple's phones only let Windows read.
fn is_apple(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("iphone") || n.contains("ipad") || n.contains("apple")
}

/// What is in each folder Foto writes to: name (lower case) -> (object id, size).
type Listed = HashMap<String, (String, u64)>;

struct Writer {
    content: IPortableDeviceContent,
    props: IPortableDeviceProperties,
    keys: IPortableDeviceKeyCollection,
    /// Folder object ids by path ("Pictures/Foto/2024").
    folders: HashMap<String, String>,
    listed: HashMap<String, Listed>,
}

impl Writer {
    fn list(&mut self, folder: &str) -> &mut Listed {
        if !self.listed.contains_key(folder) {
            let mut m = Listed::new();
            for c in children(&self.content, folder).unwrap_or_default() {
                if let Ok(i) = info(&self.props, &self.keys, &c) {
                    m.insert(i.name.to_lowercase(), (c, i.size));
                }
            }
            self.listed.insert(folder.to_string(), m);
        }
        self.listed.get_mut(folder).unwrap()
    }

    /// The folder at `path` under the storage, made where missing.
    fn folder(&mut self, path: &str) -> Result<String> {
        if let Some(id) = self.folders.get(path) {
            return Ok(id.clone());
        }
        let (parent_path, name) = path.rsplit_once('/').unwrap_or(("", path));
        let parent = self.folder(parent_path)?;
        let id = match self.list(&parent).get(&name.to_lowercase()) {
            Some((id, _)) => id.clone(),
            None => {
                let v = values()?;
                let (wp, wn) = (wide(&parent), wide(name));
                let id = unsafe {
                    v.SetStringValue(&WPD_OBJECT_PARENT_ID, PCWSTR(wp.as_ptr()))?;
                    v.SetStringValue(&WPD_OBJECT_NAME, PCWSTR(wn.as_ptr()))?;
                    v.SetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME, PCWSTR(wn.as_ptr()))?;
                    v.SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, &WPD_CONTENT_TYPE_FOLDER)?;
                    let mut id = PWSTR::null();
                    self.content
                        .CreateObjectWithPropertiesOnly(&v, &mut id)
                        .with_context(|| {
                            format!("could not make the folder {name} on the phone")
                        })?;
                    take(id)
                };
                self.list(&parent)
                    .insert(name.to_lowercase(), (id.clone(), 0));
                id
            }
        };
        self.folders.insert(path.to_string(), id.clone());
        Ok(id)
    }

    fn put(&mut self, folder: &str, f: &PutFile) -> Result<Put> {
        let name = f.rel.rsplit('/').next().unwrap_or(&f.rel).to_string();
        if let Some((_, size)) = self.list(folder).get(&name.to_lowercase()) {
            return Ok(if *size == f.size {
                Put::Already
            } else {
                Put::Failed(anyhow!(
                    "{name} is already on the phone with other content; left alone"
                ))
            });
        }
        let mut file = std::fs::File::open(&f.local)?;
        let lower = name.to_lowercase();
        let ext = lower.rsplit('.').next().unwrap_or("");
        let (kind, format) = match ext {
            "jpg" | "jpeg" => (WPD_CONTENT_TYPE_IMAGE, WPD_OBJECT_FORMAT_EXIF),
            "png" | "gif" | "bmp" | "webp" | "heic" | "heif" | "tif" | "tiff" | "dng" => {
                (WPD_CONTENT_TYPE_IMAGE, WPD_OBJECT_FORMAT_UNSPECIFIED)
            }
            "mp4" | "mov" | "m4v" | "3gp" | "avi" | "mkv" | "webm" => {
                (WPD_CONTENT_TYPE_VIDEO, WPD_OBJECT_FORMAT_UNSPECIFIED)
            }
            _ => (WPD_CONTENT_TYPE_UNSPECIFIED, WPD_OBJECT_FORMAT_UNSPECIFIED),
        };
        let v = values()?;
        let (wp, wn) = (wide(folder), wide(&name));
        let id = unsafe {
            v.SetStringValue(&WPD_OBJECT_PARENT_ID, PCWSTR(wp.as_ptr()))?;
            v.SetStringValue(&WPD_OBJECT_NAME, PCWSTR(wn.as_ptr()))?;
            v.SetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME, PCWSTR(wn.as_ptr()))?;
            v.SetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE, f.size)?;
            v.SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, &kind)?;
            v.SetGuidValue(&WPD_OBJECT_FORMAT, &format)?;
            let mut stream: Option<IStream> = None;
            let mut optimal = 0u32;
            self.content.CreateObjectWithPropertiesAndData(
                &v,
                &mut stream,
                &mut optimal,
                std::ptr::null_mut(),
            )?;
            let stream = stream.context("the phone gave no place to write to")?;
            let mut buf = vec![0u8; (optimal as usize).clamp(64 * 1024, 4 << 20)];
            loop {
                let n = std::io::Read::read(&mut file, &mut buf)?;
                if n == 0 {
                    break;
                }
                let mut at = 0;
                while at < n {
                    let mut wrote = 0u32;
                    stream
                        .Write(
                            buf[at..n].as_ptr() as *const _,
                            (n - at) as u32,
                            Some(&mut wrote),
                        )
                        .ok()?;
                    if wrote == 0 {
                        bail!("the phone stopped taking data");
                    }
                    at += wrote as usize;
                }
            }
            // Nothing is on the phone until the stream is committed.
            stream.Commit(STGC_DEFAULT)?;
            match stream.cast::<IPortableDeviceDataStream>() {
                Ok(ds) => ds.GetObjectID().map(|p| take(p)).unwrap_or_default(),
                Err(_) => String::new(),
            }
        };
        self.list(folder).insert(lower, (id, f.size));
        Ok(Put::Added)
    }
}

fn is_folder(t: &GUID) -> bool {
    *t == WPD_CONTENT_TYPE_FOLDER || *t == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT
}

impl Source for Wpd {
    fn prefix(&self) -> &'static str {
        "wpd:"
    }

    fn devices(&self) -> Vec<Device> {
        com();
        let Ok(mgr) = manager() else {
            return Vec::new();
        };
        let Ok(ids) = device_ids(&mgr) else {
            return Vec::new();
        };
        ids.into_iter()
            .map(|id| Device {
                name: friendly_name(&mgr, &id),
                id: format!("wpd:{id}"),
                kind: DeviceKind::Phone,
            })
            .collect()
    }

    fn files(&self, device: &str, progress: &mut dyn FnMut(Listing)) -> Result<Vec<RemoteFile>> {
        com();
        let id = device.strip_prefix("wpd:").context("not a WPD device")?;
        let dev = open(id)?;
        let content = unsafe { dev.Content()? };
        let props = unsafe { content.Properties()? };
        let keys = keys()?;
        // DEVICE -> storages ("Internal Storage") -> top folders. Photo folders
        // (DCIM, Pictures, Movies) are read first; a phone without any is read whole.
        let storages = children(&content, "DEVICE")?;
        if storages.is_empty() {
            bail!("the phone shows no storage yet: unlock it, tap \"Trust\" (iPhone) or choose \"File transfer\" (Android)");
        }
        let mut seen_names = Vec::new();
        let mut photo_tops = Vec::new();
        let mut other_tops = Vec::new();
        for s in &storages {
            for top in children(&content, s).unwrap_or_default() {
                let Ok(i) = info(&props, &keys, &top) else {
                    continue;
                };
                seen_names.push(i.name.clone());
                if is_media(&i.name) {
                    continue;
                }
                if is_photo_folder(&i.name) {
                    photo_tops.push((top, 0usize));
                } else if !i.name.starts_with('.') {
                    other_tops.push((top, 0usize));
                }
            }
        }
        let mut stack = if photo_tops.is_empty() {
            other_tops
        } else {
            photo_tops
        };
        let mut out = Vec::new();
        let (mut done, mut known) = (0usize, stack.len());
        while let Some((folder, depth)) = stack.pop() {
            for child in children(&content, &folder).unwrap_or_default() {
                let Ok(i) = info(&props, &keys, &child) else {
                    continue;
                };
                if is_media(&i.name) && !is_folder(&i.content_type) {
                    if i.size == 0 {
                        continue;
                    }
                    let key = if i.unique.is_empty() {
                        child.clone()
                    } else {
                        i.unique.clone()
                    };
                    out.push(RemoteFile {
                        key: format!("{key}|{child}"),
                        name: i.name,
                        size: i.size,
                        modified: i.modified,
                    });
                    if out.len() % 50 == 0 {
                        progress(Listing {
                            files: out.len(),
                            folders_done: done,
                            folders_known: known,
                        });
                    }
                } else if depth < 8
                    && !i.name.starts_with('.')
                    && (is_folder(&i.content_type) || !i.name.contains('.'))
                {
                    // A folder (or something without a file extension that may hold files).
                    stack.push((child, depth + 1));
                    known += 1;
                }
            }
            done += 1;
            progress(Listing {
                files: out.len(),
                folders_done: done,
                folders_known: known,
            });
        }
        unsafe {
            let _ = dev.Close();
        }
        if out.is_empty() {
            let shown = if seen_names.is_empty() {
                "nothing".to_string()
            } else {
                seen_names.join(", ")
            };
            bail!(
                "no photos visible yet (the phone shows: {shown}). Unlock it and tap \"Trust\" (iPhone) or choose \"File transfer\" (Android); Foto keeps looking"
            );
        }
        out.sort_by(|a, b| a.modified.cmp(&b.modified).then(a.name.cmp(&b.name)));
        Ok(out)
    }

    fn read_each(&self, device: &str, files: &[RemoteFile], each: &mut EachFile) -> Result<()> {
        com();
        let id = device.strip_prefix("wpd:").context("not a WPD device")?;
        let dev = open(id)?;
        let content = unsafe { dev.Content()? };
        let res = unsafe { content.Transfer()? };
        for f in files {
            // The key is "<persistent id>|<object id>"; reading needs the object id.
            let object = f.key.rsplit_once('|').map(|(_, o)| o).unwrap_or(&f.key);
            let wobj = wide(object);
            let mut optimal = 0u32;
            let mut stream: Option<IStream> = None;
            let opened = unsafe {
                res.GetStream(
                    PCWSTR(wobj.as_ptr()),
                    &WPD_RESOURCE_DEFAULT,
                    STGM_READ.0,
                    &mut optimal,
                    &mut stream,
                )
            };
            match (opened, stream) {
                (Ok(()), Some(s)) => {
                    let mut r = StreamReader { s };
                    each(f, Ok(&mut r));
                }
                (Err(e), _) => each(f, Err(anyhow!("could not open {}: {e}", f.name))),
                (Ok(()), None) => each(f, Err(anyhow!("could not open {}", f.name))),
            }
        }
        unsafe {
            let _ = dev.Close();
        }
        Ok(())
    }

    fn can_put(&self, device: &str) -> bool {
        !self
            .devices()
            .iter()
            .any(|d| d.id == device && is_apple(&d.name))
    }

    fn put_each(
        &self,
        device: &str,
        dest: &str,
        files: &[PutFile],
        each: &mut dyn FnMut(&PutFile, Put),
    ) -> Result<()> {
        if !self.can_put(device) {
            bail!("iPhones only let Windows read photos. Use \"Send to iPhone\": Foto fills a folder that the Apple Devices app syncs");
        }
        com();
        let id = device.strip_prefix("wpd:").context("not a WPD device")?;
        let dev = open_for(id, GENERIC_READ.0 | GENERIC_WRITE.0)?;
        let content = unsafe { dev.Content()? };
        let storage = children(&content, "DEVICE")?
            .into_iter()
            .next()
            .context("the phone shows no storage yet: unlock it and choose \"File transfer\"")?;
        let mut w = Writer {
            props: unsafe { content.Properties()? },
            content,
            keys: keys()?,
            folders: HashMap::from([(String::new(), storage)]),
            listed: HashMap::new(),
        };
        for f in files {
            let dir = match f.rel.rsplit_once('/') {
                Some((d, _)) => format!("{dest}/{d}"),
                None => dest.to_string(),
            };
            let r = w
                .folder(dir.trim_matches('/'))
                .and_then(|folder| w.put(&folder, f));
            each(f, r.unwrap_or_else(Put::Failed));
        }
        unsafe {
            let _ = dev.Close();
        }
        Ok(())
    }
}

struct StreamReader {
    s: IStream,
}

impl Read for StreamReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut got = 0u32;
        let want = buf.len().min(u32::MAX as usize) as u32;
        let hr = unsafe {
            self.s
                .Read(buf.as_mut_ptr() as *mut _, want, Some(&mut got))
        };
        if hr.is_err() {
            return Err(std::io::Error::other(windows::core::Error::from(hr)));
        }
        Ok(got as usize)
    }
}
