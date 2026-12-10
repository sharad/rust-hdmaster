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
            runtime.block_on(mount_cryfs(
                vault,
                &args.mountpoint,
                handle,
                FillerGenerator,
                AlwaysExposePolicy,
            ))
        }
    }
}

async fn mount_plain(args: &FuseArgs, runtime: tokio::runtime::Handle) -> Result<()> {
    let store = Arc::new(BackingStore::new(&args.source)?);

    RustfsFuserBackend::mount(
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
    .context("Failed to mount the plain backing")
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
    if source == mountpoint {
        bail!("Source and mountpoint must be different directories");
    }
    if source.starts_with(&mountpoint) {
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
            if mountpoint.starts_with(&source) {
                // CryFS resolves the vault by path on every block access, so a
                // mountpoint inside the vault would read the decrypted view as
                // ciphertext.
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
