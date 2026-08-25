


use std::{
    ffi::CStr,
    io,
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
    inode::{
        inode_for_name,
        KEY_INODE,
        PUB_INODE,
        ROOT_INODE,
    },
};

pub struct HdFileSystem<G> {
    generator: G,
}

impl<G> HdFileSystem<G>
where
    G: Generator,
{
    pub fn new(generator: G) -> Self {
        Self { generator }
    }

    fn file_content(&self, inode: u64) -> Vec<u8> {
        match inode {
            KEY_INODE => {
                let name = c"key";
                self.generator.generate(name)
            }

            PUB_INODE => {
                let name = c"pub";
                self.generator.generate(name)
            }

            _ => Vec::new(),
        }
    }

    fn root_attr() -> stat64 {
        let mut attr: stat64 = unsafe {
            std::mem::zeroed()
        };

        attr.st_ino = ROOT_INODE;
        attr.st_mode = (libc::S_IFDIR | 0o755) as _;
        attr.st_nlink = 2;
        attr.st_uid = unsafe { libc::getuid() };
        attr.st_gid = unsafe { libc::getgid() };

        attr
    }

    fn file_attr(inode: u64, size: u64) -> stat64 {
        let mut attr: stat64 = unsafe {
            std::mem::zeroed()
        };

        attr.st_ino = inode;
        attr.st_mode = (libc::S_IFREG | 0o444) as _;
        attr.st_nlink = 1;
        attr.st_size = size as _;
        attr.st_uid = unsafe { libc::getuid() };
        attr.st_gid = unsafe { libc::getgid() };

        attr
    }

    fn entry(inode: u64, attr: stat64) -> Entry {
        Entry {
            inode,
            generation: 0,
            attr,
            attr_flags: 0,
            attr_timeout: Duration::from_secs(1),
            entry_timeout: Duration::from_secs(1),
        }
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

    fn is_file(inode: u64) -> bool {
        inode == KEY_INODE || inode == PUB_INODE
    }
}

impl<G> FileSystem for HdFileSystem<G>
where
    G: Generator,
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
        if parent != ROOT_INODE {
            return Err(Self::not_directory());
        }

        let name = name
            .to_str()
            .map_err(|_| {
                Self::invalid_input(
                    "invalid UTF-8 filename",
                )
            })?;

        let inode = match inode_for_name(name) {
            Some(inode) => inode,
            None => return Err(Self::not_found()),
        };

        let content = self.file_content(inode);

        let attr =
            Self::file_attr(inode, content.len() as u64);

        Ok(Self::entry(inode, attr))
    }

    fn getattr(
        &self,
        _ctx: &Context,
        inode: Self::Inode,
        _handle: Option<Self::Handle>,
    ) -> io::Result<(stat64, Duration)> {
        match inode {
            ROOT_INODE => Ok((
                Self::root_attr(),
                Duration::from_secs(1),
            )),

            KEY_INODE | PUB_INODE => {
                let content =
                    self.file_content(inode);

                Ok((
                    Self::file_attr(
                        inode,
                        content.len() as u64,
                    ),
                    Duration::from_secs(1),
                ))
            }

            _ => Err(Self::not_found()),
        }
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
        if !Self::is_file(inode) {
            return Err(Self::not_found());
        }

        let access =
            flags & (libc::O_ACCMODE as u32);

        if access != libc::O_RDONLY as u32 {
            return Err(
                io::Error::from_raw_os_error(
                    libc::EACCES,
                )
            );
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
        if !Self::is_file(inode) {
            return Err(Self::not_found());
        }

        let content = self.file_content(inode);

        let offset = offset as usize;

        if offset >= content.len() {
            return Ok(0);
        }

        let end = std::cmp::min(
            offset + size as usize,
            content.len(),
        );

        let data = &content[offset..end];

        writer.write(data)?;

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
        eprintln!("HDMASTER: opendir inode={}", inode);
        if inode != ROOT_INODE {
            return Err(Self::not_directory());
        }

        Ok((
            Some(ROOT_INODE),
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

        if inode != ROOT_INODE {
            return Err(Self::not_directory());
        }

        let entries: &[(u64, &[u8], u64, u32)] = &[
            (1, b".",  ROOT_INODE, libc::DT_DIR as u32),
            (2, b"..", ROOT_INODE, libc::DT_DIR as u32),
            (3, b"key", KEY_INODE,  libc::DT_REG as u32),
            (4, b"pub", PUB_INODE,  libc::DT_REG as u32),
        ];

        for (entry_offset, name, inode, type_) in entries {
            if *entry_offset <= offset {
                continue;
            }

            let entry = DirEntry {
                ino: *inode,
                offset: *entry_offset,
                type_: *type_,
                name,
            };

            add_entry(entry)?;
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

        if inode != ROOT_INODE {
            return Err(Self::not_directory());
        }

        let entries: &[(u64, &[u8], u64, u32)] = &[
            (1, b".",  ROOT_INODE, libc::DT_DIR as u32),
            (2, b"..", ROOT_INODE, libc::DT_DIR as u32),
            (3, b"key", KEY_INODE,  libc::DT_REG as u32),
            (4, b"pub", PUB_INODE,  libc::DT_REG as u32),
        ];

        for (entry_offset, name, inode, type_) in entries {
            if *entry_offset <= offset {
                continue;
            }

            let attr = match *inode {
                ROOT_INODE => Self::root_attr(),

                KEY_INODE | PUB_INODE => {
                    let content = self.file_content(*inode);
                    Self::file_attr(*inode, content.len() as u64)
                }

                _ => return Err(Self::not_found()),
            };

            let dir_entry = DirEntry {
                ino: *inode,
                offset: *entry_offset,
                type_: *type_,
                name,
            };

            let entry = Self::entry(*inode, attr);

            add_entry(dir_entry, entry)?;
        }

        Ok(())
    }


    // fn readdir(
    //     &self,
    //     _ctx: &Context,
    //     inode: Self::Inode,
    //     _handle: Self::Handle,
    //     _size: u32,
    //     offset: u64,
    //     add_entry: &mut dyn FnMut(DirEntry<'_>) -> io::Result<usize>,
    // ) -> io::Result<()> {

    //     eprintln!(
    //         "HDMASTER: readdir called: inode={}, offset={}",
    //         inode, offset
    //     );

    //     if inode != ROOT_INODE {
    //         return Err(Self::not_directory());
    //     }

    //     let entries: &[(u64, &[u8], u64, u32)] = &[
    //         (1, b".",  ROOT_INODE, libc::DT_DIR as u32),
    //         (2, b"..", ROOT_INODE, libc::DT_DIR as u32),
    //         (3, b"key", KEY_INODE,  libc::DT_REG as u32),
    //         (4, b"pub", PUB_INODE,  libc::DT_REG as u32),
    //     ];

    //     for (entry_offset, name, inode, type_) in entries {
    //         if *entry_offset <= offset {
    //             continue;
    //         }

    //         let entry = DirEntry {
    //             ino: *inode,
    //             offset: *entry_offset,
    //             type_: *type_,
    //             name,
    //         };

    //         add_entry(entry)?;
    //     }

    //     Ok(())
    // }

    fn statfs(
        &self,
        _ctx: &Context,
        _inode: Self::Inode,
    ) -> io::Result<statvfs64> {
        let mut stat: statvfs64 = unsafe {
            std::mem::zeroed()
        };

        stat.f_bsize = 4096;
        stat.f_frsize = 4096;

        stat.f_blocks = 1;
        stat.f_bfree = 1;
        stat.f_bavail = 1;

        stat.f_files = 3;
        stat.f_ffree = 0;
        stat.f_favail = 0;

        stat.f_namemax = 255;

        Ok(stat)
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
}
