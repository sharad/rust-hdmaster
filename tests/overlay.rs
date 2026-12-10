//! Drives the HDMaster overlay through the CryFS `rustfs` object API.
//!
//! These tests exercise the same code path the FUSE backend uses, without
//! needing `/dev/fuse`.

use std::path::Path;
use std::sync::Arc;

use cryfs_rustfs::object_based_api::{Device, Dir, File, Node, OpenFile, Symlink};
use cryfs_rustfs::{FsError, Gid, NumBytes, OpenInFlags, Uid};
use cryfs_utils::async_drop::AsyncDropGuard;
use cryfs_utils::path::PathComponent;
use cryfs_utils::with_async_drop;

use rust_hdmaster::fuse::backing::{BackingStore, PlainDevice};
use rust_hdmaster::fuse::generator::FillerGenerator;
use rust_hdmaster::fuse::overlay::HdMasterDevice;
use rust_hdmaster::fuse::policy::{AlwaysExposePolicy, VirtualFilePolicy};

type Device_ = HdMasterDevice<PlainDevice, FillerGenerator, AlwaysExposePolicy>;

fn device(root: &Path) -> AsyncDropGuard<Device_> {
    let store = Arc::new(BackingStore::new(root).unwrap());
    HdMasterDevice::new(
        PlainDevice::new(store),
        FillerGenerator,
        AlwaysExposePolicy,
        Uid::from(0u32),
        Gid::from(0u32),
    )
}

fn component(name: &str) -> &PathComponent {
    PathComponent::try_from_str(name).unwrap()
}

fn names(entries: &[cryfs_rustfs::DirEntry]) -> Vec<String> {
    let mut names: Vec<String> = entries
        .iter()
        .map(|entry| entry.name.as_str().to_owned())
        .collect();
    names.sort();
    names
}

async fn read_all(open: &AsyncDropGuard<impl OpenFile>) -> Vec<u8> {
    open.read(NumBytes::from(0u64), NumBytes::from(4096u64))
        .await
        .unwrap()
        .as_ref()
        .to_vec()
}

#[tokio::test]
async fn root_lists_backing_and_virtual_entries() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), b"hello").unwrap();
    std::fs::create_dir(tmp.path().join("sub")).unwrap();

    let device = device(tmp.path());
    let result: Result<(), FsError> = with_async_drop!(device, {
        let root = device.rootdir().await?;
        with_async_drop!(root, {
            assert_eq!(
                names(&root.entries().await?),
                vec!["a.txt", "key", "pub", "sub"]
            );
            Ok(())
        })
    });
    result.unwrap();
}

#[tokio::test]
async fn virtual_key_and_pub_return_generated_content() {
    let tmp = tempfile::tempdir().unwrap();

    let device = device(tmp.path());
    let result: Result<(), FsError> = with_async_drop!(device, {
        let root = device.rootdir().await?;
        with_async_drop!(root, {
            for name in ["key", "pub"] {
                let node = root.lookup_child(component(name)).await?;
                let expected = format!("GENERATED {} CONTENT for /\n", name);

                let attrs = node.getattr().await?;
                assert_eq!(attrs.num_bytes, NumBytes::from(expected.len() as u64));
                assert_eq!(attrs.mode.node_kind(), cryfs_rustfs::NodeKind::File);

                let file = node.as_file().await?;
                let open = File::into_open(file, OpenInFlags::Read).await?;
                with_async_drop!(open, {
                    assert_eq!(read_all(&open).await, expected.as_bytes());
                    Ok::<(), FsError>(())
                })?;
                node.async_drop().await?;
            }
            Ok(())
        })
    });
    result.unwrap();
}

#[tokio::test]
async fn virtual_files_are_read_only() {
    let tmp = tempfile::tempdir().unwrap();

    let device = device(tmp.path());
    let result: Result<(), FsError> = with_async_drop!(device, {
        let root = device.rootdir().await?;
        with_async_drop!(root, {
            let node = root.lookup_child(component("key")).await?;
            let file = node.as_file().await?;
            let error = File::into_open(file, OpenInFlags::Write).await.unwrap_err();
            assert_eq!(error.system_error_code(), libc::EROFS);

            let error = node
                .setattr(None, None, None, None, None, None, None)
                .await
                .unwrap_err();
            assert_eq!(error.system_error_code(), libc::EROFS);

            let error = root
                .remove_child_file_or_symlink(component("key"))
                .await
                .unwrap_err();
            assert_eq!(error.system_error_code(), libc::EROFS);

            node.async_drop().await?;
            Ok(())
        })
    });
    result.unwrap();
}

