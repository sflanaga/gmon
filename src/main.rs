use iced::widget::canvas::{self, Cache, Canvas, Geometry, Path, Stroke, Text};
use iced::widget::canvas::path::Builder;
use iced::mouse::Cursor;
use iced::{
    executor, Application, Color, Command, Element, Length, Point, Rectangle, Settings,
    Size, Subscription, Theme, time, event, keyboard, Event, window,
};
use std::collections::VecDeque;
use std::time::Duration;
use sysinfo::{System, Networks, Disks}; 
use clap::Parser;
use std::fs;

const PADDING: f32 = 30.0;
const LEFT_AXIS_WIDTH: f32 = 50.0;
const RIGHT_AXIS_WIDTH: f32 = 180.0; 
const BOTTOM_LEGEND_HEIGHT: f32 = 120.0; // Increased to fit two rows of legend

#[derive(Parser, Debug, Clone, Default)]
pub struct Cli {
    #[arg(short = 'I', long, default_value_t = 1000)]
    pub interval: u64,
    #[arg(short = 'H', long, default_value_t = 60)]
    pub history: usize,
    #[arg(short, long)]
    pub net_source: Option<String>,
    #[arg(short, long)]
    pub io_source: Option<String>,
    #[arg(short, long)]
    pub list: bool,
}

