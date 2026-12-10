//! Backing filesystems for the HDMaster mount.

mod cryfs;
mod plain;
mod store;

pub use cryfs::{mount as mount_cryfs, CryfsVault};
pub use plain::PlainDevice;
pub use store::BackingStore;
