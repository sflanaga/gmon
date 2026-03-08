use clap::{Parser, ValueEnum};

#[derive(Debug, Clone, Copy, PartialEq, Default, ValueEnum)]
pub enum TimeMode {
    /// Relative time offsets (e.g. -5.0s, -2m 30s)
    #[default]
    Rel,
    /// Absolute wall-clock time (e.g. 14:30.50, 09:30)
    Abs,
}

/// gmon
#[derive(Parser, Debug, Clone, Default)]
#[command(version, disable_help_flag = true, about = "\
gmon

Keyboard Shortcuts:
  Q             - Quit
  S             - Toggle Grid/Stack View
  T             - Toggle Time Mode (Abs/Rel)
  A             - Toggle Animation (Pause/Resume)
  F             - Toggle Fullscreen
  H / F1        - Toggle Info Overlay
  Z             - Toggle fit-populated / 1:2 zoom
  + / -         - Zoom In/Out (change visible history range)
  < / >         - Halve/Double GUI Refresh Rate
  Shift+Drag    - Select region to zoom into
  Shift+Wheel   - Zoom at cursor (fine control)
  Left / J      - Scroll History Backward
  Right / K     - Scroll History Forward
  1             - Toggle CPU / Memory
  2             - Toggle Disk IO (Read/Write)
  3             - Toggle Network (Down/Up)
  4             - Toggle GPU (Usage% / Memory) [if collected]
  5             - Toggle GPU Detail (Decoder%, Temp, Fan%, Power) [if collected]")]
pub struct Cli {
    #[arg(short = 'I', long, default_value_t = 1000)]
    pub interval: u64,
    /// GUI refresh interval in ms (default 250). Clamped to daemon interval minimum.
    #[arg(short = 'R', long, default_value_t = 250)]
    pub refresh: u64,
    /// History buffer size. Plain number = sample count. Append s/m/h (30s, 10m, 1h).
    #[arg(short = 'H', long, default_value = "1200")]
    pub history: String,
    #[arg(short, long)]
    pub net_source: Option<String>,
    #[arg(short, long)]
    pub io_source: Option<String>,
    /// Time axis mode: rel (relative) or abs (wall-clock time)
    #[arg(short = 't', long, default_value = "rel", value_enum)]
    pub time_mode: TimeMode,
    /// Run as a background collector daemon (headless).
    #[arg(long)]
    pub daemon: bool,
    /// Reset (kill) the existing daemon and start a new one with the provided arguments.
    #[arg(short = 'r', long)]
    pub reset_daemon: bool,
    /// List available network and disk sources, then exit.
    #[arg(short, long)]
    pub list: bool,
    /// Disable GPU monitoring in the daemon (reduces CPU overhead).
    #[arg(long)]
    pub no_gpu: bool,
    /// GPU I2C polling interval in ms for temperature/fan/power (default 1000, 0 = disabled).
    #[arg(long, default_value_t = 1000)]
    pub gpu_i2c_interval: u64,
    #[arg(short, long, action = clap::ArgAction::HelpShort)]
    pub help: Option<bool>,
}

impl Cli {
    /// Resolve the history string into a sample count.
    /// Supports plain numbers (sample count) or time suffixes: s, m, h.
    pub fn history_samples(&self) -> usize {
        let s = self.history.trim();
        if s.is_empty() {
            return 1200;
        }
        let (num_part, suffix) = if s.ends_with(|c: char| c.is_ascii_alphabetic()) {
            (&s[..s.len() - 1], &s[s.len() - 1..])
        } else {
            (s, "")
        };
        let value: f64 = match num_part.parse() {
            Ok(v) => v,
            Err(_) => {
                eprintln!("Warning: invalid history value '{}', using default 1200", s);
                return 1200;
            }
        };
        let interval_sec = self.interval as f64 / 1000.0;
        let samples = match suffix.to_lowercase().as_str() {
            "s" => (value / interval_sec).ceil() as usize,
            "m" => (value * 60.0 / interval_sec).ceil() as usize,
            "h" => (value * 3600.0 / interval_sec).ceil() as usize,
            "" => value as usize,
            other => {
                eprintln!("Warning: unknown time suffix '{}', treating as sample count", other);
                value as usize
            }
        };
        samples.max(10)
    }
}
