//! Generate section 1 manuals at packaging time without adding a runtime dependency.
#[path = "../src/cli.rs"]
mod cli;

use clap::CommandFactory;
use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    let output = env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("expected a destination directory"))?;
    fs::create_dir_all(&output)?;
    clap_mangen::generate_to(cli::Cli::command(), output)
}
