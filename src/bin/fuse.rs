use clap::Parser;
use rust_hdmaster::fuse::{run_fuse, FuseArgs};

#[derive(Debug, Parser)]
#[command(name = "hdmaster-fuse")]
#[command(about = "Mount a plain directory or a CryFS vault with HDMaster virtual files")]
struct Cli {
    #[command(flatten)]
    fuse: FuseArgs,
}

fn main() -> anyhow::Result<()> {
    run_fuse(Cli::parse().fuse)
}
