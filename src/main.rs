use iced::widget::canvas::{self, Cache, Canvas, Geometry, Path, Stroke, Text};
use iced::widget::canvas::path::Builder;
use iced::mouse::Cursor;
use iced::{
    executor, Application, Color, Command, Element, Length, Point, Rectangle, Settings,
    Size, Subscription, Theme, time,
};
use std::collections::VecDeque;
use std::time::Duration;
use sysinfo::{System, Networks, Disks}; 
use clap::Parser;

const HISTORY_SIZE: usize = 60;
const UPDATE_RATE_MS: u64 = 1000;
const LEFT_PADDING: f32 = 65.0; // Increased to fit "100 KB/s" labels if needed

// --- CLI Definitions ---
#[derive(Parser, Debug, Clone, Default)] // Added Default here to fix the compilation error
#[command(author, version, about = "System Monitor with GUI and CLI filters")]
pub struct Cli {
    /// List available Network and Disk sources
    #[arg(short, long)]
    pub list: bool,

    /// Filter Network source by name (e.g., eth0, wlan0)
    #[arg(short, long)]
    pub net_source: Option<String>,

    /// Filter Disk/IO source by name (mount point or device)
    #[arg(short, long)]
    pub io_source: Option<String>,
}

pub fn main() -> iced::Result {
    let args = Cli::parse();

    if args.list {
        list_system_sources();
        return Ok(());
    }

    SystemMonitor::run(Settings {
        antialiasing: true,
        flags: args, 
        ..Settings::default() // Now works because Cli implements Default
    })
}

fn list_system_sources() {
    println!("--- Available Network Interfaces ---");
    let networks = Networks::new_with_refreshed_list();
    for (name, _) in &networks {
        println!("  > {}", name);
    }

    println!("\n--- Available Disks (IO) ---");
    let disks = Disks::new_with_refreshed_list();
    for disk in &disks {
        println!("  > Name: {:?} | Mount: {:?}", disk.name(), disk.mount_point());
    }
}

// --- Helper for Human Readable Units ---
fn format_throughput(bytes: f32) -> String {
    let kb = 1024.0;
    let mb = kb * 1024.0;
    let gb = mb * 1024.0;

    if bytes >= gb { format!("{:.1} GB/s", bytes / gb) }
    else if bytes >= mb { format!("{:.1} MB/s", bytes / mb) }
    else if bytes >= kb { format!("{:.1} KB/s", bytes / kb) }
    else { format!("{:.0} B/s", bytes) }
}

struct SystemMonitor {
    sys: System,
    networks: Networks,
    flags: Cli,
    cpu_history: VecDeque<f32>,
    mem_history: VecDeque<f32>,
    net_history: VecDeque<f32>,
    io_history: VecDeque<f32>, // Renamed from disk for clarity
    last_net_bytes: u64,
    current_net_rate: f32,
    current_io_rate: f32,
    graph_cache: Cache,
}

#[derive(Debug, Clone)]
enum Message {
    Tick,
}

impl Application for SystemMonitor {
    type Executor = executor::Default;
    type Message = Message;
    type Theme = Theme;
    type Flags = Cli;

    fn new(flags: Cli) -> (Self, Command<Message>) {
        let mut sys = System::new_all();
        sys.refresh_all();
        let mut networks = Networks::new_with_refreshed_list();
        let _ = networks.refresh_list();

        let mut zeroes = VecDeque::new();
        for _ in 0..HISTORY_SIZE { zeroes.push_back(0.0); }

        (
            SystemMonitor {
                sys,
                networks,
                flags,
                cpu_history: zeroes.clone(),
                mem_history: zeroes.clone(),
                net_history: zeroes.clone(),
                io_history: zeroes.clone(),
                last_net_bytes: 0,
                current_net_rate: 0.0,
                current_io_rate: 0.0,
                graph_cache: Cache::default(),
            },
            Command::none(),
        )
    }

    fn title(&self) -> String { String::from("Rust System Monitor") }

    fn update(&mut self, message: Message) -> Command<Message> {
        match message {
            Message::Tick => {
                self.sys.refresh_cpu();
                self.sys.refresh_memory();
                self.networks.refresh();
                
                // CPU & Mem
                Self::push_history(&mut self.cpu_history, self.sys.global_cpu_info().cpu_usage());
                let mem_pct = (self.sys.used_memory() as f32 / self.sys.total_memory() as f32) * 100.0;
                Self::push_history(&mut self.mem_history, mem_pct);

                // Network Logic (Bytes/Sec)
                let current_total_net: u64 = self.networks.iter()
                    .filter(|(name, _)| self.flags.net_source.as_ref().map_or(true, |s| *name == s))
                    .map(|(_, data)| data.received() + data.transmitted())
                    .sum();

                let net_diff = current_total_net.saturating_sub(self.last_net_bytes);
                self.current_net_rate = net_diff as f32;
                Self::push_history(&mut self.net_history, self.current_net_rate);
                self.last_net_bytes = current_total_net;

                // IO Proxy Logic
                // Note: sysinfo 0.30 doesn't provide global IO per second easily.
                // We are using Swap usage as a visual proxy or placeholder for now.
                let swap_pct = (self.sys.used_swap() as f32 / self.sys.total_swap() as f32) * 100.0;
                Self::push_history(&mut self.io_history, swap_pct);

                self.graph_cache.clear();
            }
        }
        Command::none()
    }

