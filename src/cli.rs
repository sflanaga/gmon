use clap::Parser;

/// System Monitor
#[derive(Parser, Debug, Clone, Default)]
#[command(version, about, long_about = "\
System Monitor\n\n\
Keyboard Shortcuts:\n\
  Q             - Quit\n\
  S             - Toggle Grid/Stack View\n\
  A             - Toggle Animation (Pause/Resume)\n\
  F             - Toggle Fullscreen\n\
  + / -         - Zoom In/Out (change visible history range)\n\
  Left / J      - Scroll History Backward\n\
  Right / K     - Scroll History Forward")]
pub struct Cli {
    #[arg(short = 'I', long, default_value_t = 1000)]
    pub interval: u64,
    #[arg(short = 'H', long, default_value_t = 1200)]
    pub history: usize,
    #[arg(short, long)]
    pub net_source: Option<String>,
    #[arg(short, long)]
    pub io_source: Option<String>,
    #[arg(short, long)]
    pub list: bool,
}
