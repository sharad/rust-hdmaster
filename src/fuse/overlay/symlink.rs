use std::fmt;
use std::sync::Arc;

use cryfs_rustfs::object_based_api::{Device, Symlink};
use cryfs_rustfs::{FsError, FsResult};
use cryfs_utils::async_drop::{AsyncDrop, AsyncDropGuard};
use cryfs_utils::path::AbsolutePathBuf;

use crate::fuse::generator::Generator;
use crate::fuse::policy::VirtualFilePolicy;

use super::{HdMasterDevice, HdNode, Overlay};

/// A symlink of the backing device. Virtual files are never symlinks.
pub struct HdSymlink<
    'a,
    B: Device + fmt::Debug + Send + Sync + 'static,
    G: Send + Sync,
    P: Send + Sync,
> where
    B: 'a,
{
    inner: AsyncDropGuard<B::Symlink<'a>>,
    path: AbsolutePathBuf,
    overlay: Arc<Overlay<G, P>>,
}

impl<'a, B, G, P> HdSymlink<'a, B, G, P>
where
    B: Device + fmt::Debug + Send + Sync + 'static,
    for<'x> B::File<'x>: Send,
    B::OpenFile: Send + Sync,
    G: Send + Sync,
    P: Send + Sync,
{
    pub(super) fn new(
        inner: AsyncDropGuard<B::Symlink<'a>>,
        path: AbsolutePathBuf,
        overlay: Arc<Overlay<G, P>>,
    ) -> AsyncDropGuard<Self> {
        AsyncDropGuard::new(Self {
            inner,
            path,
            overlay,
        })
    }
}

impl<'a, B, G, P> fmt::Debug for HdSymlink<'a, B, G, P>
where
    B: Device + fmt::Debug + Send + Sync + 'static,
    for<'x> B::File<'x>: Send,
    B::OpenFile: Send + Sync,
    G: Send + Sync,
    P: Send + Sync,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HdSymlink")
            .field("path", &self.path.as_str())
            .finish_non_exhaustive()
    }
}

impl<'a, B, G, P> AsyncDrop for HdSymlink<'a, B, G, P>
where
    B: Device + fmt::Debug + Send + Sync + 'static,
    for<'x> B::File<'x>: Send,
    B::OpenFile: Send + Sync,
    G: Send + Sync,
    P: Send + Sync,
{
    type Error = FsError;

    async fn async_drop_impl(self) -> Result<(), Self::Error> {
        self.inner.async_drop().await
    }
}

impl<'a, B, G, P> Symlink for HdSymlink<'a, B, G, P>
where
    B: Device + fmt::Debug + Send + Sync + 'static,
    for<'x> B::File<'x>: Send,
    B::OpenFile: Send + Sync,
    G: Generator + Send + Sync + 'static,
    P: VirtualFilePolicy + Send + Sync + 'static,
{
    type Device = HdMasterDevice<B, G, P>;

    fn into_node(this: AsyncDropGuard<Self>) -> AsyncDropGuard<HdNode<B, G, P>> {
        let Self {
            inner,
            path,
            overlay,
        } = this.unsafe_into_inner_dont_drop();
        AsyncDropGuard::new(HdNode::backed(
            <B::Symlink<'a> as Symlink>::into_node(inner),
            path,
            overlay,
        ))
    }

    async fn target(&self) -> FsResult<String> {
        self.inner.target().await
    }
}