#[tokio::test]
async fn backing_files_and_directories_are_passed_through() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), b"hello").unwrap();
    std::fs::create_dir(tmp.path().join("sub")).unwrap();
    std::fs::write(tmp.path().join("sub/b.txt"), b"nested").unwrap();

    let device = device(tmp.path());
    let result: Result<(), FsError> = with_async_drop!(device, {
        let root = device.rootdir().await?;
        with_async_drop!(root, {
            let node = root.lookup_child(component("a.txt")).await?;
            assert_eq!(node.getattr().await?.num_bytes, NumBytes::from(5u64));
            let file = node.as_file().await?;
            let open = File::into_open(file, OpenInFlags::Read).await?;
            with_async_drop!(open, {
                assert_eq!(read_all(&open).await, b"hello");
                Ok::<(), FsError>(())
            })?;
            node.async_drop().await?;

            let sub_node = root.lookup_child(component("sub")).await?;
            let sub = sub_node.as_dir().await?;
            with_async_drop!(sub, {
                assert_eq!(names(&sub.entries().await?), vec!["b.txt", "key", "pub"]);
                Ok::<(), FsError>(())
            })?;
            sub_node.async_drop().await?;

            Ok(())
        })
    });
    result.unwrap();
}

#[tokio::test]
async fn virtual_content_is_per_directory() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("sub")).unwrap();

    let device = device(tmp.path());
    let result: Result<(), FsError> = with_async_drop!(device, {
        let root = device.rootdir().await?;
        with_async_drop!(root, {
            let sub_node = root.lookup_child(component("sub")).await?;
            let sub = sub_node.as_dir().await?;
            with_async_drop!(sub, {
                let key = sub.lookup_child(component("key")).await?;
                let file = key.as_file().await?;
                let open = File::into_open(file, OpenInFlags::Read).await?;
                with_async_drop!(open, {
                    let content = String::from_utf8(read_all(&open).await).unwrap();
                    assert!(
                        content.contains("for /sub"),
                        "unexpected content: {content}"
                    );
                    Ok::<(), FsError>(())
                })?;
                key.async_drop().await?;
                Ok::<(), FsError>(())
            })?;
            sub_node.async_drop().await?;
            Ok(())
        })
    });
    result.unwrap();
}

#[tokio::test]
async fn virtual_entries_take_precedence_over_backing_names() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("key"), b"backing key").unwrap();

    let device = device(tmp.path());
    let result: Result<(), FsError> = with_async_drop!(device, {
        let root = device.rootdir().await?;
        with_async_drop!(root, {
            let entries = root.entries().await?;
            assert_eq!(names(&entries), vec!["key", "pub"]);

            let key = root.lookup_child(component("key")).await?;
            let file = key.as_file().await?;
            let open = File::into_open(file, OpenInFlags::Read).await?;
            with_async_drop!(open, {
                let content = read_all(&open).await;
                assert_ne!(content, b"backing key");
                assert!(String::from_utf8_lossy(&content).starts_with("GENERATED key"));
                Ok::<(), FsError>(())
            })?;
            key.async_drop().await?;
            Ok(())
        })
    });
    result.unwrap();
}

struct HideAll;

impl VirtualFilePolicy for HideAll {
    fn expose(&self, _path: &Path) -> bool {
        false
    }
}

#[tokio::test]
async fn policy_can_hide_virtual_files() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), b"hello").unwrap();

    let store = Arc::new(BackingStore::new(tmp.path()).unwrap());
    let device: AsyncDropGuard<HdMasterDevice<PlainDevice, FillerGenerator, HideAll>> =
        HdMasterDevice::new(
            PlainDevice::new(store),
            FillerGenerator,
            HideAll,
            Uid::from(0u32),
            Gid::from(0u32),
        );

    let result: Result<(), FsError> = with_async_drop!(device, {
        let root = device.rootdir().await?;
        with_async_drop!(root, {
            assert_eq!(names(&root.entries().await?), vec!["a.txt"]);
            let error = root.lookup_child(component("key")).await.unwrap_err();
            assert_eq!(error.system_error_code(), libc::ENOENT);
            Ok(())
        })
    });
    result.unwrap();
}

#[tokio::test]
async fn symlinks_are_passed_through() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), b"hello").unwrap();
    std::os::unix::fs::symlink("a.txt", tmp.path().join("link")).unwrap();

    let device = device(tmp.path());
    let result: Result<(), FsError> = with_async_drop!(device, {
        let root = device.rootdir().await?;
        with_async_drop!(root, {
            let node = root.lookup_child(component("link")).await?;
            assert_eq!(
                node.getattr().await?.mode.node_kind(),
                cryfs_rustfs::NodeKind::Symlink
            );
            let link = node.as_symlink().await?;
            with_async_drop!(link, {
                assert_eq!(link.target().await?, "a.txt");
                Ok::<(), FsError>(())
            })?;
            node.async_drop().await?;
            Ok(())
        })
    });
    result.unwrap();
}

#[tokio::test]
async fn backing_attributes_are_preserved() {
    use std::os::unix::fs::MetadataExt;

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, b"hello").unwrap();
    let metadata = std::fs::metadata(&path).unwrap();

    let device = device(tmp.path());
    let result: Result<(), FsError> = with_async_drop!(device, {
        let root = device.rootdir().await?;
        with_async_drop!(root, {
            let node = root.lookup_child(component("a.txt")).await?;
            let attrs = node.getattr().await?;
            assert_eq!(u32::from(attrs.mode), metadata.mode());
            assert_eq!(u32::from(attrs.uid), metadata.uid());
            assert_eq!(u32::from(attrs.gid), metadata.gid());
            assert_eq!(attrs.num_bytes, NumBytes::from(metadata.len()));
            node.async_drop().await?;
            Ok(())
        })
    });
    result.unwrap();
}
