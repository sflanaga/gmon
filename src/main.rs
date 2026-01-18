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
const RIGHT_AXIS_WIDTH: f32 = 180.0; 
const BOTTOM_LEGEND_HEIGHT: f32 = 100.0; // Increased to fit time axis + legend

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

fn get_disk_io_stats(target: &Option<String>) -> (u64, u64) {
    if let Ok(content) = fs::read_to_string("/proc/diskstats") {
        for line in content.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() > 10 {
                let dev_name = parts[2];
                let is_match = target.as_ref().map_or(true, |t| t.contains(dev_name) || dev_name.contains(t));
                if is_match {
                    let r_sectors: u64 = parts[5].parse().unwrap_or(0);
                    let w_sectors: u64 = parts[9].parse().unwrap_or(0);
                    return (r_sectors * 512, w_sectors * 512);
                }
            }
        }
    }
    (0, 0)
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
    net_down_hist: VecDeque<f32>,
    net_up_hist: VecDeque<f32>,
    io_read_hist: VecDeque<f32>,
    io_write_hist: VecDeque<f32>,
    last_net: (u64, u64),
    last_io: (u64, u64),
    current_rates: [f32; 4],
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
                net_down_hist: zeroes.clone(),
                net_up_hist: zeroes.clone(),
                io_read_hist: zeroes.clone(),
                io_write_hist: zeroes.clone(),
                last_net: (0, 0),
                last_io: (0, 0),
                current_rates: [0.0; 4],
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

                let (mut total_rx, mut total_tx) = (0, 0);
                for (name, d) in &self.networks {
                    if self.flags.net_source.as_ref().map_or(true, |s| name == s) {
                        total_rx += d.received();
                        total_tx += d.transmitted();
                    }
                }
                let rx_rate = total_rx.saturating_sub(self.last_net.0) as f32;
                let tx_rate = total_tx.saturating_sub(self.last_net.1) as f32;
                Self::push_history(&mut self.net_down_hist, rx_rate);
                Self::push_history(&mut self.net_up_hist, tx_rate);
                self.last_net = (total_rx, total_tx);
                self.current_rates[0] = rx_rate;
                self.current_rates[1] = tx_rate;

                let (r_bytes, w_bytes) = get_disk_io_stats(&self.flags.io_source);
                let r_rate = if self.last_io.0 > 0 { r_bytes.saturating_sub(self.last_io.0) as f32 } else { 0.0 };
                let w_rate = if self.last_io.1 > 0 { w_bytes.saturating_sub(self.last_io.1) as f32 } else { 0.0 };
                Self::push_history(&mut self.io_read_hist, r_rate);
                Self::push_history(&mut self.io_write_hist, w_rate);
                self.last_io = (r_bytes, w_bytes);
                self.current_rates[2] = r_rate;
                self.current_rates[3] = w_rate;

                self.graph_cache.clear();
            }
        }
        Command::none()
    }

    fn view(&self) -> Element<Message> {
        Canvas::new(GraphProgram {
            cpu: &self.cpu_history,
            mem: &self.mem_history,
            net_down: &self.net_down_hist,
            net_up: &self.net_up_hist,
            io_read: &self.io_read_hist,
            io_write: &self.io_write_hist,
            rates: self.current_rates,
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
    net_down: &'a VecDeque<f32>,
    net_up: &'a VecDeque<f32>,
    io_read: &'a VecDeque<f32>,
    io_write: &'a VecDeque<f32>,
    rates: [f32; 4],
    flags: Cli,
}

impl<'a> canvas::Program<Message> for GraphProgram<'a> {
    type State = ();

    fn draw(&self, _st: &Self::State, renderer: &iced::Renderer, _th: &Theme, bounds: Rectangle, _cu: Cursor) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        frame.fill(&Path::rectangle(Point::ORIGIN, frame.size()), Color::from_rgb8(15, 15, 20));

        let graph_rect = Rectangle {
            x: PADDING + LEFT_AXIS_WIDTH,
            y: PADDING,
            width: bounds.width - (PADDING * 2.0) - LEFT_AXIS_WIDTH - RIGHT_AXIS_WIDTH,
            height: bounds.height - (PADDING * 2.0) - BOTTOM_LEGEND_HEIGHT,
        };

        // --- DRAW TIME AXIS (X-AXIS) ---
        let num_ticks = 10;
        let tick_spacing = (HISTORY_SIZE as f32 / num_ticks as f32).ceil();
        let total_time_span = (HISTORY_SIZE as u64 * UPDATE_RATE_MS) / 1000;

        for i in 0..=num_ticks {
            let tick_index = i as f32 * tick_spacing;
            if tick_index > HISTORY_SIZE as f32 { break; }

            let x = graph_rect.x + (tick_index * (graph_rect.width / (HISTORY_SIZE as f32 - 1.0)));
            // Time relative to "Now" (0s)
            let seconds_ago = total_time_span - ((tick_index as u64 * UPDATE_RATE_MS) / 1000);
            
            // Draw tick mark
            let mut tick_path = Builder::new();
            tick_path.move_to(Point::new(x, graph_rect.y + graph_rect.height));
            tick_path.line_to(Point::new(x, graph_rect.y + graph_rect.height + 5.0));
            frame.stroke(&tick_path.build(), Stroke::default().with_color(Color::from_rgb(0.3, 0.3, 0.3)).with_width(1.0));

            // Draw time label
            frame.fill_text(Text {
                content: format!("-{}s", seconds_ago),
                position: Point::new(x - 10.0, graph_rect.y + graph_rect.height + 10.0),
                color: Color::from_rgb(0.6, 0.6, 0.6),
                size: 10.0.into(),
                ..Text::default()
            });
        }

        // Colors
        let cpu_col = Color::from_rgb8(255, 80, 80);
        let mem_col = Color::from_rgb8(80, 255, 80);
        let net_dn_col = Color::from_rgb8(0, 255, 255);
        let net_up_col = Color::from_rgb8(50, 100, 255);
        let io_rd_col = Color::from_rgb8(150, 255, 50);
        let io_wr_col = Color::from_rgb8(255, 180, 0);

        // --- DRAW SCALES (Y-AXES) ---
        for i in 0..=4 {
            let y = graph_rect.y + (graph_rect.height * (1.0 - i as f32 / 4.0));
            frame.fill_text(Text { content: format!("{}%", i * 25), position: Point::new(PADDING, y - 7.0), color: Color::WHITE, size: 12.0.into(), ..Text::default() });
        }

        let max_net = self.net_down.iter().chain(self.net_up.iter()).cloned().fold(1024.0, f32::max);
        for i in 0..=4 {
            let y = graph_rect.y + (graph_rect.height * (1.0 - i as f32 / 4.0));
            frame.fill_text(Text { content: format_throughput(max_net * (i as f32 / 4.0)), position: Point::new(graph_rect.x + graph_rect.width + 10.0, y - 7.0), color: net_dn_col, size: 10.0.into(), ..Text::default() });
        }

        let max_io = self.io_read.iter().chain(self.io_write.iter()).cloned().fold(1024.0, f32::max);
        for i in 0..=4 {
            let y = graph_rect.y + (graph_rect.height * (1.0 - i as f32 / 4.0));
            frame.fill_text(Text { content: format_throughput(max_io * (i as f32 / 4.0)), position: Point::new(graph_rect.x + graph_rect.width + 95.0, y - 7.0), color: io_wr_col, size: 10.0.into(), ..Text::default() });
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

        draw_line(self.cpu, cpu_col, 100.0);
        draw_line(self.mem, mem_col, 100.0);
        draw_line(self.net_down, net_dn_col, max_net);
        draw_line(self.net_up, net_up_col, max_net);
        draw_line(self.io_read, io_rd_col, max_io);
        draw_line(self.io_write, io_wr_col, max_io);

        // --- LEGEND ---
        let lx = graph_rect.x;
        let ly = graph_rect.y + graph_rect.height + 40.0; // Pushed down to clear time axis
        let mut draw_it = |label: &str, color: Color, x: f32, y: f32| {
            frame.fill(&Path::rectangle(Point::new(x, y), Size::new(10.0, 10.0)), color);
            frame.fill_text(Text { content: label.to_string(), position: Point::new(x + 15.0, y - 2.0), color: Color::WHITE, size: 12.0.into(), ..Text::default() });
        };

        draw_it(&format!("CPU: {:.1}%", self.cpu.back().unwrap()), cpu_col, lx, ly);
        draw_it(&format!("Mem: {:.1}%", self.mem.back().unwrap()), mem_col, lx + 120.0, ly);
        draw_it(&format!("Net DN: {}", format_throughput(self.rates[0])), net_dn_col, lx + 240.0, ly);
        draw_it(&format!("Net UP: {}", format_throughput(self.rates[1])), net_up_col, lx + 400.0, ly);
        draw_it(&format!("IO RD: {}", format_throughput(self.rates[2])), io_rd_col, lx + 240.0, ly + 25.0);
        draw_it(&format!("IO WR: {}", format_throughput(self.rates[3])), io_wr_col, lx + 400.0, ly + 25.0);

        vec![frame.into_geometry()]
    }
}
