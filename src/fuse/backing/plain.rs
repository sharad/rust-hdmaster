//! Plain (unencrypted) directory backing.
//!
//! All operations go through [`BackingStore`], which resolves paths relative
//! to a directory descriptor opened before the mount. Blocking syscalls are
//! moved to `spawn_blocking` so they never run on a runtime worker.
//!
//! This backing is read-only for now: mutating operations return `EROFS`.

use std::fs::Metadata;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cryfs_rustfs::object_based_api::{Device, Dir, File, Node, OpenFile, Symlink};
use cryfs_rustfs::{
    Data, DirEntry, FsError, FsResult, Gid, Mode, NodeAttrs, NodeKind, NumBytes, OpenInFlags,
    Statfs, Uid,
};
use cryfs_utils::async_drop::{AsyncDrop, AsyncDropGuard};
use cryfs_utils::path::{AbsolutePath, AbsolutePathBuf, PathComponent, PathComponentBuf};

use super::store::BackingStore;
use crate::fuse::read_only_error;

/// A directory tree exposed as a `rustfs` device.
pub struct PlainDevice {
    store: Arc<BackingStore>,
}

impl PlainDevice {
    pub fn new(store: Arc<BackingStore>) -> AsyncDropGuard<Self> {
        AsyncDropGuard::new(Self { store })
    }
}

impl std::fmt::Debug for PlainDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlainDevice")
            .field("root", &self.store.root())
            .finish()
    }
}

impl AsyncDrop for PlainDevice {
    type Error = FsError;

    async fn async_drop_impl(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl Device for PlainDevice {
    type Node = PlainNode;
    type Dir<'a> = PlainDir;
    type Symlink<'a> = PlainSymlink;
    type File<'a> = PlainFile;
    type OpenFile = PlainOpenFile;

    async fn rootdir(&self) -> FsResult<AsyncDropGuard<PlainDir>> {
        Ok(AsyncDropGuard::new(PlainDir {
            store: Arc::clone(&self.store),
            path: AbsolutePathBuf::root(),
        }))
    }

    async fn rename(&self, _from: &AbsolutePath, _to: &AbsolutePath) -> FsResult<()> {
        Err(read_only_error())
    }

    async fn statfs(&self) -> FsResult<Statfs> {
        let stat = blocking(Arc::clone(&self.store), |store| store.statvfs()).await?;
        Ok(Statfs {
            max_filename_length: stat.f_namemax as u32,
            blocksize: stat.f_bsize as u32,
            num_total_blocks: stat.f_blocks,
            num_free_blocks: stat.f_bfree,
            num_available_blocks: stat.f_bavail,
            num_total_inodes: stat.f_files,
            num_free_inodes: stat.f_ffree,
        })
    }
}

pub struct PlainDir {
    store: Arc<BackingStore>,
    path: AbsolutePathBuf,
}

impl std::fmt::Debug for PlainDir {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlainDir")
            .field("path", &self.path.as_str())
            .finish()
    }
}

impl AsyncDrop for PlainDir {
    type Error = FsError;

