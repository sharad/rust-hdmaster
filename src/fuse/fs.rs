


use std::{
    ffi::CStr,
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use fuse_backend_rs::{
    abi::fuse_abi::{
        stat64,
        statvfs64,
        FsOptions,
        OpenOptions,
    },
    api::filesystem::{
        Context,
        DirEntry,
        Entry,
        FileSystem,
        ZeroCopyReader,
        ZeroCopyWriter,
    },
};

use crate::fuse::{
    generator::Generator,
    backing::BackingStore,
    // inode::{
    //     inode_for_name,
    //     KEY_INODE,
    //     PUB_INODE,
    //     ROOT_INODE,
    // },
    inode::{
        InodeTable,
        ROOT_INODE,
    },
    policy::VirtualFilePolicy,
};




pub struct HdFileSystem<G, P> {
    backing: BackingStore,
    generator: G,
    policy: P,
    inodes: InodeTable,
}

impl<G, P> HdFileSystem<G, P>
where
    G: Generator,
    P: VirtualFilePolicy,
{
    pub fn new(backing: BackingStore,
               generator: G,
               policy: P,) -> Self {
        Self {
            backing,
            generator,
            policy,
            inodes: InodeTable::new(),
        }
    }


    // fn hdmaster_condition(
    //     &self,
    //     _path: &Path,
    // ) -> bool {
    //     true
    // }


    fn inode_for_path(&self, path: &Path) -> u64 {
        self.inodes.inode_for_path(path)
    }

    fn path_for_inode(&self, inode: u64) -> io::Result<PathBuf> {
        self.inodes
            .path_for_inode(inode)
            .ok_or_else(Self::not_found)
    }

    // fn is_generated_path(&self, path: &Path) -> bool {
    //     if !matches!(
    //         path.file_name().and_then(|name| name.to_str()),
    //         Some("key" | "pub")
    //     ) {
    //         return false;
    //     }
    // 
    //     let parent = path.parent().unwrap_or(Path::new("/"));
    // 
    //     self.policy.expose(parent)
    // }


    fn is_virtual_file(path: &Path) -> bool {
        matches!(
            path.file_name().and_then(|name| name.to_str()),
            Some("key" | "pub")
        )
    }

    fn is_exposed_virtual_file(&self, path: &Path) -> bool {
        if !Self::is_virtual_file(path) {
            return false;
        }

        let parent = path.parent().unwrap_or(Path::new("/"));

        self.policy.expose(parent)
    }


    fn invalid_input(message: &str) -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            message,
        )
    }

    fn not_found() -> io::Error {
        io::Error::from_raw_os_error(libc::ENOENT)
    }

    fn not_directory() -> io::Error {
        io::Error::from_raw_os_error(libc::ENOTDIR)
    }


    fn root_attr() -> stat64 {
        let mut attr: stat64 = unsafe {
            std::mem::zeroed()
        };

        attr.st_ino = ROOT_INODE;
        attr.st_mode =
            (libc::S_IFDIR | 0o755) as _;
        attr.st_nlink = 2;
        attr.st_uid =
            unsafe { libc::getuid() };
        attr.st_gid =
            unsafe { libc::getgid() };

        attr
    }

    fn file_attr(
        inode: u64,
        size: u64,
    ) -> stat64 {
        let mut attr: stat64 = unsafe {
            std::mem::zeroed()
        };

        attr.st_ino = inode;
        attr.st_mode =
            (libc::S_IFREG | 0o444) as _;
        attr.st_nlink = 1;
        attr.st_size = size as _;
        attr.st_uid =
            unsafe { libc::getuid() };
        attr.st_gid =
            unsafe { libc::getgid() };

        attr
    }

    fn metadata_attr(
        inode: u64,
        metadata: &std::fs::Metadata,
    ) -> io::Result<stat64> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;

            let mut attr: stat64 = unsafe {
                std::mem::zeroed()
            };

            attr.st_ino = inode;
            attr.st_mode = metadata.mode() as _;
            attr.st_nlink = metadata.nlink() as _;
            attr.st_uid = metadata.uid() as _;
            attr.st_gid = metadata.gid() as _;
            attr.st_size = metadata.size() as _;
            attr.st_blocks = metadata.blocks() as _;
            attr.st_blksize = metadata.blksize() as _;

            attr.st_atime = metadata.atime() as _;
            attr.st_atime_nsec =
                metadata.atime_nsec() as _;

            attr.st_mtime = metadata.mtime() as _;
            attr.st_mtime_nsec =
                metadata.mtime_nsec() as _;

            attr.st_ctime = metadata.ctime() as _;
            attr.st_ctime_nsec =
                metadata.ctime_nsec() as _;

            attr.st_dev = metadata.dev() as _;
            attr.st_rdev = metadata.rdev() as _;

            Ok(attr)
        }

        #[cfg(not(unix))]
        {
            let _ = metadata;

            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "metadata attributes are only supported on Unix",
            ))
        }
    }

    fn entry(
        inode: u64,
        attr: stat64,
    ) -> Entry {
        Entry {
            inode,
            generation: 0,
            attr,
            attr_flags: 0,
            attr_timeout: Duration::from_secs(1),
            entry_timeout: Duration::from_secs(1),
        }
    }
}

