//! Command-line selection of the backing store and the mount lifecycle.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use clap::{Args, ValueEnum};
use cryfs_rustfs::object_based_api::{RustfsBackend, RustfsFuserBackend};

use crate::fuse::backing::{mount_cryfs, BackingStore, CryfsVault, PlainDevice};
use crate::fuse::generator::FillerGenerator;
use crate::fuse::mount_config;
use crate::fuse::overlay::HdMasterDevice;
use crate::fuse::policy::AlwaysExposePolicy;

#[derive(Args, Debug, Clone)]
pub struct FuseArgs {
    /// Backing store to expose below the mountpoint.
    #[arg(long, value_enum, default_value_t = BackingArg::Plain)]
    pub backing: BackingArg,

    /// Directory to read: a plain directory, or a CryFS vault directory.
    #[arg(long)]
    pub source: PathBuf,

    /// Directory to mount at.
    ///
    /// With `--backing plain` this may be the source directory itself. The
    /// backing is read through a descriptor opened before the mount, so the
    /// mount does not recurse into itself.
    #[arg(long)]
    pub mountpoint: PathBuf,

    /// Directory for CryFS local state (integrity data and client id).
    ///
    /// Defaults to $CRYFS_LOCAL_STATE_DIR, else $XDG_DATA_HOME/cryfs, else
    /// ~/.local/share/cryfs. Use the same directory as the `cryfs` CLI so the
    /// integrity data matches.
    #[arg(long, value_name = "DIR")]
    pub cryfs_state_dir: Option<PathBuf>,
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackingArg {
    /// An ordinary, unencrypted directory.
    Plain,
    /// A CryFS encrypted vault.
    Cryfs,
}

pub fn run_fuse(args: FuseArgs) -> Result<()> {
    validate(&args)?;

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .thread_name("hdmaster-fuse")
        .enable_all()
        .build()
        .context("Failed to start the async runtime")?;
    let handle = runtime.handle().clone();

    match args.backing {
        BackingArg::Plain => runtime.block_on(mount_plain(&args, handle)),
        BackingArg::Cryfs => {
            let vault = CryfsVault {
                vaultdir: args.source.clone(),
                local_state_dir: local_state_dir(&args)?,
            };
            runtime
                .block_on(mount_cryfs(
                    vault,
                    &args.mountpoint,
                    handle,
                    FillerGenerator,
                    AlwaysExposePolicy,
                ))
                .map_err(fuse_device_hint)
        }
    }
}

async fn mount_plain(args: &FuseArgs, runtime: tokio::runtime::Handle) -> Result<()> {
    let store = Arc::new(BackingStore::new(&args.source)?);

    let mounted = RustfsFuserBackend::mount(
        move |uid, gid| {
            HdMasterDevice::new(
                PlainDevice::new(Arc::clone(&store)),
                FillerGenerator,
                AlwaysExposePolicy,
                uid,
                gid,
            )
        },
        &args.mountpoint,
        runtime,
        None,
        &mount_config(&args.source),
        || {},
    )
    .await
    .context("Failed to mount the plain backing");

    mounted.map_err(fuse_device_hint)
}

/// Explains the usual cause of a mount failure when the FUSE device is absent,
/// which otherwise surfaces only as a bare "No such file or directory".
fn fuse_device_hint(err: anyhow::Error) -> anyhow::Error {
    if Path::new("/dev/fuse").exists() {
        err
    } else {
        err.context(
            "/dev/fuse is missing: load the fuse kernel module, or give the container access to the FUSE device",
        )
    }
}

fn validate(args: &FuseArgs) -> Result<()> {
    let source = args
        .source
        .canonicalize()
        .with_context(|| format!("Cannot access source {}", args.source.display()))?;
    let mountpoint = args
        .mountpoint
        .canonicalize()
        .with_context(|| format!("Cannot access mountpoint {}", args.mountpoint.display()))?;

    if !source.is_dir() {
        bail!("Source {} is not a directory", source.display());
    }
    if !mountpoint.is_dir() {
        bail!("Mountpoint {} is not a directory", mountpoint.display());
    }
    // Mounting a directory onto itself is supported for the plain backing:
    // `BackingStore` opens the directory before the mount and resolves every
    // operation relative to that descriptor, so the mount never sees itself.
    let self_mount = source == mountpoint;

    if !self_mount && source.starts_with(&mountpoint) {
        bail!(
            "Mountpoint {} contains the source {}; mounting there would hide the source",
            mountpoint.display(),
            source.display()
        );
    }

    match args.backing {
        BackingArg::Plain => {}
        BackingArg::Cryfs => {
            let config = source.join("cryfs.config");
            if !config.is_file() {
                bail!(
                    "{} is not a CryFS vault: {} is missing",
                    source.display(),
                    config.display()
                );
            }
            if self_mount {
                // CryFS resolves the vault by path for every block access, so a
                // mount over the vault would read the decrypted view back as
                // ciphertext.
                bail!(
                    "A CryFS vault cannot be mounted onto itself ({}); use a different mountpoint",
                    source.display()
                );
            }
            if mountpoint.starts_with(&source) {
                // Same reason: any mountpoint inside the vault turns block
                // reads into reads of the decrypted view.
                bail!("Mountpoint must not be inside the CryFS vault");
            }
        }
    }

    Ok(())
}

fn local_state_dir(args: &FuseArgs) -> Result<PathBuf> {
    if let Some(dir) = &args.cryfs_state_dir {
        return Ok(dir.clone());
    }
    if let Some(dir) = std::env::var_os("CRYFS_LOCAL_STATE_DIR") {
        return Ok(PathBuf::from(dir));
    }
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME") {
        return Ok(Path::new(&dir).join("cryfs"));
    }
    let home = std::env::var_os("HOME")
        .context("Cannot determine the CryFS local state directory: HOME is not set")?;
    Ok(Path::new(&home).join(".local/share/cryfs"))
}