    async fn async_drop_impl(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl Dir for PlainDir {
    type Device = PlainDevice;

    fn into_node(this: AsyncDropGuard<Self>) -> AsyncDropGuard<PlainNode> {
        let this = this.unsafe_into_inner_dont_drop();
        AsyncDropGuard::new(PlainNode {
            store: this.store,
            path: this.path,
        })
    }

    async fn entries(&self) -> FsResult<Vec<DirEntry>> {
        let entries = blocking(Arc::clone(&self.store), {
            let path = PathBuf::from(self.path.as_str());
            move |store| store.read_dir(&path)
        })
        .await?;

        entries
            .into_iter()
            .map(|(name, metadata)| {
                Ok(DirEntry {
                    name: PathComponentBuf::try_from_string(name)
                        .map_err(|_| FsError::InvalidPath)?,
                    kind: node_kind(&metadata),
                })
            })
            .collect()
    }

    async fn lookup_child(&self, name: &PathComponent) -> FsResult<AsyncDropGuard<PlainNode>> {
        let path = self.path.clone().push(name);
        let path_for_io = PathBuf::from(path.as_str());

        blocking(Arc::clone(&self.store), move |store| {
            store.symlink_metadata(&path_for_io)
        })
        .await?;

        Ok(AsyncDropGuard::new(PlainNode {
            store: Arc::clone(&self.store),
            path,
        }))
    }

    async fn rename_child(
        &self,
        _oldname: &PathComponent,
        _newname: &PathComponent,
    ) -> FsResult<()> {
        Err(read_only_error())
    }

    async fn move_child_to(
        &self,
        _oldname: &PathComponent,
        newparent: AsyncDropGuard<Self>,
        _newname: &PathComponent,
    ) -> FsResult<()> {
        newparent.async_drop().await?;
        Err(read_only_error())
    }

    async fn create_child_dir(
        &self,
        _name: &PathComponent,
        _mode: Mode,
        _uid: Uid,
        _gid: Gid,
    ) -> FsResult<(NodeAttrs, AsyncDropGuard<PlainDir>)> {
        Err(read_only_error())
    }

    async fn remove_child_dir(&self, _name: &PathComponent) -> FsResult<()> {
        Err(read_only_error())
    }

    async fn create_child_symlink(
        &self,
        _name: &PathComponent,
        _target: &str,
        _uid: Uid,
        _gid: Gid,
    ) -> FsResult<(NodeAttrs, AsyncDropGuard<PlainSymlink>)> {
        Err(read_only_error())
    }

    async fn remove_child_file_or_symlink(&self, _name: &PathComponent) -> FsResult<()> {
        Err(read_only_error())
    }

    async fn create_and_open_file(
        &self,
        _name: &PathComponent,
        _mode: Mode,
        _uid: Uid,
        _gid: Gid,
        _flags: OpenInFlags,
    ) -> FsResult<(
        NodeAttrs,
        AsyncDropGuard<PlainNode>,
        AsyncDropGuard<PlainOpenFile>,
    )> {
        Err(read_only_error())
    }

    async fn fsync(&self, _datasync: bool) -> FsResult<()> {
        Ok(())
    }
}

pub struct PlainNode {
    store: Arc<BackingStore>,
    path: AbsolutePathBuf,
}

impl PlainNode {
    async fn metadata(&self) -> FsResult<Metadata> {
        let path = PathBuf::from(self.path.as_str());
        blocking(Arc::clone(&self.store), move |store| {
            store.symlink_metadata(&path)
        })
        .await
    }
}

impl std::fmt::Debug for PlainNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlainNode")
            .field("path", &self.path.as_str())
            .finish()
    }
}

impl AsyncDrop for PlainNode {
    type Error = FsError;

    async fn async_drop_impl(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl Node for PlainNode {
    type Device = PlainDevice;

    async fn as_file(&self) -> FsResult<AsyncDropGuard<PlainFile>> {
        if self.metadata().await?.is_dir() {
            return Err(FsError::NodeIsADirectory);
        }
        Ok(AsyncDropGuard::new(PlainFile {
            store: Arc::clone(&self.store),
            path: self.path.clone(),
        }))
    }

    async fn as_dir(&self) -> FsResult<AsyncDropGuard<PlainDir>> {
        if !self.metadata().await?.is_dir() {
            return Err(FsError::NodeIsNotADirectory);
        }
        Ok(AsyncDropGuard::new(PlainDir {
            store: Arc::clone(&self.store),
            path: self.path.clone(),
        }))
    }

    async fn as_symlink(&self) -> FsResult<AsyncDropGuard<PlainSymlink>> {
        if !self.metadata().await?.file_type().is_symlink() {
            return Err(FsError::NodeIsNotASymlink);
        }
        Ok(AsyncDropGuard::new(PlainSymlink {
            store: Arc::clone(&self.store),
            path: self.path.clone(),
        }))
    }

    async fn getattr(&self) -> FsResult<NodeAttrs> {
        Ok(node_attrs(&self.metadata().await?))
    }

    async fn setattr(
        &self,
        _mode: Option<Mode>,
        _uid: Option<Uid>,
        _gid: Option<Gid>,
        _size: Option<NumBytes>,
        _atime: Option<SystemTime>,
        _mtime: Option<SystemTime>,
        _ctime: Option<SystemTime>,
    ) -> FsResult<NodeAttrs> {
        Err(read_only_error())
    }
}

pub struct PlainFile {
    store: Arc<BackingStore>,
    path: AbsolutePathBuf,
}

impl std::fmt::Debug for PlainFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlainFile")
            .field("path", &self.path.as_str())
            .finish()
    }
}

impl AsyncDrop for PlainFile {
    type Error = FsError;

    async fn async_drop_impl(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl File for PlainFile {
    type Device = PlainDevice;

    async fn into_open(
        this: AsyncDropGuard<Self>,
        flags: OpenInFlags,
    ) -> FsResult<AsyncDropGuard<PlainOpenFile>> {
        if flags != OpenInFlags::Read {
            return Err(read_only_error());
        }
        let this = this.unsafe_into_inner_dont_drop();
        Ok(AsyncDropGuard::new(PlainOpenFile {
            store: this.store,
            path: this.path,
        }))
    }
}

pub struct PlainOpenFile {
    store: Arc<BackingStore>,
    path: AbsolutePathBuf,
}

impl std::fmt::Debug for PlainOpenFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlainOpenFile")
            .field("path", &self.path.as_str())
            .finish()
    }
}

impl AsyncDrop for PlainOpenFile {
    type Error = FsError;

