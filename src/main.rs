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
use std::fs;

const HISTORY_SIZE: usize = 60;
const UPDATE_RATE_MS: u64 = 1000;
const PADDING: f32 = 30.0;
const LEFT_AXIS_WIDTH: f32 = 50.0;
// Increased to fit two columns of throughput labels on the right
const RIGHT_AXIS_WIDTH: f32 = 160.0; 
const BOTTOM_LEGEND_HEIGHT: f32 = 60.0;

#[derive(Parser, Debug, Clone, Default)]
pub struct Cli {
    #[arg(short, long)]
    pub list: bool,
    #[arg(short, long)]
    pub net_source: Option<String>,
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
        ..Settings::default()
    })
}

fn list_system_sources() {
    println!("--- Available Network Interfaces ---");
    let networks = Networks::new_with_refreshed_list();
    for (name, _) in &networks { println!("  > {}", name); }

    println!("\n--- Available Disks (IO) ---");
    let disks = Disks::new_with_refreshed_list();
    for disk in &disks {
        println!("  > Device: {:?} | Mount: {:?}", disk.name(), disk.mount_point());
    }
}

fn get_disk_io_bytes(target: &Option<String>) -> u64 {
    if let Ok(content) = fs::read_to_string("/proc/diskstats") {
        for line in content.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() > 10 {
                let dev_name = parts[2];
                let is_match = target.as_ref().map_or(true, |t| t.contains(dev_name) || dev_name.contains(t));
                
                if is_match {
                    let read_sectors: u64 = parts[5].parse().unwrap_or(0);
                    let write_sectors: u64 = parts[9].parse().unwrap_or(0);
                    return (read_sectors + write_sectors) * 512;
                }
            }
        }
    }
    0
}

fn format_throughput(bytes: f32) -> String {
    let kb = 1024.0;
    let mb = kb * 1024.0;
    if bytes >= mb { format!("{:.1}MB/s", bytes / mb) }
    else if bytes >= kb { format!("{:.1}KB/s", bytes / kb) }
    else { format!("{:.0}B/s", bytes) }
}

struct SystemMonitor {
    sys: System,
    networks: Networks,
    flags: Cli,
    cpu_history: VecDeque<f32>,
    mem_history: VecDeque<f32>,
    net_history: VecDeque<f32>,
    io_history: VecDeque<f32>,
    last_net_total: u64,
    last_io_total: u64,
    current_net_rate: f32,
    current_io_rate: f32,
    graph_cache: Cache,
}

#[derive(Debug, Clone)]
enum Message { Tick }

impl Application for SystemMonitor {
    type Executor = executor::Default;
    type Message = Message;
    type Theme = Theme;
    type Flags = Cli;

    fn new(flags: Cli) -> (Self, Command<Message>) {
        let mut zeroes = VecDeque::new();
        for _ in 0..HISTORY_SIZE { zeroes.push_back(0.0); }
        (
            SystemMonitor {
                sys: System::new_all(),
                networks: Networks::new_with_refreshed_list(),
                flags,
                cpu_history: zeroes.clone(),
                mem_history: zeroes.clone(),
                net_history: zeroes.clone(),
                io_history: zeroes.clone(),
                last_net_total: 0,
                last_io_total: 0,
                current_net_rate: 0.0,
                current_io_rate: 0.0,
                graph_cache: Cache::default(),
            },
            Command::none(),
        )
    }

    fn title(&self) -> String { "Rust System Monitor".into() }

    fn update(&mut self, message: Message) -> Command<Message> {
        match message {
            Message::Tick => {
                self.sys.refresh_cpu();
                self.sys.refresh_memory();
                self.networks.refresh();

                Self::push_history(&mut self.cpu_history, self.sys.global_cpu_info().cpu_usage());
                Self::push_history(&mut self.mem_history, (self.sys.used_memory() as f32 / self.sys.total_memory() as f32) * 100.0);

                let net_total: u64 = self.networks.iter()
                    .filter(|(name, _)| self.flags.net_source.as_ref().map_or(true, |s| *name == s))
                    .map(|(_, d)| d.received() + d.transmitted()).sum();
                self.current_net_rate = net_total.saturating_sub(self.last_net_total) as f32;
                Self::push_history(&mut self.net_history, self.current_net_rate);
                self.last_net_total = net_total;

                let io_total = get_disk_io_bytes(&self.flags.io_source);
                if self.last_io_total > 0 {
                    self.current_io_rate = io_total.saturating_sub(self.last_io_total) as f32;
                }
                Self::push_history(&mut self.io_history, self.current_io_rate);
                self.last_io_total = io_total;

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
            io_rate: self.current_io_rate,
            flags: self.flags.clone(),
        })
        .width(Length::Fill).height(Length::Fill).into()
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
    io_rate: f32,
    flags: Cli,
}

impl<'a> canvas::Program<Message> for GraphProgram<'a> {
    type State = ();

