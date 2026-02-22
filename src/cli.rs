use clap::{Parser, ValueEnum};

#[derive(Debug, Clone, Copy, PartialEq, Default, ValueEnum)]
pub enum TimeMode {
    /// Relative time offsets (e.g. -5.0s, -2m 30s)
    #[default]
    Rel,
    /// Absolute wall-clock time (e.g. 14:30.50, 09:30)
    Abs,
}

/// System Monitor
#[derive(Parser, Debug, Clone, Default)]
#[command(version, about, long_about = "\
System Monitor\n\n\
Keyboard Shortcuts:\n\
  Q             - Quit\n\
  S             - Toggle Grid/Stack View\n\
  A             - Toggle Animation (Pause/Resume)\n\
  F             - Toggle Fullscreen\n\
  I / ? / F1    - Toggle Info Overlay\n\
  R             - Toggle fit-all / 1:2 zoom\n\
  + / -         - Zoom In/Out (change visible history range)\n\
  Left / J      - Scroll History Backward\n\
  Right / K     - Scroll History Forward")]
pub struct Cli {
    #[arg(short = 'I', long, default_value_t = 1000)]
    pub interval: u64,
    /// History buffer size. Plain number = sample count.
    /// Append s/m/h for seconds/minutes/hours (computed from interval).
    /// Examples: 1200, 30s, 10m, 1h
    #[arg(short = 'H', long, default_value = "1200")]
    pub history: String,
    #[arg(short, long)]
    pub net_source: Option<String>,
    #[arg(short, long)]
    pub io_source: Option<String>,
    /// Time axis mode: rel(ative) or abs(olute)
    #[arg(short = 't', long, default_value = "rel", value_enum)]
    pub time_mode: TimeMode,
    #[arg(short, long)]
    pub list: bool,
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
