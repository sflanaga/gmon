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
    /// Sampling interval (e.g. 500ms, 1s, 2s). Default: 1s.
    #[arg(short = 'I', long, default_value = "1s")]
    pub interval: String,
    /// GUI refresh interval (e.g. 250ms, 1s). Clamped to daemon interval minimum. Default: 250ms.
    #[arg(short = 'R', long, default_value = "250ms")]
    pub refresh: String,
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
    /// GPU sampling interval (e.g. 1s, 500ms). 0 = disable GPU monitoring entirely. Default: 1s.
    #[arg(long, default_value = "1s")]
    pub gpu_interval: String,
    #[arg(short, long, action = clap::ArgAction::HelpShort)]
    pub help: Option<bool>,
}

/// Parse a human time string into milliseconds.
/// Supports: plain integer (treated as ms), "500ms", "1s", "2m", "1h".
/// Returns `default` on empty input or parse failure.
pub fn parse_duration_ms(s: &str, default: u64) -> u64 {
    let s = s.trim();
    if s.is_empty() {
        return default;
    }
    // Two-char suffix: ms
    if let Some(num) = s.strip_suffix("ms") {
        return num.trim().parse::<f64>()
            .map(|v| v as u64)
            .unwrap_or_else(|_| {
                eprintln!("Warning: invalid duration '{}', using default {}ms", s, default);
                default
            });
    }
    // Single-char suffix: s / m / h
    if s.ends_with(|c: char| c.is_ascii_alphabetic()) {
        let (num_part, suffix) = s.split_at(s.len() - 1);
        let value: f64 = match num_part.trim().parse() {
            Ok(v) => v,
            Err(_) => {
                eprintln!("Warning: invalid duration '{}', using default {}ms", s, default);
                return default;
            }
        };
        return match suffix.to_lowercase().as_str() {
            "s" => (value * 1_000.0) as u64,
            "m" => (value * 60_000.0) as u64,
            "h" => (value * 3_600_000.0) as u64,
            other => {
                eprintln!("Warning: unknown duration suffix '{}', using default {}ms", other, default);
                default
            }
        };
    }
    // Plain number → milliseconds
    s.parse::<f64>()
        .map(|v| v as u64)
        .unwrap_or_else(|_| {
            eprintln!("Warning: invalid duration '{}', using default {}ms", s, default);
            default
        })
}

impl Cli {
    /// Sampling interval in milliseconds (minimum 1).
    pub fn interval_ms(&self) -> u64 {
        parse_duration_ms(&self.interval, 1000).max(1)
    }

    /// GUI refresh interval in milliseconds (minimum 1).
    pub fn refresh_ms(&self) -> u64 {
        parse_duration_ms(&self.refresh, 250).max(1)
    }

    /// GPU sampling interval in milliseconds. 0 means disabled.
    pub fn gpu_interval_ms(&self) -> u64 {
        parse_duration_ms(&self.gpu_interval, 1000)
    }

    /// Resolve the history string into a sample count.
    /// Supports plain numbers (sample count) or time suffixes: ms, s, m, h.
    pub fn history_samples(&self) -> usize {
        let s = self.history.trim();
        if s.is_empty() {
            return 1200;
        }
        let interval_ms = self.interval_ms() as f64;
        // Two-char suffix: ms
        if let Some(num) = s.strip_suffix("ms") {
            let ms: f64 = match num.trim().parse() {
                Ok(v) => v,
                Err(_) => {
                    eprintln!("Warning: invalid history value '{}', using default 1200", s);
                    return 1200;
                }
            };
            return ((ms / interval_ms).ceil() as usize).max(10);
        }
        // Single-char suffix or plain number
        let (num_part, suffix) = if s.ends_with(|c: char| c.is_ascii_alphabetic()) {
            s.split_at(s.len() - 1)
        } else {
            (s, "")
        };
        let value: f64 = match num_part.trim().parse() {
            Ok(v) => v,
            Err(_) => {
                eprintln!("Warning: invalid history value '{}', using default 1200", s);
                return 1200;
            }
        };
        let samples = match suffix.to_lowercase().as_str() {
            "s" => (value * 1_000.0 / interval_ms).ceil() as usize,
            "m" => (value * 60_000.0 / interval_ms).ceil() as usize,
            "h" => (value * 3_600_000.0 / interval_ms).ceil() as usize,
            "" => value as usize,
            other => {
                eprintln!("Warning: unknown history suffix '{}', treating as sample count", other);
                value as usize
            }
        };
        samples.max(10)
    }
}
