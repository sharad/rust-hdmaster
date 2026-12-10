use std::{
    ffi::{CStr, CString},
    fs::{self, File, Metadata},
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::{
        ffi::OsStrExt,
        io::{AsRawFd, FromRawFd},
    },
    path::{Component, Path, PathBuf},
};

/// Access to the backing directory through a single open descriptor.
///
/// All operations are resolved relative to `root_fd` with the `*at` family
/// of syscalls instead of re-resolving the root path. This keeps the
/// filesystem pinned to the directory that was opened at mount time, so it
/// still works when the same directory is also the mount point (or was
/// renamed/moved after the mount was created).
pub struct BackingStore {
    root: PathBuf,
    root_fd: File,
}

impl BackingStore {
    pub fn new(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        let root_fd = File::open(&root)?;

        if !root_fd.metadata()?.is_dir() {
            return Err(io::Error::from_raw_os_error(libc::ENOTDIR));
        }

        Ok(Self { root, root_fd })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn open_at(
        &self,
        path: &Path,
        flags: libc::c_int,
        mode: libc::mode_t,
    ) -> io::Result<File> {
        let relative = relative_path(path)?;

        let fd = unsafe {
            libc::openat(
                self.root_fd.as_raw_fd(),
                relative.as_ptr(),
                flags,
                mode,
            )
        };

        if fd < 0 {
            return Err(io::Error::last_os_error());
        }

        Ok(unsafe { File::from_raw_fd(fd) })
    }

    pub fn metadata(&self, path: &Path) -> io::Result<Metadata> {
        self.metadata_at(path, true)
    }

    fn metadata_at(
        &self,
        path: &Path,
        follow: bool,
    ) -> io::Result<Metadata> {
        let mut flags = metadata_flags();

        if !follow {
            flags |= libc::O_NOFOLLOW;
        }

        self.open_at(path, flags, 0)?.metadata()
    }

    pub fn read_range(
        &self,
        path: &Path,
        offset: u64,
        size: usize,
    ) -> io::Result<Vec<u8>> {
        let mut file = self.open_at(
            path,
            libc::O_RDONLY | libc::O_CLOEXEC,
            0,
        )?;

        file.seek(SeekFrom::Start(offset))?;

        let mut data = vec![0u8; size];
        let n = file.read(&mut data)?;

        data.truncate(n);

        Ok(data)
    }

    pub fn statvfs(&self) -> io::Result<libc::statvfs> {
        let mut stat: libc::statvfs = unsafe {
            std::mem::zeroed()
        };

        let result = unsafe {
            libc::fstatvfs(
                self.root_fd.as_raw_fd(),
                &mut stat,
            )
        };

        if result != 0 {
            return Err(
                io::Error::last_os_error()
            );
        }

        Ok(stat)
    }

    pub fn write(
        &self,
        path: &Path,
        offset: u64,
        data: &[u8],
    ) -> io::Result<usize> {
        let mut file = self.open_at(
            path,
            libc::O_WRONLY | libc::O_CLOEXEC,
            0,
        )?;

        file.seek(SeekFrom::Start(offset))?;

        file.write(data)
    }

    pub fn create(
        &self,
        path: &Path,
        mode: u32,
    ) -> io::Result<()> {
        let file = self.open_at(
            path,
            libc::O_WRONLY
                | libc::O_CREAT
                | libc::O_EXCL
                | libc::O_CLOEXEC,
            mode as libc::mode_t,
        )?;

        set_mode(&file, mode)?;

        Ok(())
    }

    pub fn mkdir(
        &self,
        path: &Path,
        mode: u32,
    ) -> io::Result<()> {
        let relative = relative_path(path)?;
        let mode = mode as libc::mode_t;

        let result = unsafe {
            libc::mkdirat(
                self.root_fd.as_raw_fd(),
                relative.as_ptr(),
                mode,
            )
        };

        if result != 0 {
            return Err(
                io::Error::last_os_error()
            );
        }

        let result = unsafe {
            libc::fchmodat(
                self.root_fd.as_raw_fd(),
                relative.as_ptr(),
                mode & 0o7777,
                0,
            )
        };

        if result != 0 {
            return Err(
                io::Error::last_os_error()
            );
        }

        Ok(())
    }

    pub fn remove_file(&self, path: &Path) -> io::Result<()> {
        let relative = relative_path(path)?;

        let result = unsafe {
            libc::unlinkat(
                self.root_fd.as_raw_fd(),
                relative.as_ptr(),
                0,
            )
        };

        if result != 0 {
            return Err(
                io::Error::last_os_error()
            );
        }

        Ok(())
    }

    pub fn remove_dir(&self, path: &Path) -> io::Result<()> {
        let relative = relative_path(path)?;

        let result = unsafe {
            libc::unlinkat(
                self.root_fd.as_raw_fd(),
                relative.as_ptr(),
                libc::AT_REMOVEDIR,
            )
        };

        if result != 0 {
            return Err(
                io::Error::last_os_error()
            );
        }

        Ok(())
    }

    pub fn rename(
        &self,
        old: &Path,
        new: &Path,
    ) -> io::Result<()> {
        let old = relative_path(old)?;
        let new = relative_path(new)?;

        let result = unsafe {
            libc::renameat(
                self.root_fd.as_raw_fd(),
                old.as_ptr(),
                self.root_fd.as_raw_fd(),
                new.as_ptr(),
            )
        };

        if result != 0 {
            return Err(
                io::Error::last_os_error()
            );
        }

        Ok(())
    }

    pub fn read_dir(
        &self,
        path: &Path,
    ) -> io::Result<Vec<(String, Metadata)>> {
        let dir = self.open_at(
            path,
            libc::O_RDONLY
                | libc::O_DIRECTORY
                | libc::O_CLOEXEC,
            0,
        )?;

        let dirp = unsafe {
            libc::fdopendir(dir.as_raw_fd())
        };

        if dirp.is_null() {
            return Err(
                io::Error::last_os_error()
            );
        }

        // `fdopendir` takes ownership of the descriptor, which is released
        // by `closedir` below.
        let _dir = std::mem::ManuallyDrop::new(dir);

        let mut names = Vec::new();

        loop {
            #[cfg(target_os = "linux")]
            unsafe {
                *libc::__errno_location() = 0;
            }

            let entry = unsafe { libc::readdir(dirp) };

            if entry.is_null() {
                #[cfg(target_os = "linux")]
                {
                    let errno = unsafe {
                        *libc::__errno_location()
                    };

                    if errno != 0 {
                        unsafe { libc::closedir(dirp) };

                        return Err(
                            io::Error::from_raw_os_error(errno)
                        );
                    }
                }

                break;
            }

            let name = unsafe {
                CStr::from_ptr(
                    (*entry).d_name.as_ptr()
                )
            };

            if name.to_bytes() == b"." || name.to_bytes() == b".." {
                continue;
            }

            names.push(name.to_string_lossy().into_owned());
        }

        unsafe { libc::closedir(dirp) };

        let mut entries = Vec::with_capacity(names.len());

        for name in names {
            let metadata = self.metadata_at(
                &path.join(&name),
                false,
            )?;

            entries.push((name, metadata));
        }

        entries.sort_by(|a, b| a.0.cmp(&b.0));

        Ok(entries)
    }
}

/// Translate a filesystem path into a path relative to the backing root.
///
/// Absolute paths and `.`/`..` components are normalized away or rejected so
/// that no request can escape the opened directory.
fn relative_path(path: &Path) -> io::Result<CString> {
    let mut relative = PathBuf::new();

    for component in path.components() {
        match component {
            Component::RootDir | Component::CurDir => {}

            Component::Normal(name) => relative.push(name),

            Component::ParentDir | Component::Prefix(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "path escapes backing root",
                ));
            }
        }
    }

    let bytes = relative.as_os_str().as_bytes();
    let bytes = if bytes.is_empty() {
        b".".as_slice()
    } else {
        bytes
    };

    CString::new(bytes).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains NUL byte",
        )
    })
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn metadata_flags() -> libc::c_int {
    libc::O_PATH | libc::O_CLOEXEC
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn metadata_flags() -> libc::c_int {
    libc::O_RDONLY | libc::O_CLOEXEC
}

#[cfg(unix)]
fn set_mode(file: &File, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    file.set_permissions(
        fs::Permissions::from_mode(mode & 0o7777)
    )
}

#[cfg(not(unix))]
fn set_mode(_file: &File, _mode: u32) -> std::io::Result<()> {
    Ok(())
}
