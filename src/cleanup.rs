//! Deletes the contents of a folder without ever following links.
//!
//! The app runs as administrator and temporary folders can be written to by
//! other programs. If files were deleted by path, one of those programs could
//! swap a folder for a link between the check and the deletion, and make the
//! app delete files somewhere else. So each item is opened relative to its
//! already open parent, and checked and deleted through that same handle.

use std::fs::{File, OpenOptions};
use std::io;
use std::mem::offset_of;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    NtOpenFile, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
};
use windows_sys::Win32::Foundation::{RtlNtStatusToDosError, OBJ_DONT_REPARSE, UNICODE_STRING};
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfoEx, FileIdBothDirectoryInfo, GetFileInformationByHandleEx,
    SetFileInformationByHandle, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_DISPOSITION_FLAG_DELETE,
    FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_ID_BOTH_DIR_INFO, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, SYNCHRONIZE,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

/// An item found in a folder. What it is may change until it is opened.
struct Entry {
    name: Vec<u16>,
    looks_like_dir: bool,
}

/// Opens a folder to clean it. If the path is a link, it opens the link itself.
/// While it stays open, other programs cannot rename or delete it.
pub fn open_folder(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// Deletes as much of the folder's contents as possible. Links are removed
/// themselves. Returns how many of its direct items were removed and skipped.
pub fn remove_contents(dir: &File) -> (usize, usize) {
    let (mut removed, mut skipped) = (0, 0);
    for entry in entries(dir) {
        match remove_entry(dir, &entry) {
            Ok(()) => removed += 1,
            Err(_) => skipped += 1,
        }
    }
    (removed, skipped)
}

fn remove_entry(parent: &File, entry: &Entry) -> io::Result<()> {
    if entry.looks_like_dir {
        if let Ok(child) = open_child(parent, &entry.name, FILE_LIST_DIRECTORY) {
            // Asks the open handle, so the answer cannot change afterwards.
            // Links, including junctions, do not count as folders here.
            if child.metadata()?.is_dir() {
                remove_contents(&child);
            }
            return delete(&child);
        }
    }
    delete(&open_child(parent, &entry.name, 0)?)
}

/// Opens an item of an open folder to delete it. Links are not followed.
fn open_child(parent: &File, name: &[u16], extra_access: u32) -> io::Result<File> {
    let bytes = u16::try_from(size_of_val(name)).map_err(|_| io::ErrorKind::InvalidInput)?;
    let name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: name.as_ptr().cast_mut(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &name,
        Attributes: OBJ_DONT_REPARSE,
        SecurityDescriptor: std::ptr::null(),
        SecurityQualityOfService: std::ptr::null(),
    };
    let mut handle = std::ptr::null_mut();
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: every pointer is to a local that outlives the call, and the name
    // is only read. On success the new handle is owned only by the `File`.
    unsafe {
        let status = NtOpenFile(
            &mut handle,
            DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE | extra_access,
            &attributes,
            &mut status_block,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
        );
        if status < 0 {
            return Err(io::Error::from_raw_os_error(RtlNtStatusToDosError(status) as i32));
        }
        Ok(File::from_raw_handle(handle))
    }
}

/// Deletes the open item itself, even if it is read-only.
fn delete(item: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    // SAFETY: the handle is open, and the pointer and size describe `info`.
    let ok = unsafe {
        SetFileInformationByHandle(
            item.as_raw_handle(),
            FileDispositionInfoEx,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Lists an open folder. If reading fails midway, returns what it found.
fn entries(dir: &File) -> Vec<Entry> {
    const NAME: usize = offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
    let mut found = Vec::new();
    // u64 items give the 8-byte alignment that the records need.
    let mut buf = vec![0u64; 8 * 1024];

    loop {
        // SAFETY: the pointer and size describe `buf`.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                dir.as_raw_handle(),
                FileIdBothDirectoryInfo,
                buf.as_mut_ptr().cast(),
                size_of_val(buf.as_slice()) as u32,
            )
        };
        if ok == 0 {
            return found;
        }

        let mut offset = 0;
        loop {
            // SAFETY: Windows filled the buffer with aligned records. Each has a
            // name of `FileNameLength` bytes and the distance to the next one.
            let (name, attributes, next) = unsafe {
                let record = buf.as_ptr().cast::<u8>().add(offset);
                let info = record.cast::<FILE_ID_BOTH_DIR_INFO>();
                let units = (*info).FileNameLength as usize / 2;
                let name = std::slice::from_raw_parts(record.add(NAME).cast::<u16>(), units);
                (name.to_vec(), (*info).FileAttributes, (*info).NextEntryOffset)
            };
            const DOT: u16 = b'.' as u16;
            if name != [DOT] && name != [DOT, DOT] {
                found.push(Entry {
                    name,
                    looks_like_dir: attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
                });
            }
            if next == 0 {
                break;
            }
            offset += next as usize;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{junction, TestDir};
    use std::fs;

    #[test]
    fn removes_everything_and_keeps_link_targets() {
        let root = TestDir::new("contents");
        let (temp, documents) = (root.path("Temp"), root.path("Documents"));
        fs::create_dir_all(temp.join("a").join("b")).unwrap();
        fs::create_dir(&documents).unwrap();
        fs::write(documents.join("keep.txt"), "x").unwrap();
        junction(&temp.join("link"), &documents);
        junction(&temp.join("a").join("link"), &documents);

        let read_only = temp.join("a").join("b").join("ro.txt");
        fs::write(&read_only, "x").unwrap();
        let mut permissions = fs::metadata(&read_only).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&read_only, permissions).unwrap();

        assert_eq!(remove_contents(&open_folder(&temp).unwrap()), (2, 0));
        assert_eq!(fs::read_dir(&temp).unwrap().count(), 0);
        assert!(documents.join("keep.txt").exists());
    }

    #[test]
    fn lists_folders_larger_than_the_buffer() {
        let root = TestDir::new("many");
        for i in 0..1500 {
            fs::write(root.path(&format!("a_file_with_a_long_name_{i:04}.tmp")), "").unwrap();
        }
        assert_eq!(remove_contents(&open_folder(&root.0).unwrap()), (1500, 0));
    }

    #[test]
    fn skips_files_in_use() {
        let root = TestDir::new("in_use");
        let busy = root.path("busy.txt");
        fs::write(root.path("free.txt"), "x").unwrap();
        let _open = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ)
            .open(&busy)
            .unwrap();

        assert_eq!(remove_contents(&open_folder(&root.0).unwrap()), (1, 1));
        assert!(busy.exists());
    }

    /// A folder becomes a link after it was listed and before it is opened.
    #[test]
    fn folder_swapped_before_opening_keeps_the_target() {
        let root = TestDir::new("swap_before");
        let (temp, documents) = (root.path("Temp"), root.path("Documents"));
        fs::create_dir_all(temp.join("sub")).unwrap();
        fs::create_dir(&documents).unwrap();
        fs::write(documents.join("keep.txt"), "x").unwrap();

        let dir = open_folder(&temp).unwrap();
        let listed = entries(&dir);
        assert!(listed[0].looks_like_dir);
        fs::remove_dir(temp.join("sub")).unwrap();
        junction(&temp.join("sub"), &documents);

        remove_entry(&dir, &listed[0]).unwrap();
        assert!(!temp.join("sub").exists());
        assert!(documents.join("keep.txt").exists());
    }

    /// A folder is moved away and replaced by a link while it is being cleaned.
    #[test]
    fn folder_swapped_while_cleaning_keeps_the_target() {
        let root = TestDir::new("swap_during");
        let (temp, documents) = (root.path("Temp"), root.path("Documents"));
        fs::create_dir_all(temp.join("sub")).unwrap();
        fs::write(temp.join("sub").join("old.txt"), "x").unwrap();
        fs::create_dir(&documents).unwrap();
        fs::write(documents.join("old.txt"), "x").unwrap();

        let dir = open_folder(&temp).unwrap();
        let sub = open_child(&dir, &entries(&dir)[0].name, FILE_LIST_DIRECTORY).unwrap();
        fs::rename(temp.join("sub"), root.path("moved")).unwrap();
        junction(&temp.join("sub"), &documents);

        assert_eq!(remove_contents(&sub), (1, 0));
        assert!(!root.path("moved").join("old.txt").exists());
        assert!(documents.join("old.txt").exists());
    }

    #[test]
    fn open_folder_cannot_be_moved() {
        let root = TestDir::new("locked");
        let temp = root.path("Temp");
        fs::create_dir(&temp).unwrap();
        let _dir = open_folder(&temp).unwrap();
        assert!(fs::rename(&temp, root.path("moved")).is_err());
    }
}