pub fn main() -> iced::Result {
// This line captures the RUST_LOG env var and starts printing to stderr
    env_logger::init();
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

struct SystemMonitor {
    sys: System,
    networks: Networks,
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
        (
            SystemMonitor {
                sys: System::new_all(),
                networks: Networks::new_with_refreshed_list(),
                visible_len: flags.history,
                scroll_offset: 0,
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
                self.sys.refresh_cpu();
                self.sys.refresh_memory();
                self.networks.refresh();

                Self::push_hist(&mut self.cpu_hist, self.sys.global_cpu_info().cpu_usage(), self.flags.history);
                Self::push_hist(&mut self.mem_hist, (self.sys.used_memory() as f32 / self.sys.total_memory() as f32) * 100.0, self.flags.history);

                let (mut total_rx, mut total_tx) = (0, 0);
                for (name, d) in &self.networks {
                    if self.flags.net_source.as_ref().map_or(true, |s| name == s) {
                        total_rx += d.received(); total_tx += d.transmitted();
                    }
                }
                let rx_rate = total_rx.saturating_sub(self.last_net.0) as f32;
                let tx_rate = total_tx.saturating_sub(self.last_net.1) as f32;
                Self::push_hist(&mut self.net_down_hist, rx_rate, self.flags.history);
                Self::push_hist(&mut self.net_up_hist, tx_rate, self.flags.history);
                self.last_net = (total_rx, total_tx);
                self.current_rates[0] = rx_rate; self.current_rates[1] = tx_rate;

                let (r_bytes, w_bytes) = get_disk_io_stats(&self.flags.io_source);
                let r_rate = if self.last_io.0 > 0 { r_bytes.saturating_sub(self.last_io.0) as f32 } else { 0.0 };
                let w_rate = if self.last_io.1 > 0 { w_bytes.saturating_sub(self.last_io.1) as f32 } else { 0.0 };
                Self::push_hist(&mut self.io_read_hist, r_rate, self.flags.history);
                Self::push_hist(&mut self.io_write_hist, w_rate, self.flags.history);
                self.last_io = (r_bytes, w_bytes);
                self.current_rates[2] = r_rate; self.current_rates[3] = w_rate;

                self.graph_cache.clear();
            }
            Message::EventOccurred(Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })) => {
                match key.as_ref() {
                    keyboard::Key::Character("q") | keyboard::Key::Character("Q") => {
                        return window::close(window::Id::MAIN);
                    }
                    keyboard::Key::Character("+") | keyboard::Key::Character("=") if modifiers.shift() => {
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

    fn view(&self) -> Element<Message> {
        Canvas::new(GraphProgram {
            cpu: self.get_view(&self.cpu_hist),
            mem: self.get_view(&self.mem_hist),
            net_down: self.get_view(&self.net_down_hist),
            net_up: self.get_view(&self.net_up_hist),
            io_read: self.get_view(&self.io_read_hist),
            io_write: self.get_view(&self.io_write_hist),
            rates: self.current_rates,
            interval: self.flags.interval,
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
    io_read: Vec<f32>, io_write: Vec<f32>, rates: [f32; 4], interval: u64,
}

impl canvas::Program<Message> for GraphProgram {
    type State = ();
    fn draw(&self, _st: &Self::State, renderer: &iced::Renderer, _th: &Theme, bounds: Rectangle, _cu: Cursor) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        frame.fill(&Path::rectangle(Point::ORIGIN, frame.size()), Color::from_rgb8(15, 15, 20));

        let graph_rect = Rectangle {
            x: PADDING + LEFT_AXIS_WIDTH, y: PADDING,
            width: bounds.width - (PADDING * 2.0) - LEFT_AXIS_WIDTH - RIGHT_AXIS_WIDTH,
            height: bounds.height - (PADDING * 2.0) - BOTTOM_LEGEND_HEIGHT,
        };

        // --- Draw Time Axis ---
        let len = self.cpu.len();
        if len > 1 {
            for i in (0..len).step_by((len / 10).max(1)) {
                let x = graph_rect.x + (i as f32 * (graph_rect.width / (len as f32 - 1.0)));
                let secs_ago = ((len - 1 - i) as u64 * self.interval) / 1000;
                frame.fill_text(Text {
                    content: format!("-{}s", secs_ago),
                    position: Point::new(x - 10.0, graph_rect.y + graph_rect.height + 10.0),
                    color: Color::from_rgb(0.5, 0.5, 0.5), size: 10.0.into(), ..Text::default()
                });
            }
        }

        // --- Colors ---
        let c_cpu = Color::from_rgb8(255, 80, 80); 
        let c_mem = Color::from_rgb8(80, 255, 80);
        let c_nd = Color::from_rgb8(0, 255, 255); 
        let c_nu = Color::from_rgb8(50, 100, 255);
        let c_ir = Color::from_rgb8(150, 255, 50); 
        let c_iw = Color::from_rgb8(255, 180, 0);

        // --- Scales ---
        for i in 0..=4 {
            let y = graph_rect.y + (graph_rect.height * (1.0 - i as f32 / 4.0));
            frame.fill_text(Text { content: format!("{}%", i * 25), position: Point::new(PADDING, y - 7.0), color: Color::WHITE, size: 12.0.into(), ..Text::default() });
        }
        let max_n = self.net_down.iter().chain(self.net_up.iter()).fold(1024.0f32, |a, &b| a.max(b));
        let max_i = self.io_read.iter().chain(self.io_write.iter()).fold(1024.0f32, |a, &b| a.max(b));
        // --- Draw Lines ---
        let mut draw_l = |data: &[f32], col: Color, mv: f32| {
            if data.len() < 2 { return; }
            let step = graph_rect.width / (data.len() as f32 - 1.0);
            let mut b = Builder::new();
            for (i, &v) in data.iter().enumerate() {
                let x = graph_rect.x + (i as f32 * step);
                let y = graph_rect.y + graph_rect.height - ((v / mv).min(1.0) * graph_rect.height);
                if i == 0 { b.move_to(Point::new(x, y)); } else { b.line_to(Point::new(x, y)); }
            }
            
            // Added Round LineJoin and LineCap for smoother anti-aliasing
            frame.stroke(
                &b.build(), 
                Stroke::default()
                    .with_color(col)
                    .with_width(2.0)
                    .with_line_join(canvas::LineJoin::Round)
                    .with_line_cap(canvas::LineCap::Round)
            );
        };
        
        draw_l(&self.cpu, c_cpu, 100.0); draw_l(&self.mem, c_mem, 100.0);
        draw_l(&self.net_down, c_nd, max_n); draw_l(&self.net_up, c_nu, max_n);
        draw_l(&self.io_read, c_ir, max_i); draw_l(&self.io_write, c_iw, max_i);

        // --- Legend (Two Rows) ---
        let lx = graph_rect.x;
        let ly1 = graph_rect.y + graph_rect.height + 45.0; // Row 1
        let ly2 = ly1 + 30.0;                             // Row 2
        let col_w = 200.0; // Space between columns

        let mut draw_leg = |txt: String, col: Color, x: f32, y: f32| {
            frame.fill(&Path::rectangle(Point::new(x, y), Size::new(10.0, 10.0)), col);
            frame.fill_text(Text { content: txt, position: Point::new(x + 15.0, y - 2.0), color: Color::WHITE, size: 12.0.into(), ..Text::default() });
        };

        // Row 1
        draw_leg(format!("CPU: {:.1}%", self.cpu.last().unwrap_or(&0.0)), c_cpu, lx, ly1);
        draw_leg(format!("Mem: {:.1}%", self.mem.last().unwrap_or(&0.0)), c_mem, lx + col_w, ly1);
        draw_leg(format!("Net Down: {}", format_throughput(self.rates[0])), c_nd, lx + col_w * 2.0, ly1);

        // Row 2
        draw_leg(format!("Net Up: {}", format_throughput(self.rates[1])), c_nu, lx, ly2);
        draw_leg(format!("Disk Read: {}", format_throughput(self.rates[2])), c_ir, lx + col_w, ly2);
        draw_leg(format!("Disk Write: {}", format_throughput(self.rates[3])), c_iw, lx + col_w * 2.0, ly2);

        vec![frame.into_geometry()]
    }
}

fn get_disk_io_stats(target: &Option<String>) -> (u64, u64) {
    if let Ok(c) = fs::read_to_string("/proc/diskstats") {
        for l in c.lines() {
            let p: Vec<&str> = l.split_whitespace().collect();
            if p.len() > 10 && target.as_ref().map_or(true, |t| p[2].contains(t)) {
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
