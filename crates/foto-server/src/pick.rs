//! The system's own "choose a folder" dialog, shown by the computer Foto runs on.

use anyhow::Result;
use std::path::PathBuf;

/// The folder the user chose, or `None` when they cancelled.
#[cfg(windows)]
pub fn folder() -> Result<Option<PathBuf>> {
    // The dialog wants a single-threaded apartment of its own.
    std::thread::spawn(|| unsafe {
        use windows::core::w;
        use windows::Win32::System::Com::*;
        use windows::Win32::UI::Shell::*;
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        d.SetOptions(d.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        d.SetTitle(w!("Choose a folder to bring into the library"))?;
        if d.Show(None).is_err() {
            return Ok(None); // cancelled
        }
        let p = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let s = p.to_string()?;
        CoTaskMemFree(Some(p.0 as *const _));
        Ok(Some(PathBuf::from(s)))
    })
    .join()
    .map_err(|_| anyhow::anyhow!("the folder dialog failed"))?
}

/// Elsewhere: zenity or kdialog when installed.
#[cfg(not(windows))]
pub fn folder() -> Result<Option<PathBuf>> {
    for (cmd, args) in [
        ("zenity", &["--file-selection", "--directory"][..]),
        ("kdialog", &["--getexistingdirectory"][..]),
    ] {
        if let Ok(out) = std::process::Command::new(cmd).args(args).output() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return Ok((!s.is_empty()).then(|| PathBuf::from(s)));
        }
    }
    anyhow::bail!("no folder dialog on this system; type the path instead")
}
