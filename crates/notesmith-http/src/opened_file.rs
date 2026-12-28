//! Opens a file in a folder, and says where an open file really is.
//!
//! A path can lead to something else a moment later, because of links and renames. So whoever has to
//! know what is sent asks for the path of the open file, and sends from that same file.

use std::{
    ffi::OsStr,
    fs::File,
    io,
    path::{Path, PathBuf},
};

use system::{open_folder, open_in};

/// A file that is open for reading, and the real paths when it was opened.
pub(crate) struct Opened {
    pub file: File,
    /// Of the vault.
    pub root: PathBuf,
    /// Of the folder in which the file was looked for.
    pub folder: PathBuf,
    /// Of the file itself, after all links.
    pub path: PathBuf,
}

/// Opens `folder`/`name` of the vault at `root`, without waiting for whatever that is.
pub(crate) fn open(root: &Path, folder: &Path, name: &OsStr) -> io::Result<Opened> {
    open_with(root, folder, name, || {})
}

/// `meanwhile` is called when the folder is open and nobody has asked yet where it is.
fn open_with(
    root: &Path,
    folder: &Path,
    name: &OsStr,
    meanwhile: impl FnOnce(),
) -> io::Result<Opened> {
    let vault = open_folder(root)?;
    let real_root = real_path(&vault)?;
    let parent = open_folder(folder)?;
    meanwhile();
    let real_folder = real_path(&parent)?;
    let file = open_in(&parent, name)?;
    let path = real_path(&file)?;
    // Or a file of the vault would look like one outside of it.
    if real_path(&vault)? != real_root {
        return Err(io::Error::other("the vault was moved meanwhile"));
    }
    Ok(Opened {
        file,
        root: real_root,
        folder: real_folder,
        path,
    })
}

/// Only a whole path says where something is. Linux gives others for what is outside of the
/// daemon's own view of the disk, and for pipes.
fn real_path(file: &File) -> io::Result<PathBuf> {
    let path = system::real_path(file)?;
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(io::Error::other("the system does not tell where it is"))
    }
}

#[cfg(unix)]
mod system {
    use super::*;
    use rustix::fs::{CWD, Mode, OFlags, openat};

    pub fn open_folder(path: &Path) -> io::Result<File> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        Ok(openat(CWD, path, flags, Mode::empty())?.into())
    }

    /// `NONBLOCK`, or a pipe would wait for somebody who writes. It does nothing to a file.
    pub fn open_in(folder: &File, name: &OsStr) -> io::Result<File> {
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        Ok(openat(folder, name, flags, Mode::empty())?.into())
    }

    /// For a file that is deleted this ends in ` (deleted)`, so it has no ending that is allowed.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub fn real_path(file: &File) -> io::Result<PathBuf> {
        use std::os::fd::AsRawFd;
        std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
    }

    #[cfg(target_vendor = "apple")]
    pub fn real_path(file: &File) -> io::Result<PathBuf> {
        use std::os::unix::ffi::OsStringExt;
        let path = rustix::fs::getpath(file)?.into_bytes();
        Ok(std::ffi::OsString::from_vec(path).into())
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    pub fn real_path(_: &File) -> io::Result<PathBuf> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::os::windows::{
        ffi::OsStringExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, RawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFinalPathNameByHandleW,
    };

    /// While it is open, nobody can rename or delete the folder or one above it: that would need
    /// `FILE_SHARE_DELETE`.
    pub fn open_folder(path: &Path) -> io::Result<File> {
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
    }

    pub fn open_in(folder: &File, name: &OsStr) -> io::Result<File> {
        File::open(real_path(folder)?.join(name))
    }

    pub fn real_path(file: &File) -> io::Result<PathBuf> {
        /// No path of Windows is longer.
        const LONGEST: usize = 32 * 1024;
        let handle: RawHandle = file.as_raw_handle();
        let mut path = vec![0u16; LONGEST];
        // SAFETY: the handle is open as long as `file` is borrowed, and the buffer is as long as
        // the call is told.
        let length =
            unsafe { GetFinalPathNameByHandleW(handle, path.as_mut_ptr(), LONGEST as u32, 0) };
        match length as usize {
            0 => Err(io::Error::last_os_error()),
            length if length >= LONGEST => Err(io::Error::other("the path is too long")),
            length => Ok(std::ffi::OsString::from_wide(&path[..length]).into()),
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod system {
    use super::*;

    pub fn open_folder(_: &Path) -> io::Result<File> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn open_in(_: &File, _: &OsStr) -> io::Result<File> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn real_path(_: &File) -> io::Result<PathBuf> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{fs, os::unix::fs::symlink};

    use super::*;

    #[test]
    fn a_folder_that_is_swapped_after_the_opening_is_told_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().canonicalize().unwrap();
        let (root, outside) = (top.join("vault"), top.join("outside"));
        for folder in [root.join("real"), outside.clone()] {
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("a.png"), "").unwrap();
        }
        symlink(&outside, root.join("pictures")).unwrap();
        // As if the picture lay in the vault, when somebody asks for the folder by its name.
        let swap = || {
            fs::remove_file(root.join("pictures")).unwrap();
            fs::rename(root.join("real"), root.join("pictures")).unwrap();
        };
        let name = OsStr::new("a.png");
        let opened = open_with(&root, &root.join("pictures"), name, swap).unwrap();
        assert_eq!(opened.root, root);
        assert_eq!(opened.folder, outside);
        assert_eq!(opened.path, outside.join("a.png"));
    }
}
