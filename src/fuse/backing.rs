


use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub struct BackingStore {
    root: PathBuf,
    root_fd: File,
}

impl BackingStore {
    pub fn new(root: impl Into<PathBuf>) -> std::io::Result<Self> {
        let root = root.into();
        let root_fd = File::open(&root)?;
        Ok(
            Self {
            root,
            root_fd,
            }
        )
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn resolve(&self, path: &Path) -> PathBuf {
        let relative = path.strip_prefix("/").unwrap_or(path);
        self.root.join(relative)
    }

    pub fn metadata(&self, path: &Path) -> std::io::Result<Metadata> {
        fs::metadata(self.resolve(path))
    }

    pub fn read_range(
        &self,
        path: &Path,
        offset: u64,
        size: usize,
    ) -> std::io::Result<Vec<u8>> {
        let mut file = File::open(self.resolve(path))?;

        file.seek(SeekFrom::Start(offset))?;

        let mut data = vec![0u8; size];
        let n = file.read(&mut data)?;

        data.truncate(n);

        Ok(data)
    }


    pub fn statvfs(&self) -> std::io::Result<libc::statvfs> {
        let path = std::ffi::CString::new(
            self.root.to_string_lossy().as_bytes()
        )
            .map_err(|_| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "invalid backing path",
                )
            })?;

        let mut stat: libc::statvfs = unsafe {
            std::mem::zeroed()
        };

        let result = unsafe {
            libc::statvfs(
                path.as_ptr(),
                &mut stat,
            )
        };

        if result != 0 {
            return Err(
                std::io::Error::last_os_error()
            );
        }

        Ok(stat)
    }

    pub fn write(
        &self,
        path: &Path,
        offset: u64,
        data: &[u8],
    ) -> std::io::Result<usize> {
        let mut file = OpenOptions::new()
            .write(true)
            .open(self.resolve(path))?;

        file.seek(SeekFrom::Start(offset))?;

        file.write(data)
    }

    pub fn create(
        &self,
        path: &Path,
        mode: u32,
    ) -> std::io::Result<()> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.resolve(path))?;

        set_mode(&file, mode)?;

        Ok(())
    }

    pub fn mkdir(
        &self,
        path: &Path,
        mode: u32,
    ) -> std::io::Result<()> {
        fs::create_dir(self.resolve(path))?;

        set_path_mode(&self.resolve(path), mode)?;

        Ok(())
    }

    pub fn remove_file(&self, path: &Path) -> std::io::Result<()> {
        fs::remove_file(self.resolve(path))
    }

    pub fn remove_dir(&self, path: &Path) -> std::io::Result<()> {
        fs::remove_dir(self.resolve(path))
    }

    pub fn rename(
        &self,
        old: &Path,
        new: &Path,
    ) -> std::io::Result<()> {
        fs::rename(
            self.resolve(old),
            self.resolve(new),
        )
    }

    pub fn read_dir(
        &self,
        path: &Path,
    ) -> std::io::Result<Vec<(String, Metadata)>> {
        let mut entries = Vec::new();

        for entry in fs::read_dir(self.resolve(path))? {
            let entry = entry?;

            let name = entry
                .file_name()
                .to_string_lossy()
                .into_owned();

            let metadata = entry.metadata()?;

            entries.push((name, metadata));
        }

        entries.sort_by(|a, b| a.0.cmp(&b.0));

        Ok(entries)
    }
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

#[cfg(unix)]
fn set_path_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(
        path,
        fs::Permissions::from_mode(mode & 0o7777),
    )
}

#[cfg(not(unix))]
fn set_path_mode(_path: &Path, _mode: u32) -> std::io::Result<()> {
    Ok(())
}


