//! Directory-fd operations keep publication away from raced symlinks.
use super::super::*;
use std::ffi::{CStr, OsStr};
use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Component;

pub(crate) struct Parent {
    directory: File,
}
impl Parent {
    pub(super) fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            directory: OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(path)?,
        })
    }
    pub(super) fn at(root: &Path, path: &str, create: bool) -> Result<(Self, String)> {
        crate::lean::tasks::validate_artifact_output(path)?;
        let mut parent = Self::open(root)?;
        let relative = Path::new(path);
        for component in relative.parent().unwrap().components() {
            parent = parent.child(component.as_os_str(), create)?;
        }
        Ok((
            parent,
            relative.file_name().unwrap().to_string_lossy().into_owned(),
        ))
    }
    /// The directory `name` below this one, never through a symlink.
    fn child(&self, name: &OsStr, create: bool) -> Result<Self> {
        let name = cstring(&name.to_string_lossy())?;
        let mut child = self.open_child(&name);
        let missing = |error: &std::io::Error| error.kind() == std::io::ErrorKind::NotFound;
        if create && child.as_ref().is_err_and(missing) {
            // SAFETY: live parent fd and component; mkdirat cannot follow a link.
            let made = unsafe { libc::mkdirat(self.directory.as_raw_fd(), name.as_ptr(), 0o755) };
            if made < 0
                && std::io::Error::last_os_error().kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(std::io::Error::last_os_error().into());
            }
            child = self.open_child(&name);
        }
        Ok(child?)
    }
    fn open_child(&self, name: &CStr) -> std::io::Result<Self> {
        // SAFETY: live directory fd and NUL-terminated component; O_NOFOLLOW
        // pins each traversed directory and rejects symlink substitution.
        let fd = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: openat returned a new, valid, owned fd.
        Ok(Self {
            directory: unsafe { File::from_raw_fd(fd) },
        })
    }
    /// Open a recovery path's parent without resolving any parent through a
    /// symlink. Recovery accepts Git's full set of literal filenames, so it
    /// uses the caller's component validation rather than artifact policy.
    pub(crate) fn recovery_at(root: &Path, path: &str, create: bool) -> Result<(Self, String)> {
        let relative = Path::new(path);
        let mut parent = Self::open(root)?;
        for component in relative.parent().unwrap().components() {
            let child = parent.child(component.as_os_str(), create);
            parent = child.map_err(|error| {
                if !has_errno(&error, &[libc::ELOOP, libc::ENOTDIR]) {
                    return error;
                }
                Error::Invalid(
                    "manual recovery snapshot path crosses a non-directory or symlink".into(),
                )
            })?;
        }
        Ok((parent, file_name(relative)?))
    }
    /// The parent of `path`, or `None` where no chain of real directories
    /// leads to it.
    fn existing(root: &Path, path: &str) -> Result<Option<(Self, String)>> {
        let relative = Path::new(path);
        let mut parent = Self::open(root)?;
        let absent = [libc::ENOENT, libc::ELOOP, libc::ENOTDIR];
        for component in relative.parent().unwrap().components() {
            parent = match parent.child(component.as_os_str(), false) {
                Ok(child) => child,
                Err(error) if has_errno(&error, &absent) => return Ok(None),
                Err(error) => return Err(error),
            };
        }
        Ok(Some((parent, file_name(relative)?)))
    }
    /// Whether `path` names something below the directory it is joined to:
    /// relative, not empty and without `..`.
    pub(crate) fn is_below(path: &str) -> bool {
        !path.is_empty()
            && Path::new(path)
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
    }
    /// Remove the files or links at `paths` below `root`, never through a
    /// linked parent. A path with nothing to remove, or a directory, is left.
    pub(crate) fn remove_files(root: &Path, paths: &[String]) -> Result<()> {
        if let Some(path) = paths.iter().find(|path| !Self::is_below(path)) {
            let root = root.display();
            return Err(Error::Invalid(format!(
                "cannot remove {path:?}: it is not below {root}"
            )));
        }
        // The root alone may be a link, as left behind by a moved checkout.
        let real = root
            .canonicalize()
            .map_err(|error| not_removed(root, error))?;
        for path in paths {
            Self::remove_below(&real, path)
                .map_err(|error| not_removed(&root.join(path), error))?;
        }
        Ok(())
    }
    fn remove_below(root: &Path, path: &str) -> Result<()> {
        match Self::existing(root, path)? {
            Some((parent, name)) => parent.remove_file(&name),
            None => Ok(()),
        }
    }
    fn remove_file(&self, name: &str) -> Result<()> {
        match self.unlink(name) {
            Err(error) if has_errno(&error, &[libc::ENOENT]) => Ok(()),
            // Unlinking a directory is EPERM or EISDIR, depending on the system.
            Err(_) if self.holds_directory(name) => Ok(()),
            result => result,
        }
    }
    fn holds_directory(&self, name: &str) -> bool {
        let Ok(name) = cstring(name) else {
            return false;
        };
        // SAFETY: `stat` is plain data, for which all zeroes is a valid value.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: live directory fd, NUL-terminated name and a valid out pointer.
        let found = unsafe {
            libc::fstatat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        found == 0 && stat.st_mode & libc::S_IFMT == libc::S_IFDIR
    }
    pub(super) fn read(&self, name: &str) -> Result<File> {
        let name = cstring(name)?;
        // SAFETY: live directory fd and NUL-terminated filename. No links are followed.
        let fd = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: newly opened descriptor is uniquely owned.
        let file = unsafe { File::from_raw_fd(fd) };
        crate::require(
            file.metadata()?.is_file(),
            "artifact must remain a regular file",
        )?;
        Ok(file)
    }
    pub(super) fn matches(&self, name: &str, expected: &File) -> Result<bool> {
        let file = match self.read(name) {
            Ok(file) => file,
            Err(_) => return Ok(false),
        };
        super::blobs_match(&file, expected)
    }
    pub(crate) fn rename(&self, from: &str, to: &Self, name: &str) -> Result<()> {
        let (from, name) = (cstring(from)?, cstring(name)?);
        // SAFETY: both live directory fds and valid component strings.
        let result = unsafe {
            libc::renameat(
                self.directory.as_raw_fd(),
                from.as_ptr(),
                to.directory.as_raw_fd(),
                name.as_ptr(),
            )
        };
        syscall(result)
    }
    pub(super) fn restore(&self, from: &str, to: &Self, name: &str) -> Result<()> {
        let (from, name) = (cstring(from)?, cstring(name)?);
        #[cfg(target_os = "macos")]
        // SAFETY: valid directory fds and names; RENAME_EXCL refuses any concurrent destination.
        let result = unsafe {
            libc::renameatx_np(
                self.directory.as_raw_fd(),
                from.as_ptr(),
                to.directory.as_raw_fd(),
                name.as_ptr(),
                libc::RENAME_EXCL,
            )
        };
        #[cfg(target_os = "linux")]
        // SAFETY: valid directory fds and names; RENAME_NOREPLACE refuses any concurrent destination.
        let result = unsafe {
            libc::renameat2(
                self.directory.as_raw_fd(),
                from.as_ptr(),
                to.directory.as_raw_fd(),
                name.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        // SAFETY: valid fds/names; linkat does not replace an existing destination.
        let result = unsafe {
            libc::linkat(
                self.directory.as_raw_fd(),
                from.as_ptr(),
                to.directory.as_raw_fd(),
                name.as_ptr(),
                0,
            )
        };
        syscall(result)
    }
    pub(crate) fn unlink(&self, name: &str) -> Result<()> {
        let name = cstring(name)?;
        // SAFETY: live private directory fd, valid filename; unlink removes only this link.
        syscall(unsafe { libc::unlinkat(self.directory.as_raw_fd(), name.as_ptr(), 0) })
    }
    pub(super) fn link(&self, from: &str, to: &Self, name: &str) -> Result<()> {
        let (from, name) = (cstring(from)?, cstring(name)?);
        // SAFETY: both live directory fds and valid components; flags=0 never replaces a target.
        let result = unsafe {
            libc::linkat(
                self.directory.as_raw_fd(),
                from.as_ptr(),
                to.directory.as_raw_fd(),
                name.as_ptr(),
                0,
            )
        };
        syscall(result)
    }
}
fn not_removed(path: &Path, error: impl Display) -> Error {
    Error::Invalid(format!("cannot remove {}: {error}", path.display()))
}
fn cstring(name: &str) -> Result<std::ffi::CString> {
    std::ffi::CString::new(name).map_err(|_| Error::Invalid("artifact path contains NUL".into()))
}
fn file_name(relative: &Path) -> Result<String> {
    Ok(relative
        .file_name()
        .ok_or_else(|| Error::Invalid("recovery path has no filename".into()))?
        .to_str()
        .ok_or_else(|| Error::Invalid("recovery path is not UTF-8".into()))?
        .to_owned())
}
fn has_errno(error: &Error, codes: &[i32]) -> bool {
    matches!(error, Error::Io(error) if error.raw_os_error().is_some_and(|code| codes.contains(&code)))
}
fn syscall(result: i32) -> Result<()> {
    if result < 0 {
        Err(std::io::Error::last_os_error().into())
    } else {
        Ok(())
    }
}
