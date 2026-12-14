//! Phones on a USB cable, through Windows Portable Devices (WPD): the same API
//! Explorer uses to show "Pixel 8" or "Apple iPhone" under This PC.
//!
//! - Android: the phone must be unlocked and set to "File transfer" or "PTP"
//!   in its USB notification.
//! - iPhone: needs the Apple Devices app (or iTunes) for its driver, the phone
//!   unlocked and "Trust this computer" accepted. For original HEIC files set
//!   iPhone Settings > Photos > Transfer to Mac or PC > Keep Originals.
//!
//! Only the photo folders (DCIM, Pictures, Movies) at the top of each storage
//! are read: walking a whole phone over MTP takes minutes.

use anyhow::{anyhow, bail, Context, Result};
use chrono::NaiveDateTime;
use std::io::Read;

use windows::core::{GUID, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::Foundation::{GENERIC_READ, PROPERTYKEY};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToDouble};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IStream, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED, STGM_READ,
};

use crate::{is_media, is_photo_folder, Device, DeviceKind, EachFile, Listing, RemoteFile, Source};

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
    unsafe {
        let info: IPortableDeviceValues =
            CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)?;
        let name = wide("Foto");
        info.SetStringValue(&WPD_CLIENT_NAME, PCWSTR(name.as_ptr()))?;
        info.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 1)?;
        info.SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 0)?;
        info.SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0)?;
        info.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, GENERIC_READ.0)?;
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
