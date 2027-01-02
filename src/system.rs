//! Locations of Windows folders and programs.
//!
//! The app runs as administrator, so these come from the Windows API and not
//! from the search path or environment variables, which other programs running
//! as the same user can change.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf, Prefix};

use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::SystemInformation::{
    GetSystemDirectoryW, GetSystemWindowsDirectoryW,
};
use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath};

/// The Windows folder, e.g. `C:\Windows`.
pub fn windows_dir() -> io::Result<PathBuf> {
    // SAFETY: `read_path` passes a valid buffer and its length.
    read_path(|buf, len| unsafe { GetSystemWindowsDirectoryW(buf, len) })
}

/// The system folder, e.g. `C:\Windows\System32`.
pub fn system_dir() -> io::Result<PathBuf> {
    // SAFETY: `read_path` passes a valid buffer and its length.
    read_path(|buf, len| unsafe { GetSystemDirectoryW(buf, len) })
}

/// The letter of the drive Windows is installed on, e.g. `C`.
pub fn system_drive() -> io::Result<char> {
    drive_letter(&windows_dir()?)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Windows is not on a drive letter"))
}

fn drive_letter(path: &Path) -> Option<char> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    match prefix.kind() {
        Prefix::Disk(letter) if letter.is_ascii_alphabetic() => Some(letter.into()),
        _ => None,
    }
}

/// The user's local application data folder, e.g. `C:\Users\me\AppData\Local`.
pub fn local_app_data() -> io::Result<PathBuf> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: the folder id and the output pointer are valid. On success the
    // string is null-terminated. It must be freed whether or not the call works.
    unsafe {
        let result =
            SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, std::ptr::null_mut(), &mut raw);
        let path = if result >= 0 && !raw.is_null() {
            let len = (0..).take_while(|&i| *raw.add(i) != 0).count();
            Ok(to_path(std::slice::from_raw_parts(raw, len)))
        } else {
            Err(io::Error::from_raw_os_error(result))
        };
        CoTaskMemFree(raw as _);
        path
    }
}

/// The full path of a program that comes with Windows, given its name without
/// the extension. With a bare name, Windows would look in the folder of this
/// app first (often Downloads) and run whatever it found there.
pub fn program(name: &str) -> io::Result<PathBuf> {
    let mut path = system_dir()?;
    if name == "powershell" {
        path.push(r"WindowsPowerShell\v1.0");
    }
    path.push(format!("{name}.exe"));
    Ok(path)
}

/// Calls a Windows function that fills a buffer with a path. It returns the
/// length written, or the size it needs when the buffer is too small.
fn read_path(get: impl Fn(*mut u16, u32) -> u32) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 260];
    loop {
        let len = get(buf.as_mut_ptr(), buf.len() as u32) as usize;
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        if len < buf.len() {
            return Ok(to_path(&buf[..len]));
        }
        buf.resize(len + 1, 0);
    }
}

fn to_path(wide: &[u16]) -> PathBuf {
    PathBuf::from(OsString::from_wide(wide))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_program_the_app_runs() {
        for name in [
            "chkdsk", "cleanmgr", "cmd", "cscript", "ipconfig", "net", "netsh", "powershell",
            "sc", "sfc",
        ] {
            let path = program(name).unwrap();
            assert!(path.is_absolute(), "{}", path.display());
            assert!(path.starts_with(windows_dir().unwrap()), "{}", path.display());
            // Windows Server editions may come without Disk Cleanup.
            if name != "cleanmgr" {
                assert!(path.is_file(), "{}", path.display());
            }
        }
    }

    #[test]
    fn drive_letter_accepts_only_drives() {
        assert_eq!(drive_letter(Path::new(r"D:\Windows")), Some('D'));
        assert_eq!(drive_letter(Path::new(r"\\server\share\Windows")), None);
        assert_eq!(drive_letter(Path::new(r"C & calc")), None);
        assert!(system_drive().is_ok());
    }

    #[test]
    fn finds_the_local_app_data_folder() {
        let path = local_app_data().unwrap();
        assert!(path.is_absolute() && path.is_dir(), "{}", path.display());
    }
}