    async fn async_drop_impl(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl OpenFile for PlainOpenFile {
    async fn getattr(&self) -> FsResult<NodeAttrs> {
        let path = PathBuf::from(self.path.as_str());
        let metadata = blocking(Arc::clone(&self.store), move |store| {
            store.symlink_metadata(&path)
        })
        .await?;
        Ok(node_attrs(&metadata))
    }

    async fn setattr(
        &self,
        _mode: Option<Mode>,
        _uid: Option<Uid>,
        _gid: Option<Gid>,
        _size: Option<NumBytes>,
        _atime: Option<SystemTime>,
        _mtime: Option<SystemTime>,
        _ctime: Option<SystemTime>,
    ) -> FsResult<NodeAttrs> {
        Err(read_only_error())
    }

    async fn read(&self, offset: NumBytes, size: NumBytes) -> FsResult<Data> {
        let path = PathBuf::from(self.path.as_str());
        let offset = u64::from(offset);
        let size = usize::try_from(u64::from(size)).unwrap_or(usize::MAX);

        let data = blocking(Arc::clone(&self.store), move |store| {
            store.read_range(&path, offset, size)
        })
        .await?;

        Ok(Data::from(data))
    }

    async fn write(&self, _offset: NumBytes, _data: Data) -> FsResult<()> {
        Err(read_only_error())
    }

    async fn flush(&self) -> FsResult<()> {
        Ok(())
    }

    async fn fsync(&self, _datasync: bool) -> FsResult<()> {
        Ok(())
    }
}

pub struct PlainSymlink {
    store: Arc<BackingStore>,
    path: AbsolutePathBuf,
}

impl std::fmt::Debug for PlainSymlink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlainSymlink")
            .field("path", &self.path.as_str())
            .finish()
    }
}

impl AsyncDrop for PlainSymlink {
    type Error = FsError;

    async fn async_drop_impl(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl Symlink for PlainSymlink {
    type Device = PlainDevice;

    fn into_node(this: AsyncDropGuard<Self>) -> AsyncDropGuard<PlainNode> {
        let this = this.unsafe_into_inner_dont_drop();
        AsyncDropGuard::new(PlainNode {
            store: this.store,
            path: this.path,
        })
    }

    async fn target(&self) -> FsResult<String> {
        let path = PathBuf::from(self.path.as_str());
        let target = blocking(Arc::clone(&self.store), move |store| store.read_link(&path)).await?;

        target
            .into_os_string()
            .into_string()
            .map_err(|_| FsError::InvalidPath)
    }
}

async fn blocking<T, F>(store: Arc<BackingStore>, operation: F) -> FsResult<T>
where
    F: FnOnce(&BackingStore) -> io::Result<T> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(move || operation(&store))
        .await
        .map_err(|_| FsError::Custom {
            error_code: libc::EIO,
        })?
        .map_err(io_error)
}

fn io_error(error: io::Error) -> FsError {
    match error.raw_os_error() {
        Some(error_code) => FsError::Custom { error_code },
        None => FsError::Custom {
            error_code: libc::EIO,
        },
    }
}

fn node_kind(metadata: &Metadata) -> NodeKind {
    let file_type = metadata.file_type();
    if file_type.is_dir() {
        NodeKind::Dir
    } else if file_type.is_symlink() {
        NodeKind::Symlink
    } else {
        NodeKind::File
    }
}

fn node_attrs(metadata: &Metadata) -> NodeAttrs {
    NodeAttrs {
        nlink: u32::try_from(metadata.nlink()).unwrap_or(u32::MAX),
        mode: Mode::from(metadata.mode()),
        uid: Uid::from(metadata.uid()),
        gid: Gid::from(metadata.gid()),
        num_bytes: NumBytes::from(metadata.len()),
        num_blocks: Some(metadata.blocks()),
        atime: system_time(metadata.atime(), metadata.atime_nsec()),
        mtime: system_time(metadata.mtime(), metadata.mtime_nsec()),
        ctime: system_time(metadata.ctime(), metadata.ctime_nsec()),
    }
}

fn system_time(seconds: i64, nanos: i64) -> SystemTime {
    let nanos = u32::try_from(nanos.clamp(0, 999_999_999)).unwrap_or(0);
    if seconds >= 0 {
        UNIX_EPOCH + Duration::new(seconds as u64, nanos)
    } else {
        UNIX_EPOCH - Duration::new(seconds.unsigned_abs(), 0)
    }
}