    fn view(&self) -> Element<Message> {
        Canvas::new(GraphProgram {
            cpu: &self.cpu_history,
            mem: &self.mem_history,
            net: &self.net_history,
            io: &self.io_history,
            net_rate: self.current_net_rate,
            net_label: self.flags.net_source.clone().unwrap_or_else(|| "All Net".into()),
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    fn subscription(&self) -> Subscription<Message> {
        time::every(Duration::from_millis(UPDATE_RATE_MS)).map(|_| Message::Tick)
    }
}

impl SystemMonitor {
    fn push_history(buffer: &mut VecDeque<f32>, value: f32) {
        buffer.push_back(value);
        if buffer.len() > HISTORY_SIZE { buffer.pop_front(); }
    }
}

struct GraphProgram<'a> {
    cpu: &'a VecDeque<f32>,
    mem: &'a VecDeque<f32>,
    net: &'a VecDeque<f32>,
    io: &'a VecDeque<f32>,
    net_rate: f32,
    net_label: String,
}

impl<'a> canvas::Program<Message> for GraphProgram<'a> {
    type State = ();

    fn draw(&self, _st: &Self::State, renderer: &iced::Renderer, _th: &Theme, bounds: Rectangle, _cu: Cursor) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        frame.fill(&Path::rectangle(Point::ORIGIN, frame.size()), Color::from_rgb8(30, 30, 46));

        let graph_width = bounds.width - LEFT_PADDING - 20.0;
        let graph_height = bounds.height - 80.0;

        let cpu_color = Color::from_rgb8(255, 99, 71);   
        let mem_color = Color::from_rgb8(60, 179, 113);  
        let net_color = Color::from_rgb8(100, 149, 237); 
        let io_color = Color::from_rgb8(255, 215, 0);  

        // --- DRAW Y-AXIS (0-100%) ---
        let num_ticks = (graph_height / 50.0).clamp(4.0, 10.0) as usize;
        for i in 0..num_ticks {
            let ratio = i as f32 / (num_ticks - 1) as f32;
            let y = graph_height - (ratio * graph_height);
            frame.fill_text(Text {
                content: format!("{:.0}%", ratio * 100.0),
                position: Point::new(10.0, y - 7.0),
                color: Color::WHITE,
                size: 12.0.into(),
                ..Text::default()
            });
        }

        // --- DATA LINES ---
        let net_max = self.net.iter().cloned().fold(1.0, f32::max);
        let mut draw_line = |data: &VecDeque<f32>, color: Color, max_v: f32| {
            let step = graph_width / (HISTORY_SIZE as f32);
            let mut builder = Builder::new();
            for (i, &val) in data.iter().enumerate() {
                let x = LEFT_PADDING + (i as f32 * step);
                let y = graph_height - ((val / max_v).min(1.0) * graph_height);
                if i == 0 { builder.move_to(Point::new(x, y)); } 
                else { builder.line_to(Point::new(x, y)); }
            }
            frame.stroke(&builder.build(), Stroke::default().with_color(color).with_width(2.0));
        };

        draw_line(self.cpu, cpu_color, 100.0);
        draw_line(self.mem, mem_color, 100.0);
        draw_line(self.io, io_color, 100.0);
        draw_line(self.net, net_color, net_max);

        // --- LEGEND ---
        let legend_y = bounds.height - 35.0;
        let net_text = format!("{}: {}", self.net_label, format_throughput(self.net_rate));

        let mut draw_item = |label: &str, color: Color, x: f32| {
            frame.fill(&Path::rectangle(Point::new(x, legend_y), Size::new(12.0, 12.0)), color);
            frame.fill_text(Text {
                content: label.to_string(),
                position: Point::new(x + 18.0, legend_y - 2.0),
                color: Color::WHITE,
                size: 14.0.into(),
                ..Text::default()
            });
        };

        draw_item("CPU", cpu_color, LEFT_PADDING);
        draw_item("Mem", mem_color, LEFT_PADDING + 80.0);
        draw_item("Swap/IO", io_color, LEFT_PADDING + 160.0);
        draw_item(&net_text, net_color, LEFT_PADDING + 280.0);

        vec![frame.into_geometry()]
    }
}
