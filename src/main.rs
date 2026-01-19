use iced::widget::canvas::{self, Cache, Canvas, Geometry, Path, Stroke, Text};
use iced::widget::canvas::path::Builder;
use iced::mouse::Cursor;
use iced::{
    executor, Application, Color, Command, Element, Length, Point, Rectangle, Settings,
    Size, Subscription, Theme, time, event, keyboard, Event, window,
};
use std::collections::VecDeque;
use std::time::Duration;
use clap::Parser;
use std::fs;

const PADDING: f32 = 30.0;
const LEFT_AXIS_WIDTH: f32 = 50.0;
const RIGHT_AXIS_WIDTH: f32 = 140.0; 
const BOTTOM_LEGEND_HEIGHT: f32 = 140.0; 
const COLUMN_GAP: f32 = 100.0; 

#[derive(Parser, Debug, Clone, Default)]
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

pub fn main() -> iced::Result {
    env_logger::init();
    let args = Cli::parse();
    if args.list {
        list_system_sources();
        return Ok(());
    }
    SystemMonitor::run(Settings {
        antialiasing: false, 
        flags: args,
        window: window::Settings {
            level: window::Level::Normal,
            visible: true,
            resizable: true,
            decorations: true,
            transparent: false,
            ..window::Settings::default()
        },
        ..Settings::default()
    })
}

fn list_system_sources() {
    println!("--- Available Network Interfaces ---");
    // Parse /proc/net/dev manually
    if let Ok(content) = fs::read_to_string("/proc/net/dev") {
        for line in content.lines().skip(2) {
            if let Some((name, _)) = line.split_once(':') {
                println!("  > {}", name.trim());
            }
        }
    }

    println!("\n--- Available Disks (IO) ---");
    // Parse /proc/mounts manually
    if let Ok(content) = fs::read_to_string("/proc/mounts") {
        for line in content.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 && parts[0].starts_with("/dev/") {
                println!("  > Device: {} | Mount: {}", parts[0], parts[1]);
            }
        }
    }
}

// Minimal struct to store raw CPU counters
#[derive(Debug, Clone, Copy, Default)]
struct CpuRaw {
    user: u64,
    nice: u64,
    system: u64,
    idle: u64,
    iowait: u64,
    irq: u64,
    softirq: u64,
    steal: u64,
}

impl CpuRaw {
    fn total(&self) -> u64 {
        self.user + self.nice + self.system + self.idle + self.iowait 
        + self.irq + self.softirq + self.steal
    }

    fn work(&self) -> u64 {
        self.total() - self.idle - self.iowait
    }
}

struct SystemMonitor {
    last_cpu: CpuRaw,
    flags: Cli,
    cpu_hist: VecDeque<f32>,
    mem_hist: VecDeque<f32>,
    net_down_hist: VecDeque<f32>,
    net_up_hist: VecDeque<f32>,
    io_read_hist: VecDeque<f32>,
    io_write_hist: VecDeque<f32>,
    last_net: (u64, u64),
    last_io: (u64, u64),
    current_rates: [f32; 4],
    visible_len: usize,
    scroll_offset: usize,
    is_grid_view: bool,
    is_fullscreen: bool,
    graph_cache: Cache,
}

#[derive(Debug, Clone)]
enum Message {
    Tick,
    EventOccurred(Event),
}

impl Application for SystemMonitor {
    type Executor = executor::Default;
    type Message = Message;
    type Theme = Theme;
    type Flags = Cli;

