


use std::{
    path::PathBuf,
    sync::Arc,
};

use clap::Parser;

// use fuse_backend_rs::{
//     api::server::Server,
//     transport::{
//         fusedev::{FuseChannel, FuseSession},
//         Writer,
//     },
// };


use fuse_backend_rs::{
    api::server::Server,
    transport::{FuseChannel, FuseSession, Writer},
};

use rust_hdmaster::fuse::{
    BackingStore,
    FillerGenerator,
    HdFileSystem,
    AlwaysExposePolicy,
};

#[derive(Debug, Parser)]
#[command(name = "fuse")]
#[command(about = "HDMaster FUSE filesystem")]
struct Args {
    #[arg(long)]
    base: PathBuf,
    #[arg(long)]
    mount: PathBuf,
}

struct FuseServer {
    server: Arc<Server<Arc<HdFileSystem<FillerGenerator, AlwaysExposePolicy>>>>,
    channel: FuseChannel,
}

impl FuseServer {
    fn run(&mut self) -> std::io::Result<()> {
        loop {
            let request = self
                .channel
                .get_request()
                .map_err(|_| {
                    std::io::Error::from_raw_os_error(libc::EINVAL)
                })?;

            let Some((reader, writer)) = request else {
                break;
            };

            match self.server.handle_message(
                reader,
                Writer::FuseDev(writer),
                None,
                None,
            ) {
                Ok(_) => {}

                Err(fuse_backend_rs::Error::EncodeMessage(err))
                    if err.raw_os_error() == Some(libc::EBADF) =>
                {
                    break;
                }

                Err(err) => {
                    eprintln!("FUSE request failed: {err:?}");
                }
            }
        }

        Ok(())
    }
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    if !args.mount.exists() {
        std::fs::create_dir_all(&args.mount)?;
    }

    let fsname = format!("hdmaster:{}", args.base.display());

    let filesystem = Arc::new(
        HdFileSystem::new(
            BackingStore::new(args.base),
            FillerGenerator,
            AlwaysExposePolicy,
        )
    );

    let server = Arc::new(
        Server::new(filesystem)
    );

    let mut session = FuseSession::new_with_autounmount(
        &args.mount,
        &fsname,
        "",
        false,
        true,
    )?;
    session.set_allow_other(false);
    session.mount()?;

    let channel = session.new_channel()?;

    let mut fuse_server = FuseServer {
        server,
        channel,
    };

    println!(
        "hdmaster FUSE mounted at {}",
        args.mount.display()
    );

    fuse_server.run()?;

    session.umount()?;

    Ok(())
}


