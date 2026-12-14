//! Mounted drives with a `DCIM` folder: camera cards, card readers, cameras in
//! mass-storage mode.

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use std::fs;
use std::path::{Path, PathBuf};

use crate::{is_media, Device, DeviceKind, EachFile, Listing, Put, PutFile, RemoteFile, Source};

pub struct Drives {
    /// Folders whose children are mount points (`/media/<user>`, `/Volumes`),
    /// or on Windows the drive roots themselves.
    roots: Vec<PathBuf>,
    /// On Windows each root is a drive; elsewhere each child of a root is.
    roots_are_drives: bool,
}

impl Drives {
    pub fn system() -> Drives {
        if cfg!(windows) {
            // A: and B: are floppies, C: is the system drive.
            let roots = ('D'..='Z')
                .map(|c| PathBuf::from(format!("{c}:\\")))
                .collect();
            Drives {
                roots,
                roots_are_drives: true,
            }
        } else {
            let user = std::env::var("USER").unwrap_or_default();
            let roots = [
                format!("/media/{user}"),
                format!("/run/media/{user}"),
                "/media".into(),
                "/Volumes".into(),
            ]
            .into_iter()
            .map(PathBuf::from)
            .collect();
            Drives {
                roots,
                roots_are_drives: false,
            }
        }
    }

    /// For tests: each child of `parent` is a drive.
    pub fn under(parent: impl Into<PathBuf>) -> Drives {
        Drives {
            roots: vec![parent.into()],
            roots_are_drives: false,
        }
    }

    fn candidates(&self) -> Vec<PathBuf> {
        if self.roots_are_drives {
            return self.roots.clone();
        }
        let mut out = Vec::new();
        for r in &self.roots {
            if let Ok(rd) = fs::read_dir(r) {
                out.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
            }
        }
        out
    }
}

fn dcim(drive: &Path) -> Option<PathBuf> {
    let rd = fs::read_dir(drive).ok()?;
    rd.flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("dcim") && e.path().is_dir())
        .map(|e| e.path())
}

fn drive_name(p: &Path, is_drive_root: bool) -> String {
    if is_drive_root {
        format!("Drive {}", p.display().to_string().trim_end_matches('\\'))
    } else {
        p.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| p.display().to_string())
    }
}

impl Source for Drives {
    fn prefix(&self) -> &'static str {
        "drive:"
    }

    fn devices(&self) -> Vec<Device> {
        self.candidates()
            .into_iter()
            .filter(|d| dcim(d).is_some())
            .map(|d| Device {
                id: format!("drive:{}", d.display()),
                name: drive_name(&d, self.roots_are_drives),
                kind: DeviceKind::Drive,
            })
            .collect()
    }

    fn files(&self, device: &str, progress: &mut dyn FnMut(Listing)) -> Result<Vec<RemoteFile>> {
        let root = PathBuf::from(device.strip_prefix("drive:").context("not a drive")?);
        let dcim = dcim(&root).context("the drive has no DCIM folder any more")?;
        let mut out = Vec::new();
        let mut stack = vec![dcim];
        let (mut done, mut known) = (0usize, 1usize);
        while let Some(dir) = stack.pop() {
            for e in fs::read_dir(&dir)?.flatten() {
                let p = e.path();
                let Ok(meta) = e.metadata() else { continue };
                if meta.is_dir() {
                    stack.push(p);
                    known += 1;
                } else if is_media(&e.file_name().to_string_lossy()) {
                    out.push(RemoteFile {
                        key: p
                            .strip_prefix(&root)
                            .unwrap_or(&p)
                            .to_string_lossy()
                            .replace('\\', "/"),
                        name: e.file_name().to_string_lossy().to_string(),
                        size: meta.len(),
                        modified: meta
                            .modified()
                            .ok()
                            .map(|m| DateTime::<Local>::from(m).naive_local()),
                    });
                }
            }
            done += 1;
            progress(Listing {
                files: out.len(),
                folders_done: done,
                folders_known: known,
            });
        }
        out.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(out)
    }

    fn local_path(&self, device: &str, file: &RemoteFile) -> Option<PathBuf> {
        Some(PathBuf::from(device.strip_prefix("drive:")?).join(&file.key))
    }

    fn read_each(&self, device: &str, files: &[RemoteFile], each: &mut EachFile) -> Result<()> {
        let root = PathBuf::from(device.strip_prefix("drive:").context("not a drive")?);
        for f in files {
            match fs::File::open(root.join(&f.key)) {
                Ok(mut file) => each(f, Ok(&mut file)),
                Err(e) => each(f, Err(e.into())),
            }
        }
        Ok(())
    }

    fn can_put(&self, _device: &str) -> bool {
        true
    }

    fn put_each(
        &self,
        device: &str,
        dest: &str,
        files: &[PutFile],
        each: &mut dyn FnMut(&PutFile, Put),
    ) -> Result<()> {
        let root = PathBuf::from(device.strip_prefix("drive:").context("not a drive")?);
        let base = dest.split('/').fold(root, |p, s| p.join(s));
        for f in files {
            let to = f.rel.split('/').fold(base.clone(), |p, s| p.join(s));
            let r = (|| -> Result<Put> {
                if let Ok(m) = fs::metadata(&to) {
                    return Ok(if m.len() == f.size {
                        Put::Already
                    } else {
                        Put::Failed(anyhow::anyhow!(
                            "{} is already taken by another file; left alone",
                            to.display()
                        ))
                    });
                }
                fs::create_dir_all(to.parent().context("no folder")?)?;
                let tmp = to.with_extension("foto-part");
                fs::copy(&f.local, &tmp)?;
                fs::rename(&tmp, &to)?;
                Ok(Put::Added)
            })();
            each(f, r.unwrap_or_else(Put::Failed));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_cards_with_dcim_and_their_photos() {
        let dir = tempfile::tempdir().unwrap();
        let card = dir.path().join("CANON_SD");
        fs::create_dir_all(card.join("DCIM/100CANON")).unwrap();
        fs::write(card.join("DCIM/100CANON/IMG_0001.CR3"), b"raw").unwrap();
        fs::write(card.join("DCIM/100CANON/IMG_0001.xmp"), b"sidecar").unwrap();
        fs::create_dir_all(dir.path().join("USBSTICK/docs")).unwrap();
        let d = Drives::under(dir.path());
        let devs = d.devices();
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].name, "CANON_SD");
        let mut last = Listing::default();
        let files = d.files(&devs[0].id, &mut |l| last = l).unwrap();
        assert_eq!(
            last,
            Listing {
                files: 1,
                folders_done: 2,
                folders_known: 2
            }
        );
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].key, "DCIM/100CANON/IMG_0001.CR3");
        let mut got = Vec::new();
        d.read_each(&devs[0].id, &files, &mut |_, r| {
            let mut s = Vec::new();
            r.unwrap().read_to_end(&mut s).unwrap();
            got.push(s);
        })
        .unwrap();
        assert_eq!(got, vec![b"raw".to_vec()]);
    }
}