    fn new(flags: Cli) -> (Self, Command<Message>) {
        let mut zeroes = VecDeque::new();
        for _ in 0..flags.history { zeroes.push_back(0.0); }
        
        // Initial read to prevent first-tick spike
        let initial_cpu = read_proc_stat();

        (
            SystemMonitor {
                last_cpu: initial_cpu,
                visible_len: 60,
                scroll_offset: 0,
                is_grid_view: false,
                is_fullscreen: false,
                flags,
                cpu_hist: zeroes.clone(),
                mem_hist: zeroes.clone(),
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
                // --- 1. CPU (Manual /proc/stat) ---
                let current_cpu = read_proc_stat();
                let diff_total = current_cpu.total().saturating_sub(self.last_cpu.total());
                let diff_work = current_cpu.work().saturating_sub(self.last_cpu.work());
                
                let usage = if diff_total == 0 { 0.0 } else {
                    (diff_work as f32 / diff_total as f32) * 100.0
                };
                self.last_cpu = current_cpu;
                Self::push_hist(&mut self.cpu_hist, usage, self.flags.history);

                // --- 2. Memory (Manual /proc/meminfo) ---
                let (total_mem, avail_mem) = read_mem_info();
                let mem_usage = if total_mem > 0 {
                    ((total_mem.saturating_sub(avail_mem)) as f32 / total_mem as f32) * 100.0
                } else { 0.0 };
                Self::push_hist(&mut self.mem_hist, mem_usage, self.flags.history);

                // --- 3. Network (Manual /proc/net/dev) ---
                let (mut total_rx, mut total_tx) = (0, 0);
                if let Ok(content) = fs::read_to_string("/proc/net/dev") {
                    for line in content.lines().skip(2) {
                        // Lines look like: "  eth0: 1234 56 0 0 ... 5678 90 0 0 ..."
                        if let Some((name_part, stats_part)) = line.split_once(':') {
                            if self.flags.net_source.as_ref().map_or(true, |s| name_part.trim() == s) {
                                let parts: Vec<&str> = stats_part.split_whitespace().collect();
                                if parts.len() >= 9 {
                                    total_rx += parts[0].parse::<u64>().unwrap_or(0);
                                    total_tx += parts[8].parse::<u64>().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                let rx_rate = total_rx.saturating_sub(self.last_net.0) as f32;
                let tx_rate = total_tx.saturating_sub(self.last_net.1) as f32;
                // Handle wrap-around or first tick
                let rx_rate = if self.last_net.0 == 0 { 0.0 } else { rx_rate };
                let tx_rate = if self.last_net.1 == 0 { 0.0 } else { tx_rate };

                Self::push_hist(&mut self.net_down_hist, rx_rate, self.flags.history);
                Self::push_hist(&mut self.net_up_hist, tx_rate, self.flags.history);
                self.last_net = (total_rx, total_tx);
                self.current_rates[0] = rx_rate; self.current_rates[1] = tx_rate;

                // --- 4. Disk IO (Manual /proc/diskstats) ---
                let (r_bytes, w_bytes) = get_disk_io_stats(&self.flags.io_source);
                let r_rate = if self.last_io.0 > 0 { r_bytes.saturating_sub(self.last_io.0) as f32 } else { 0.0 };
                let w_rate = if self.last_io.1 > 0 { w_bytes.saturating_sub(self.last_io.1) as f32 } else { 0.0 };
                Self::push_hist(&mut self.io_read_hist, r_rate, self.flags.history);
                Self::push_hist(&mut self.io_write_hist, w_rate, self.flags.history);
                self.last_io = (r_bytes, w_bytes);
                self.current_rates[2] = r_rate; self.current_rates[3] = w_rate;

                self.graph_cache.clear();
            }
            Message::EventOccurred(Event::Keyboard(keyboard::Event::KeyPressed { key, .. })) => {
                match key.as_ref() {
                    keyboard::Key::Character("q") | keyboard::Key::Character("Q") => {
                        return window::close(window::Id::MAIN);
                    }
                    keyboard::Key::Character("s") | keyboard::Key::Character("S") => {
                        self.is_grid_view = !self.is_grid_view;
                    }
                    keyboard::Key::Character("f") | keyboard::Key::Character("F") => {
                        self.is_fullscreen = !self.is_fullscreen;
                        return window::change_mode(
                            window::Id::MAIN,
                            if self.is_fullscreen { window::Mode::Fullscreen } else { window::Mode::Windowed }
                        );
                    }
                    keyboard::Key::Character("=") => {
                        self.visible_len = (self.visible_len / 2).max(10);
                    }
                    keyboard::Key::Character("-") => {
                        self.visible_len = (self.visible_len * 2).min(self.flags.history);
                    }
                    keyboard::Key::Named(keyboard::key::Named::ArrowLeft) => {
                        self.scroll_offset = (self.scroll_offset + 5).min(self.flags.history - self.visible_len);
                    }
                    keyboard::Key::Named(keyboard::key::Named::ArrowRight) => {
                        self.scroll_offset = self.scroll_offset.saturating_sub(5);
                    }
                    _ => {}
                }
                self.graph_cache.clear();
            }
            _ => {}
        }
        Command::none()
    }

    fn view(&self) -> Element<'_, Message> {
        Canvas::new(GraphProgram {
            cpu: self.get_view(&self.cpu_hist),
            mem: self.get_view(&self.mem_hist),
            net_down: self.get_view(&self.net_down_hist),
            net_up: self.get_view(&self.net_up_hist),
            io_read: self.get_view(&self.io_read_hist),
            io_write: self.get_view(&self.io_write_hist),
            rates: self.current_rates,
            interval: self.flags.interval,
            scroll_offset: self.scroll_offset,
            is_grid_view: self.is_grid_view,
        })
        .width(Length::Fill).height(Length::Fill).into()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch(vec![
            time::every(Duration::from_millis(self.flags.interval)).map(|_| Message::Tick),
            event::listen().map(Message::EventOccurred),
        ])
    }
}

impl SystemMonitor {
    fn push_hist(buffer: &mut VecDeque<f32>, value: f32, max: usize) {
        buffer.push_back(value);
        if buffer.len() > max { buffer.pop_front(); }
    }

    fn get_view(&self, buffer: &VecDeque<f32>) -> Vec<f32> {
        let total = buffer.len();
        let end = total.saturating_sub(self.scroll_offset);
        let start = end.saturating_sub(self.visible_len);
        let mut view = Vec::new();
        for i in start..end {
            if let Some(val) = buffer.get(i) { view.push(*val); }
        }
        view
    }
}

struct GraphProgram {
    cpu: Vec<f32>, mem: Vec<f32>, net_down: Vec<f32>, net_up: Vec<f32>,
    io_read: Vec<f32>, io_write: Vec<f32>, rates: [f32; 4], 
    interval: u64, scroll_offset: usize, is_grid_view: bool,
}

impl canvas::Program<Message> for GraphProgram {
    type State = ();
    fn draw(&self, _st: &Self::State, renderer: &iced::Renderer, _th: &Theme, bounds: Rectangle, _cu: Cursor) -> Vec<Geometry> {
        // CPU DEBUG LOG
        // println!(">>> Redraw triggered at {:?}", std::time::Instant::now());

        let mut frame = canvas::Frame::new(renderer, bounds.size());
        frame.fill(&Path::rectangle(Point::ORIGIN, frame.size()), Color::from_rgb8(15, 15, 20));

        let c_cpu = Color::from_rgb8(255, 80, 80);   // Red
        let c_mem = Color::from_rgb8(208, 128, 255); // Purple
        let c_nd = Color::from_rgb8(0, 255, 255);    // Cyan
        let c_nu = Color::from_rgb8(50, 100, 255);   // Blue
        let c_ir = Color::from_rgb8(255, 255, 0);    // Yellow
        let c_iw = Color::from_rgb8(255, 180, 0);    // Orange

        let max_n = self.net_down.iter().chain(self.net_up.iter()).fold(1024.0f32, |a, &b| a.max(b)) * 1.1;
        let max_i = self.io_read.iter().chain(self.io_write.iter()).fold(1024.0f32, |a, &b| a.max(b)) * 1.1;

        let mut draw_single_graph = |rect: Rectangle, data: Vec<(&Vec<f32>, Color, f32)>, title: &str| {
            if !title.is_empty() {
                frame.fill_text(Text {
                    content: title.to_string(),
                    position: Point::new(rect.x + 5.0, rect.y - 30.0),
                    color: Color::WHITE, size: 14.0.into(), ..Text::default()
                });
            }

            let len = data[0].0.len();
            if len > 1 {
                let step_count = 5;
                for i in 0..=step_count {
                    let idx = (i * (len - 1)) / step_count;
                    let x = rect.x + (idx as f32 * (rect.width / (len as f32 - 1.0)));
                    let total_idx_ago = (len - 1 - idx) + self.scroll_offset;
                    let secs_ago = (total_idx_ago as u64 * self.interval) / 1000;
                    
                    frame.fill_text(Text {
                        content: format!("-{}s", secs_ago),
                        position: Point::new(x - 10.0, rect.y + rect.height + 10.0),
                        color: Color::from_rgb(0.4, 0.4, 0.4), size: 10.0.into(), ..Text::default()
                    });
                }
            }

            for i in 0..=4 {
                let y = rect.y + (rect.height * (1.0 - i as f32 / 4.0));
                frame.stroke(&Path::line(Point::new(rect.x, y), Point::new(rect.x + rect.width, y)), 
                    Stroke::default().with_color(Color::from_rgb8(30, 30, 35)).with_width(1.0));
                
                let left_val = i as f32 / 4.0 * data[0].2;
                let left_text = if data[0].2 == 100.0 { format!("{}%", i * 25) } else { format_short_unit(left_val) };
                frame.fill_text(Text { content: left_text, position: Point::new(rect.x - 45.0, y - 7.0), color: Color::from_rgb(0.5, 0.5, 0.5), size: 10.0.into(), ..Text::default() });
                
                if !self.is_grid_view {
                   let n_val = i as f32 / 4.0 * max_n;
                   frame.fill_text(Text { content: format_short_unit(n_val), position: Point::new(rect.x + rect.width + 10.0, y - 7.0), color: c_nd, size: 10.0.into(), ..Text::default() });
                   let i_val = i as f32 / 4.0 * max_i;
                   frame.fill_text(Text { content: format_short_unit(i_val), position: Point::new(rect.x + rect.width + 75.0, y - 7.0), color: c_ir, size: 10.0.into(), ..Text::default() });
                }
            }

            for (hist, col, mv) in data {
                if hist.len() < 2 { continue; }
                let step = rect.width / (hist.len() as f32 - 1.0);
                let mut b = Builder::new();
                for (i, &v) in hist.iter().enumerate() {
                    let x = rect.x + (i as f32 * step);
                    let y = rect.y + rect.height - ((v / mv).min(1.0) * rect.height);
                    if i == 0 { b.move_to(Point::new(x, y)); } else { b.line_to(Point::new(x, y)); }
                }
                frame.stroke(&b.build(), Stroke::default().with_color(col).with_width(2.0).with_line_join(canvas::LineJoin::Round).with_line_cap(canvas::LineCap::Round));
            }
        };

        if self.is_grid_view {
            let available_w = bounds.width - (PADDING * 2.0) - (LEFT_AXIS_WIDTH * 2.0) - COLUMN_GAP;
            let cell_w = available_w / 2.0;
            let cell_h = (bounds.height - BOTTOM_LEGEND_HEIGHT - PADDING * 4.0) / 2.0;

            draw_single_graph(Rectangle { x: PADDING + LEFT_AXIS_WIDTH, y: PADDING + 40.0, width: cell_w, height: cell_h }, vec![(&self.cpu, c_cpu, 100.0)], "CPU (%)");
            draw_single_graph(Rectangle { x: PADDING + LEFT_AXIS_WIDTH, y: PADDING * 2.0 + cell_h + 40.0, width: cell_w, height: cell_h }, vec![(&self.net_down, c_nd, max_n), (&self.net_up, c_nu, max_n)], "NETWORK");
            draw_single_graph(Rectangle { x: PADDING + LEFT_AXIS_WIDTH + cell_w + COLUMN_GAP, y: PADDING + 40.0, width: cell_w, height: cell_h }, vec![(&self.mem, c_mem, 100.0)], "RAM (%)");
            draw_single_graph(Rectangle { x: PADDING + LEFT_AXIS_WIDTH + cell_w + COLUMN_GAP, y: PADDING * 2.0 + cell_h + 40.0, width: cell_w, height: cell_h }, vec![(&self.io_read, c_ir, max_i), (&self.io_write, c_iw, max_i)], "DISK IO");
        } else {
            let graph_rect = Rectangle {
                x: PADDING + LEFT_AXIS_WIDTH, y: PADDING + 30.0,
                width: bounds.width - (PADDING * 2.0) - LEFT_AXIS_WIDTH - RIGHT_AXIS_WIDTH,
                height: bounds.height - (PADDING * 2.0) - BOTTOM_LEGEND_HEIGHT,
            };
            draw_single_graph(graph_rect, vec![
                (&self.cpu, c_cpu, 100.0), (&self.mem, c_mem, 100.0),
                (&self.net_down, c_nd, max_n), (&self.net_up, c_nu, max_n),
                (&self.io_read, c_ir, max_i), (&self.io_write, c_iw, max_i)
            ], "");
            
            frame.fill_text(Text { content: "Net".to_string(), position: Point::new(graph_rect.x + graph_rect.width + 10.0, graph_rect.y - 20.0), color: c_nd, size: 10.0.into(), ..Text::default() });
            frame.fill_text(Text { content: "Disk".to_string(), position: Point::new(graph_rect.x + graph_rect.width + 75.0, graph_rect.y - 20.0), color: c_ir, size: 10.0.into(), ..Text::default() });
        }

        let lx = PADDING + LEFT_AXIS_WIDTH;
        let ly1 = bounds.height - BOTTOM_LEGEND_HEIGHT + 60.0;
        let ly2 = ly1 + 30.0;
        let col_w = (bounds.width - (PADDING * 2.0)) / 3.0;

        let mut draw_leg = |txt: String, col: Color, x: f32, y: f32| {
            frame.fill(&Path::rectangle(Point::new(x, y), Size::new(10.0, 10.0)), col);
            frame.fill_text(Text { content: txt, position: Point::new(x + 15.0, y - 2.0), color: Color::WHITE, size: 12.0.into(), ..Text::default() });
        };

        draw_leg(format!("CPU: {:.1}%", self.cpu.last().unwrap_or(&0.0)), c_cpu, lx, ly1);
        draw_leg(format!("Mem: {:.1}%", self.mem.last().unwrap_or(&0.0)), c_mem, lx + col_w, ly1);
        draw_leg(format!("Net Down: {}", format_throughput(self.rates[0])), c_nd, lx + col_w * 2.0, ly1);
        draw_leg(format!("Net Up: {}", format_throughput(self.rates[1])), c_nu, lx, ly2);
        draw_leg(format!("Disk Read: {}", format_throughput(self.rates[2])), c_ir, lx + col_w, ly2);
        draw_leg(format!("Disk Write: {}", format_throughput(self.rates[3])), c_iw, lx + col_w * 2.0, ly2);

        vec![frame.into_geometry()]
    }
}

// --- Helpers for ZERO-DEP manual parsing ---

fn read_proc_stat() -> CpuRaw {
    // Reads /proc/stat: "cpu  2234 32 4324 234234 234 234 234 ..."
    if let Ok(content) = fs::read_to_string("/proc/stat") {
        if let Some(line) = content.lines().next() {
            if line.starts_with("cpu ") {
                let parts: Vec<&str> = line.split_whitespace().skip(1).collect();
                if parts.len() >= 7 {
                    return CpuRaw {
                        user: parts[0].parse().unwrap_or(0),
                        nice: parts[1].parse().unwrap_or(0),
                        system: parts[2].parse().unwrap_or(0),
                        idle: parts[3].parse().unwrap_or(0),
                        iowait: parts[4].parse().unwrap_or(0),
                        irq: parts[5].parse().unwrap_or(0),
                        softirq: parts[6].parse().unwrap_or(0),
                        steal: parts[7].parse().unwrap_or(0),
                    };
                }
            }
        }
    }
    CpuRaw::default()
}

fn read_mem_info() -> (u64, u64) {
    // Returns (Total, Available) in KB
    let mut total = 0;
    let mut avail = 0;
    if let Ok(content) = fs::read_to_string("/proc/meminfo") {
        for line in content.lines() {
            if line.starts_with("MemTotal:") {
                if let Some(val) = parse_kb(line) { total = val; }
            } else if line.starts_with("MemAvailable:") {
                if let Some(val) = parse_kb(line) { avail = val; }
            }
        }
    }
    (total, avail)
}

fn parse_kb(line: &str) -> Option<u64> {
    // "MemTotal:       32846884 kB" -> 32846884
    line.split_whitespace().nth(1).and_then(|v| v.parse().ok())
}

fn get_disk_io_stats(target: &Option<String>) -> (u64, u64) {
    if let Ok(c) = fs::read_to_string("/proc/diskstats") {
        for l in c.lines() {
            let p: Vec<&str> = l.split_whitespace().collect();
            if p.len() > 10 && target.as_ref().map_or(true, |t| p[2].contains(t)) {
                // Sectors read/written * 512 bytes per sector
                return (p[5].parse().unwrap_or(0) * 512, p[9].parse().unwrap_or(0) * 512);
            }
        }
    }
    (0, 0)
}

fn format_throughput(b: f32) -> String {
    if b >= 1048576.0 { format!("{:.1}MB/s", b / 1048576.0) }
    else if b >= 1024.0 { format!("{:.1}KB/s", b / 1024.0) }
    else { format!("{:.0}B/s", b) }
}

fn format_short_unit(val: f32) -> String {
    if val >= 1048576.0 { format!("{:.1}M", val / 1048576.0) }
    else if val >= 1024.0 { format!("{:.0}K", val / 1024.0) }
    else { format!("{:.0}", val) }
}
