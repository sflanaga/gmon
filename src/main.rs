mod cli;
mod gui;
mod metrics;
mod render;

use clap::Parser;

pub fn main() -> iced::Result {
    env_logger::init();
    let args = cli::Cli::parse();
    if args.list {
        metrics::list_system_sources();
        return Ok(());
    }
    gui::run(args)
}