impl<G, P> FileSystem for HdFileSystem<G, P>
where
    G: Generator,
    P: VirtualFilePolicy,
{
    type Inode = u64;
    type Handle = u64;

    fn init(
        &self,
        capable: FsOptions,
    ) -> io::Result<FsOptions> {
        Ok(capable)
    }

    fn lookup(
        &self,
        _ctx: &Context,
        parent: Self::Inode,
        name: &CStr,
    ) -> io::Result<Entry> {
        let parent_path = self.path_for_inode(parent)?;

        let name = name.to_str().map_err(|_| {
            Self::invalid_input("invalid UTF-8 filename")
        })?;

        let path = parent_path.join(name);

        /*
         * HDMaster virtual files do not have to exist in the
         * backing filesystem.
         */
        if self.is_exposed_virtual_file(&path) {
            let inode = self.inode_for_path(&path);

            let content = match name {
                "key" => self.generator.generate(c"key"),
                "pub" => self.generator.generate(c"pub"),
                _ => {
                    return Err(Self::not_found());
                }
            };

            let attr = Self::file_attr(
                inode,
                content.len() as u64,
            );

            return Ok(Self::entry(inode, attr));
        }

        /*
         * Everything else must exist in the backing filesystem.
         */
        let metadata = self.backing.metadata(&path)?;

        let inode = self.inode_for_path(&path);

        let attr = Self::metadata_attr(
            inode,
            &metadata,
        )?;

        Ok(Self::entry(inode, attr))
    }


    fn getattr(
        &self,
        _ctx: &Context,
        inode: Self::Inode,
        _handle: Option<Self::Handle>,
    ) -> io::Result<(stat64, Duration)> {
        let path = self.path_for_inode(inode)?;

        if inode == ROOT_INODE {
            return Ok((
                Self::root_attr(),
                Duration::from_secs(1),
            ));
        }

        /*
         * HDMaster virtual files do not exist in the
         * backing filesystem.
         */
        if self.is_exposed_virtual_file(&path) {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| {
                    Self::invalid_input("invalid filename")
                })?;

            let content = match name {
                "key" => self.generator.generate(c"key"),
                "pub" => self.generator.generate(c"pub"),
                _ => {
                    return Err(Self::not_found());
                }
            };

            let attr = Self::file_attr(
                inode,
                content.len() as u64,
            );

            return Ok((
                attr,
                Duration::from_secs(1),
            ));
        }

        /*
         * Everything else comes from the backing filesystem.
         */
        let metadata = self.backing.metadata(&path)?;

        let attr = Self::metadata_attr(
            inode,
            &metadata,
        )?;

        Ok((
            attr,
            Duration::from_secs(1),
        ))
    }


    fn open(
        &self,
        _ctx: &Context,
        inode: Self::Inode,
        flags: u32,
        _fuse_flags: u32,
    ) -> io::Result<(
        Option<Self::Handle>,
        OpenOptions,
        Option<u32>,
    )> {
        let path = self.path_for_inode(inode)?;

        let access = flags & (libc::O_ACCMODE as u32);

        if access != libc::O_RDONLY as u32 {
            return Err(
                io::Error::from_raw_os_error(libc::EACCES)
            );
        }

        /*
         * HDMaster virtual files are generated files.
         * They do not exist in the backing filesystem,
         * so do not call backing.metadata().
         */
        if self.is_exposed_virtual_file(&path) {
            return Ok((
                Some(inode),
                OpenOptions::empty(),
                None,
            ));
        }

        /*
         * Everything else must correspond to a physical
         * backing filesystem object.
         */
        let metadata = self.backing.metadata(&path)?;

        if metadata.is_dir() {
            return Err(Self::not_directory());
        }

        Ok((
            Some(inode),
            OpenOptions::empty(),
            None,
        ))
    }

    fn read(
        &self,
        _ctx: &Context,
        inode: Self::Inode,
        _handle: Self::Handle,
        writer: &mut dyn ZeroCopyWriter,
        size: u32,
        offset: u64,
        _lock_owner: Option<u64>,
        _flags: u32,
    ) -> io::Result<usize> {
        let path = self.path_for_inode(inode)?;

        let data = if self.is_exposed_virtual_file(&path) {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| {
                    Self::invalid_input(
                        "invalid filename",
                    )
                })?;

            let content = match name {
                "key" => self.generator.generate(c"key"),
                "pub" => self.generator.generate(c"pub"),
                _ => {
                    return Err(Self::not_found());
                }
            };

            let offset = offset as usize;

            if offset >= content.len() {
                return Ok(0);
            }

            let end = std::cmp::min(
                offset + size as usize,
                content.len(),
            );

            content[offset..end].to_vec()
        } else {
            self.backing.read_range(
                &path,
                offset,
                size as usize,
            )?
        };

        writer.write(&data)?;

        Ok(data.len())
    }


    fn opendir(
        &self,
        _ctx: &Context,
        inode: Self::Inode,
        _flags: u32,
    ) -> io::Result<(
        Option<Self::Handle>,
        OpenOptions,
    )> {
        eprintln!(
            "HDMASTER: opendir inode={}",
            inode
        );

        let path = self.path_for_inode(inode)?;

        let metadata =
            self.backing.metadata(&path)?;

        if !metadata.is_dir() {
            return Err(Self::not_directory());
        }

        Ok((
            Some(inode),
            OpenOptions::empty(),
        ))
    }

    fn readdir(
        &self,
        _ctx: &Context,
        inode: Self::Inode,
        _handle: Self::Handle,
        _size: u32,
        offset: u64,
        add_entry: &mut dyn FnMut(DirEntry<'_>) -> io::Result<usize>,
    ) -> io::Result<()> {
        eprintln!(
            "HDMASTER: readdir called: inode={}, offset={}",
            inode, offset
        );

        let path = self.path_for_inode(inode)?;

        let metadata = self.backing.metadata(&path)?;

        if !metadata.is_dir() {
            return Err(Self::not_directory());
        }

        let entries = self.backing.read_dir(&path)?;

        // This determines whether this directory exposes the
        // HDMaster virtual files `key` and `pub`.
        let expose_virtual_files = self.policy.expose(&path);

        // offset 0 is the beginning of the directory.
        //
        // We reserve:
        //   1 -> "."
        //   2 -> ".."
        //
        // Visible backing entries start at 3.
        if offset < 1 {
            let entry = DirEntry {
                ino: inode,
                offset: 1,
                type_: libc::DT_DIR as u32,
                name: b".",
            };

            add_entry(entry)?;
        }

        if offset < 2 {
            let parent_inode = if inode == ROOT_INODE {
                ROOT_INODE
            } else {
                let parent_path = path.parent().unwrap_or(Path::new("/"));
                self.inode_for_path(parent_path)
            };

            add_entry(DirEntry {
                ino: parent_inode,
                offset: 2,
                type_: libc::DT_DIR as u32,
                name: b"..",
            })?;
        }

        let backing_entries = entries
            .iter()
            .filter(|(name, _)| {
                !expose_virtual_files
                    || !matches!(name.as_str(), "key" | "pub")
            });

        for (index, (name, metadata)) in backing_entries.clone().enumerate() {
            let entry_offset = (index + 3) as u64;

            if entry_offset <= offset {
                continue;
            }

            let child_path = path.join(name);
            let child_inode = self.inode_for_path(&child_path);

            let type_ = if metadata.is_dir() {
                libc::DT_DIR as u32
            } else if metadata.is_file() {
                libc::DT_REG as u32
            } else {
                libc::DT_UNKNOWN as u32
            };

            let entry = DirEntry {
                ino: child_inode,
                offset: entry_offset,
                type_,
                name: name.as_bytes(),
            };

            add_entry(entry)?;
        }

        if expose_virtual_files {
            let visible_backing_count = backing_entries.count();

            let key_offset = (visible_backing_count + 3) as u64;

            if offset < key_offset {
                let key_path = path.join("key");
                let key_inode = self.inode_for_path(&key_path);

                let entry = DirEntry {
                    ino: key_inode,
                    offset: key_offset,
                    type_: libc::DT_REG as u32,
                    name: b"key",
                };

                add_entry(entry)?;
            }

            let pub_offset = key_offset + 1;

            if offset < pub_offset {
                let pub_path = path.join("pub");
                let pub_inode = self.inode_for_path(&pub_path);

                let entry = DirEntry {
                    ino: pub_inode,
                    offset: pub_offset,
                    type_: libc::DT_REG as u32,
                    name: b"pub",
                };

                add_entry(entry)?;
            }
        }

        Ok(())
    }

    fn readdirplus(
        &self,
        _ctx: &Context,
        inode: Self::Inode,
        _handle: Self::Handle,
        _size: u32,
        offset: u64,
        add_entry: &mut dyn FnMut(
            DirEntry<'_>,
            Entry,
        ) -> io::Result<usize>,
    ) -> io::Result<()> {
        eprintln!(
            "HDMASTER: readdirplus called: inode={}, offset={}",
            inode, offset
        );

        let path = self.path_for_inode(inode)?;

        let metadata = self.backing.metadata(&path)?;

        if !metadata.is_dir() {
            return Err(Self::not_directory());
        }

        let entries = self.backing.read_dir(&path)?;

        // This determines whether this directory exposes the
        // HDMaster virtual files `key` and `pub`.
        let expose_virtual_files = self.policy.expose(&path);

        if offset < 1 {
            let attr = Self::metadata_attr(
                inode,
                &metadata,
            )?;

            let dir_entry = DirEntry {
                ino: inode,
                offset: 1,
                type_: libc::DT_DIR as u32,
                name: b".",
            };

            let entry = Self::entry(
                inode,
                attr,
            );

            add_entry(
                dir_entry,
                entry,
            )?;
        }

        if offset < 2 {
            let parent_inode = if inode == ROOT_INODE {
                ROOT_INODE
            } else {
                let parent_path = path
                    .parent()
                    .unwrap_or(Path::new("/"));

                self.inode_for_path(parent_path)
            };

            let parent_attr = if parent_inode == ROOT_INODE {
                Self::root_attr()
            } else {
                let parent_path = self
                    .path_for_inode(parent_inode)?;

                let parent_metadata =
                    self.backing.metadata(&parent_path)?;

                Self::metadata_attr(
                    parent_inode,
                    &parent_metadata,
                )?
            };

            let dir_entry = DirEntry {
                ino: parent_inode,
                offset: 2,
                type_: libc::DT_DIR as u32,
                name: b"..",
            };

            let entry = Self::entry(
                parent_inode,
                parent_attr,
            );

            add_entry(
                dir_entry,
                entry,
            )?;
        }

        let visible_backing_count = entries
            .iter()
            .filter(|(name, _)| {
                !expose_virtual_files
                    || !matches!(name.as_str(), "key" | "pub")
            })
            .count();

        let backing_entries = entries
            .iter()
            .filter(|(name, _)| {
                !expose_virtual_files
                    || !matches!(name.as_str(), "key" | "pub")
            });

        for (index, (name, metadata)) in backing_entries.enumerate() {
            let entry_offset = (index + 3) as u64;

            if entry_offset <= offset {
                continue;
            }

            let child_path = path.join(name);
            let child_inode = self.inode_for_path(&child_path);

            let type_ = if metadata.is_dir() {
                libc::DT_DIR as u32
            } else if metadata.is_file() {
                libc::DT_REG as u32
            } else {
                libc::DT_UNKNOWN as u32
            };

            let attr = Self::metadata_attr(
                child_inode,
                metadata,
            )?;

            let dir_entry = DirEntry {
                ino: child_inode,
                offset: entry_offset,
                type_,
                name: name.as_bytes(),
            };

            let entry = Self::entry(child_inode, attr);

            add_entry(dir_entry, entry)?;
        }

        if expose_virtual_files {
            let key_offset = (visible_backing_count + 3) as u64;

            if offset < key_offset {
                let key_path = path.join("key");
                let key_inode = self.inode_for_path(&key_path);

                let content = self.generator.generate(c"key");

                let attr = Self::file_attr(
                    key_inode,
                    content.len() as u64,
                );

                let dir_entry = DirEntry {
                    ino: key_inode,
                    offset: key_offset,
                    type_: libc::DT_REG as u32,
                    name: b"key",
                };

                let entry = Self::entry(key_inode, attr);

                add_entry(dir_entry, entry)?;
            }

            let pub_offset = key_offset + 1;

            if offset < pub_offset {
                let pub_path = path.join("pub");
                let pub_inode = self.inode_for_path(&pub_path);

                let content = self.generator.generate(c"pub");

                let attr = Self::file_attr(
                    pub_inode,
                    content.len() as u64,
                );

                let dir_entry = DirEntry {
                    ino: pub_inode,
                    offset: pub_offset,
                    type_: libc::DT_REG as u32,
                    name: b"pub",
                };

                let entry = Self::entry(pub_inode, attr);

                add_entry(dir_entry, entry)?;
            }
        }

        Ok(())
    }


    fn write(
        &self,
        _ctx: &Context,
        _inode: Self::Inode,
        _handle: Self::Handle,
        _reader: &mut dyn ZeroCopyReader,
        _size: u32,
        _offset: u64,
        _lock_owner: Option<u64>,
        _delayed_write: bool,
        _flags: u32,
        _fuse_flags: u32,
    ) -> io::Result<usize> {
        Err(
            io::Error::from_raw_os_error(
                libc::EROFS,
            )
        )
    }


    fn statfs(
        &self,
        _ctx: &Context,
        _inode: Self::Inode,
    ) -> io::Result<statvfs64> {
        let backing = self.backing.statvfs()?;

        let mut stat: statvfs64 = unsafe {
            std::mem::zeroed()
        };

        stat.f_bsize = backing.f_bsize as _;
        stat.f_frsize = backing.f_frsize as _;

        stat.f_blocks = backing.f_blocks as _;
        stat.f_bfree = backing.f_bfree as _;
        stat.f_bavail = backing.f_bavail as _;

        stat.f_files = backing.f_files as _;
        stat.f_ffree = backing.f_ffree as _;
        stat.f_favail = backing.f_favail as _;

        stat.f_namemax = backing.f_namemax as _;

        Ok(stat)
    }


}
