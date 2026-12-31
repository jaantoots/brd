mod adf;
mod cli;
mod creds;
mod events;
mod herdr;
mod judge;
mod links;
mod ops;
mod review;
mod server;
mod sources;
mod store;
mod sync;

use clap::Parser;

fn main() {
    if let Err(e) = cli::run(cli::Cli::parse()) {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}
