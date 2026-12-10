use std::fmt;
use std::sync::Arc;

use cryfs_rustfs::object_based_api::{Device, File};
use cryfs_rustfs::{FsError, FsResult, OpenInFlags};
use cryfs_utils::async_drop::{AsyncDrop, AsyncDropGuard};

use crate::fuse::generator::Generator;
use crate::fuse::policy::VirtualFilePolicy;

use super::{read_only_error, HdMasterDevice, HdOpenFile, Overlay, VirtualContent};

/// A file of the backing device, or a generated virtual file.
pub enum HdFile<'a, B: Device + fmt::Debug + Send + Sync + 'static, G: Send + Sync, P: Send + Sync>
where
    B: 'a,
{
    Backed(AsyncDropGuard<B::File<'a>>),
    Virtual {
        content: Arc<VirtualContent>,
        overlay: Arc<Overlay<G, P>>,
    },
}

impl<'a, B, G, P> HdFile<'a, B, G, P>
where
    B: Device + fmt::Debug + Send + Sync + 'static,
    for<'x> B::File<'x>: Send,
    B::OpenFile: Send + Sync,
    G: Send + Sync,
    P: Send + Sync,
{
    pub(super) fn backed(inner: AsyncDropGuard<B::File<'a>>) -> AsyncDropGuard<Self> {
        AsyncDropGuard::new(Self::Backed(inner))
    }

    pub(super) fn virtual_file(
        content: Arc<VirtualContent>,
        overlay: Arc<Overlay<G, P>>,
    ) -> AsyncDropGuard<Self> {
        AsyncDropGuard::new(Self::Virtual { content, overlay })
    }
}

impl<'a, B, G, P> fmt::Debug for HdFile<'a, B, G, P>
where
    B: Device + fmt::Debug + Send + Sync + 'static,
    for<'x> B::File<'x>: Send,
    B::OpenFile: Send + Sync,
    G: Send + Sync,
    P: Send + Sync,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Backed(_) => f.debug_struct("HdFile::Backed").finish_non_exhaustive(),
            Self::Virtual { content, .. } => f
                .debug_struct("HdFile::Virtual")
                .field("content", content)
                .finish_non_exhaustive(),
        }
    }
}

impl<'a, B, G, P> AsyncDrop for HdFile<'a, B, G, P>
where
    B: Device + fmt::Debug + Send + Sync + 'static,
    for<'x> B::File<'x>: Send,
    B::OpenFile: Send + Sync,
    G: Send + Sync,
    P: Send + Sync,
{
    type Error = FsError;

    async fn async_drop_impl(self) -> Result<(), Self::Error> {
        match self {
            Self::Backed(inner) => inner.async_drop().await,
            Self::Virtual { .. } => Ok(()),
        }
    }
}

impl<'a, B, G, P> File for HdFile<'a, B, G, P>
where
    B: Device + fmt::Debug + Send + Sync + 'static,
    for<'x> B::File<'x>: Send,
    B::OpenFile: Send + Sync,
    G: Generator + Send + Sync + 'static,
    P: VirtualFilePolicy + Send + Sync + 'static,
{
    type Device = HdMasterDevice<B, G, P>;

    async fn into_open(
        this: AsyncDropGuard<Self>,
        flags: OpenInFlags,
    ) -> FsResult<AsyncDropGuard<HdOpenFile<B, G, P>>> {
        match this.unsafe_into_inner_dont_drop() {
            Self::Backed(inner) => Ok(HdOpenFile::backed(
                <B::File<'a> as File>::into_open(inner, flags).await?,
            )),
            Self::Virtual { content, overlay } => {
                // Generated output is never writable.
                if flags != OpenInFlags::Read {
                    return Err(read_only_error());
                }
                Ok(HdOpenFile::virtual_file(content, overlay))
            }
        }
    }
}