    fn draw(&self, _st: &Self::State, renderer: &iced::Renderer, _th: &Theme, bounds: Rectangle, _cu: Cursor) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        frame.fill(&Path::rectangle(Point::ORIGIN, frame.size()), Color::from_rgb8(30, 30, 46));

        let graph_rect = Rectangle {
            x: PADDING + LEFT_AXIS_WIDTH,
            y: PADDING,
            width: bounds.width - (PADDING * 2.0) - LEFT_AXIS_WIDTH - RIGHT_AXIS_WIDTH,
            height: bounds.height - (PADDING * 2.0) - BOTTOM_LEGEND_HEIGHT,
        };

        // Standardized Colors
        let cpu_color = Color::from_rgb8(255, 99, 71);    // Red-ish
        let mem_color = Color::from_rgb8(60, 179, 113);   // Green
        let net_color = Color::from_rgb8(100, 149, 237);  // Blue
        let io_color = Color::from_rgb8(255, 215, 0);     // Gold

        // --- DRAW SCALES ---

        // 1. Left Axis: Percentage (White)
        for i in 0..=4 {
            let y = graph_rect.y + (graph_rect.height * (1.0 - i as f32 / 4.0));
            frame.fill_text(Text {
                content: format!("{}%", i * 25),
                position: Point::new(PADDING, y - 7.0),
                color: Color::WHITE, size: 12.0.into(), ..Text::default()
            });
        }

        // 2. Right Axis A: Network Throughput (Blue)
        let max_net = self.net.iter().cloned().fold(1024.0, f32::max);
        for i in 0..=4 {
            let y = graph_rect.y + (graph_rect.height * (1.0 - i as f32 / 4.0));
            let val = max_net * (i as f32 / 4.0);
            frame.fill_text(Text {
                content: format_throughput(val),
                position: Point::new(graph_rect.x + graph_rect.width + 10.0, y - 7.0),
                color: net_color, size: 10.0.into(), ..Text::default()
            });
        }

        // 3. Right Axis B: IO Throughput (Gold)
        let max_io = self.io.iter().cloned().fold(1024.0, f32::max);
        for i in 0..=4 {
            let y = graph_rect.y + (graph_rect.height * (1.0 - i as f32 / 4.0));
            let val = max_io * (i as f32 / 4.0);
            frame.fill_text(Text {
                content: format_throughput(val),
                position: Point::new(graph_rect.x + graph_rect.width + 85.0, y - 7.0),
                color: io_color, size: 10.0.into(), ..Text::default()
            });
        }

        // --- DRAW LINES ---
        let mut draw_line = |data: &VecDeque<f32>, color: Color, max_v: f32| {
            if graph_rect.width <= 0.0 || graph_rect.height <= 0.0 { return; }
            let step = graph_rect.width / (HISTORY_SIZE as f32 - 1.0);
            let mut builder = Builder::new();
            for (i, &val) in data.iter().enumerate() {
                let x = graph_rect.x + (i as f32 * step);
                let y = graph_rect.y + graph_rect.height - ((val / max_v).min(1.0) * graph_rect.height);
                if i == 0 { builder.move_to(Point::new(x, y)); } else { builder.line_to(Point::new(x, y)); }
            }
            frame.stroke(&builder.build(), Stroke::default().with_color(color).with_width(2.0));
        };

        draw_line(self.cpu, cpu_color, 100.0);
        draw_line(self.mem, mem_color, 100.0);
        draw_line(self.net, net_color, max_net);
        draw_line(self.io, io_color, max_io);

        // --- LEGEND ---
        let legend_y = graph_rect.y + graph_rect.height + 30.0;
        let mut draw_item = |label: &str, color: Color, x: f32| {
            frame.fill(&Path::rectangle(Point::new(x, legend_y), Size::new(12.0, 12.0)), color);
            frame.fill_text(Text {
                content: label.to_string(),
                position: Point::new(x + 18.0, legend_y - 2.0),
                color: Color::WHITE, size: 13.0.into(), ..Text::default()
            });
        };

        let net_name = self.flags.net_source.clone().unwrap_or_else(|| "Net".into());
        let io_name = self.flags.io_source.clone().unwrap_or_else(|| "IO".into());

        draw_item(&format!("CPU: {:.0}%", self.cpu.back().unwrap_or(&0.0)), cpu_color, graph_rect.x);
        draw_item(&format!("Mem: {:.0}%", self.mem.back().unwrap_or(&0.0)), mem_color, graph_rect.x + 110.0);
        draw_item(&format!("{}: {}", net_name, format_throughput(self.net_rate)), net_color, graph_rect.x + 220.0);
        draw_item(&format!("{}: {}", io_name, format_throughput(self.io_rate)), io_color, graph_rect.x + 380.0);

        vec![frame.into_geometry()]
    }
}
