use clap::Parser;
use iced::mouse::Cursor;
use iced::widget::canvas::path::Builder;
use iced::widget::canvas::{self, Cache, Canvas, Geometry, Path, Stroke, Text};
use iced::{
    event, executor, keyboard, time, window, Application, Color, Command, Element, Event, Length,
    Point, Rectangle, Settings, Size, Subscription, Theme,
};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::time::Duration;

// Layout Constants
const PADDING: f32 = 20.0;
const LEFT_AXIS_WIDTH: f32 = 60.0;
const RIGHT_AXIS_WIDTH: f32 = 80.0;
const COLUMN_GAP: f32 = 60.0;
const BOTTOM_LEGEND_HEIGHT: f32 = 120.0;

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
    if let Ok(content) = fs::read_to_string("/proc/net/dev") {
        for line in content.lines().skip(2) {
            if let Some((name, _)) = line.split_once(':') {
                println!("  > {}", name.trim());
            }
        }
    }
    println!("\n--- Available Disks (IO) ---");
    if let Ok(content) = fs::read_to_string("/proc/mounts") {
        for line in content.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 && parts[0].starts_with("/dev/") {
                println!("  > Device: {} | Mount: {}", parts[0], parts[1]);
            }
        }
    }
}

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
        self.user
            + self.nice
            + self.system
            + self.idle
            + self.iowait
            + self.irq
            + self.softirq
            + self.steal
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
    
    // Scaling state
    net_scale: f32,
    io_scale: f32,

    visible_len: usize,
    scroll_offset: usize,
    is_grid_view: bool,
    is_fullscreen: bool,
    animations_enabled: bool,
    grid_cache: Cache,
    line_cache: Cache,
    is_visible: bool,
    file_stat: File,
    file_mem: File,
    file_net: File,
    file_io: File,
    read_buffer: String,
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
        for _ in 0..flags.history {
            zeroes.push_back(0.0);
        }

        let mut file_stat = File::open("/proc/stat").expect("Failed to open /proc/stat");
        let file_mem = File::open("/proc/meminfo").expect("Failed to open /proc/meminfo");
        let mut file_net = File::open("/proc/net/dev").expect("Failed to open /proc/net/dev");
        let mut file_io = File::open("/proc/diskstats").expect("Failed to open /proc/diskstats");

        let mut initial_buffer = String::with_capacity(4096);

        read_to_buffer_static(&mut file_stat, &mut initial_buffer);
        let initial_cpu = parse_cpu_stat(&initial_buffer);
        read_to_buffer_static(&mut file_net, &mut initial_buffer);
        let initial_net = parse_net_dev(&initial_buffer, &flags.net_source);
        read_to_buffer_static(&mut file_io, &mut initial_buffer);
        let initial_io = parse_disk_io(&initial_buffer, &flags.io_source);

        (
            SystemMonitor {
                last_cpu: initial_cpu,
                visible_len: 60,
                scroll_offset: 0,
                is_grid_view: false,
                is_fullscreen: false,
                animations_enabled: true,
                flags,
                cpu_hist: zeroes.clone(),
                mem_hist: zeroes.clone(),
                net_down_hist: zeroes.clone(),
                net_up_hist: zeroes.clone(),
                io_read_hist: zeroes.clone(),
                io_write_hist: zeroes.clone(),
                last_net: initial_net,
                last_io: initial_io,
                current_rates: [0.0; 4],
                net_scale: 1024.0, // Initial default scale
                io_scale: 1024.0,  // Initial default scale
                grid_cache: Cache::default(),
                line_cache: Cache::default(),
                is_visible: true,
                file_stat,
                file_mem,
                file_net,
                file_io,
                read_buffer: initial_buffer,
            },
            Command::none(),
        )
    }

    fn title(&self) -> String {
        "System Monitor".into()
    }

    fn update(&mut self, message: Message) -> Command<Message> {
        match message {
            Message::Tick => {
                let interval_sec = self.flags.interval as f32 / 1000.0;

                read_to_buffer_static(&mut self.file_stat, &mut self.read_buffer);
                let current_cpu = parse_cpu_stat(&self.read_buffer);
                let diff_total = current_cpu.total().saturating_sub(self.last_cpu.total());
                let usage = if diff_total == 0 {
                    0.0
                } else {
                    (current_cpu.work().saturating_sub(self.last_cpu.work()) as f32
                        / diff_total as f32)
                        * 100.0
                };
                self.last_cpu = current_cpu;
                Self::push_hist(&mut self.cpu_hist, usage, self.flags.history);

                read_to_buffer_static(&mut self.file_mem, &mut self.read_buffer);
                let (total_m, avail_m) = parse_mem_info(&self.read_buffer);
                Self::push_hist(
                    &mut self.mem_hist,
                    if total_m > 0 {
                        (total_m.saturating_sub(avail_m) as f32 / total_m as f32) * 100.0
                    } else {
                        0.0
                    },
                    self.flags.history,
                );

                read_to_buffer_static(&mut self.file_net, &mut self.read_buffer);
                let (rx, tx) = parse_net_dev(&self.read_buffer, &self.flags.net_source);
                let rx_rate = (rx.saturating_sub(self.last_net.0) as f32) / interval_sec;
                let tx_rate = (tx.saturating_sub(self.last_net.1) as f32) / interval_sec;
                Self::push_hist(&mut self.net_down_hist, rx_rate, self.flags.history);
                Self::push_hist(&mut self.net_up_hist, tx_rate, self.flags.history);
                self.last_net = (rx, tx);
                self.current_rates[0] = rx_rate;
                self.current_rates[1] = tx_rate;

                read_to_buffer_static(&mut self.file_io, &mut self.read_buffer);
                let (rb, wb) = parse_disk_io(&self.read_buffer, &self.flags.io_source);
                let r_rate = (rb.saturating_sub(self.last_io.0) as f32) / interval_sec;
                let w_rate = (wb.saturating_sub(self.last_io.1) as f32) / interval_sec;
                Self::push_hist(&mut self.io_read_hist, r_rate, self.flags.history);
                Self::push_hist(&mut self.io_write_hist, w_rate, self.flags.history);
                self.last_io = (rb, wb);
                self.current_rates[2] = r_rate;
                self.current_rates[3] = w_rate;

                // --- Adaptive Scaling Logic ---
                // We calculate the max of the *visible* data to determine if we need to rescale
                let max_visible_net = self.get_visible_max(&self.net_down_hist)
                    .max(self.get_visible_max(&self.net_up_hist));
                self.net_scale = Self::update_scale(self.net_scale, max_visible_net);

                let max_visible_io = self.get_visible_max(&self.io_read_hist)
                    .max(self.get_visible_max(&self.io_write_hist));
                self.io_scale = Self::update_scale(self.io_scale, max_visible_io);
                // ------------------------------

                if self.is_visible && self.animations_enabled {
                    self.line_cache.clear();
                    // Grid cache needs clearing now because scales might change
                    self.grid_cache.clear();
                }
            }
            Message::EventOccurred(Event::Window(_, window_event)) => match window_event {
                window::Event::Focused
                | window::Event::Moved { .. }
                | window::Event::Resized { .. } => {
                    self.is_visible = true;
                    self.grid_cache.clear();
                    if self.animations_enabled {
                        self.line_cache.clear();
                    }
                }
                _ => {}
            },
            Message::EventOccurred(Event::Keyboard(keyboard::Event::KeyPressed {
                key, ..
            })) => {
                let mut needs_clear = false;
                match key.as_ref() {
                    keyboard::Key::Character("q") | keyboard::Key::Character("Q") => {
                        return window::close(window::Id::MAIN)
                    }
                    keyboard::Key::Character("s") | keyboard::Key::Character("S") => {
                        self.is_grid_view = !self.is_grid_view;
                        needs_clear = true;
                    }
                    keyboard::Key::Character("a") | keyboard::Key::Character("A") => {
                        self.animations_enabled = !self.animations_enabled;
                        if self.animations_enabled {
                            needs_clear = true;
                        }
                    }
                    keyboard::Key::Character("f") | keyboard::Key::Character("F") => {
                        self.is_fullscreen = !self.is_fullscreen;
                        self.grid_cache.clear();
                        self.line_cache.clear();
                        return window::change_mode(
                            window::Id::MAIN,
                            if self.is_fullscreen {
                                window::Mode::Fullscreen
                            } else {
                                window::Mode::Windowed
                            },
                        );
                    }
                    keyboard::Key::Character("=") => {
                        self.visible_len = (self.visible_len / 2).max(10);
                        needs_clear = true;
                    }
                    keyboard::Key::Character("-") => {
                        self.visible_len = (self.visible_len * 2).min(self.flags.history);
                        needs_clear = true;
                    }
                    keyboard::Key::Named(keyboard::key::Named::ArrowLeft) => {
                        self.scroll_offset = (self.scroll_offset + (self.visible_len / 10).max(1))
                            .min(self.flags.history - self.visible_len);
                        needs_clear = true;
                    }
                    keyboard::Key::Named(keyboard::key::Named::ArrowRight) => {
                        self.scroll_offset = self
                            .scroll_offset
                            .saturating_sub((self.visible_len / 10).max(1));
                        needs_clear = true;
                    }
                    _ => {}
                }
                if needs_clear && self.is_visible {
                    self.grid_cache.clear();
                    self.line_cache.clear();
                }
            }
            _ => {}
        }
        Command::none()
    }

    fn view(&self) -> Element<'_, Message> {
        Canvas::new(GraphProgram {
            cpu: &self.cpu_hist,
            mem: &self.mem_hist,
            net_down: &self.net_down_hist,
            net_up: &self.net_up_hist,
            io_read: &self.io_read_hist,
            io_write: &self.io_write_hist,
            rates: self.current_rates,
            net_scale: self.net_scale,
            io_scale: self.io_scale,
            interval: self.flags.interval,
            scroll_offset: self.scroll_offset,
            is_grid_view: self.is_grid_view,
            visible_len: self.visible_len,
            grid_cache: &self.grid_cache,
            line_cache: &self.line_cache,
            animations_enabled: self.animations_enabled,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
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
        if buffer.len() > max {
            buffer.pop_front();
        }
    }

    // Helper to get the max value of the currently displayed history slice
    fn get_visible_max(&self, buffer: &VecDeque<f32>) -> f32 {
        let end = buffer.len().saturating_sub(self.scroll_offset);
        let start = end.saturating_sub(self.visible_len);
        buffer.iter()
            .skip(start)
            .take(end - start)
            .fold(0.0, |a, &b| a.max(b))
    }

    // Logic for hysteresis scaling
    fn update_scale(current_scale: f32, current_max: f32) -> f32 {
        let target = current_max * 1.1; // Add 10% headroom
        // If data exceeds current scale, expand immediately
        if target > current_scale {
            return target.max(1024.0);
        }
        // If data is significantly smaller (less than 70% of current scale), shrink
        if target < current_scale * 0.7 {
            return target.max(1024.0);
        }
        // Otherwise maintain scale to avoid jitter
        current_scale
    }
}

fn read_to_buffer_static(file: &mut File, buffer: &mut String) {
    buffer.clear();
    file.seek(SeekFrom::Start(0)).ok();
    file.read_to_string(buffer).ok();
}

fn parse_cpu_stat(content: &str) -> CpuRaw {
    if let Some(line) = content.lines().next() {
        let p: Vec<&str> = line.split_whitespace().skip(1).collect();
        if p.len() >= 8 {
            return CpuRaw {
                user: p[0].parse().unwrap_or(0),
                nice: p[1].parse().unwrap_or(0),
                system: p[2].parse().unwrap_or(0),
                idle: p[3].parse().unwrap_or(0),
                iowait: p[4].parse().unwrap_or(0),
                irq: p[5].parse().unwrap_or(0),
                softirq: p[6].parse().unwrap_or(0),
                steal: p[7].parse().unwrap_or(0),
            };
        }
    }
    CpuRaw::default()
}

fn parse_mem_info(content: &str) -> (u64, u64) {
    let (mut t, mut a) = (0, 0);
    for line in content.lines() {
        if line.starts_with("MemTotal:") {
            t = line
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        } else if line.starts_with("MemAvailable:") {
            a = line
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        }
    }
    (t, a)
}
fn parse_net_dev(content: &str, target: &Option<String>) -> (u64, u64) {
    let (mut rx, mut tx) = (0, 0);
    for line in content.lines().skip(2) {
        if let Some((name, stats)) = line.split_once(':') {
            if target.as_ref().map_or(true, |s| name.trim() == s) {
                let p: Vec<&str> = stats.split_whitespace().collect();
                if p.len() >= 9 {
                    rx += p[0].parse::<u64>().unwrap_or(0);
                    tx += p[8].parse::<u64>().unwrap_or(0);
                }
            }
        }
    }
    (rx, tx)
}
fn parse_disk_io(content: &str, target: &Option<String>) -> (u64, u64) {
    for line in content.lines() {
        let p: Vec<&str> = line.split_whitespace().collect();
        if p.len() >= 14 && target.as_ref().map_or(true, |t| p[2].contains(t)) {
            return (
                p[5].parse::<u64>().unwrap_or(0) * 512,
                p[9].parse::<u64>().unwrap_or(0) * 512,
            );
        }
    }
    (0, 0)
}

struct GraphProgram<'a> {
    cpu: &'a VecDeque<f32>,
    mem: &'a VecDeque<f32>,
    net_down: &'a VecDeque<f32>,
    net_up: &'a VecDeque<f32>,
    io_read: &'a VecDeque<f32>,
    io_write: &'a VecDeque<f32>,
    rates: [f32; 4],
    net_scale: f32, // Passed from State
    io_scale: f32,  // Passed from State
    interval: u64,
    scroll_offset: usize,
    is_grid_view: bool,
    visible_len: usize,
    grid_cache: &'a Cache,
    line_cache: &'a Cache,
    animations_enabled: bool,
}

impl<'a> canvas::Program<Message> for GraphProgram<'a> {
    type State = ();
    fn draw(
        &self,
        _st: &Self::State,
        renderer: &iced::Renderer,
        _th: &Theme,
        bounds: Rectangle,
        _cu: Cursor,
    ) -> Vec<Geometry> {
        let c_cpu = Color::from_rgb8(255, 80, 80);
        let c_mem = Color::from_rgb8(208, 128, 255);
        let c_nd = Color::from_rgb8(0, 255, 255);
        let c_nu = Color::from_rgb8(50, 100, 255);
        let c_ir = Color::from_rgb8(255, 255, 0);
        let c_iw = Color::from_rgb8(255, 180, 0);

        // Use the scales passed from SystemMonitor update logic
        let max_n = self.net_scale;
        let max_i = self.io_scale;

        let mut grid_layout = Vec::new();
        if self.is_grid_view {
            let usable_w =
                bounds.width - (PADDING * 2.0) - LEFT_AXIS_WIDTH - COLUMN_GAP - RIGHT_AXIS_WIDTH;
            let cell_w = usable_w / 2.0;
            let cell_h = (bounds.height - BOTTOM_LEGEND_HEIGHT - PADDING * 3.0) / 2.0;

            grid_layout.push((
                Rectangle {
                    x: PADDING + LEFT_AXIS_WIDTH,
                    y: PADDING,
                    width: cell_w,
                    height: cell_h,
                },
                "CPU (%)",
                vec![(true, 100.0, c_cpu, 0.0)],
            ));
            grid_layout.push((
                Rectangle {
                    x: PADDING + LEFT_AXIS_WIDTH,
                    y: PADDING * 2.0 + cell_h,
                    width: cell_w,
                    height: cell_h,
                },
                "NETWORK",
                vec![(true, max_n, c_nd, 0.0)],
            ));

            let right_x = PADDING + LEFT_AXIS_WIDTH + cell_w + COLUMN_GAP;
            grid_layout.push((
                Rectangle {
                    x: right_x,
                    y: PADDING,
                    width: cell_w,
                    height: cell_h,
                },
                "RAM (%)",
                vec![(true, 100.0, c_mem, 0.0)],
            ));
            grid_layout.push((
                Rectangle {
                    x: right_x,
                    y: PADDING * 2.0 + cell_h,
                    width: cell_w,
                    height: cell_h,
                },
                "DISK IO",
                vec![(false, max_i, c_ir, 0.0)],
            ));
        } else {
            let graph_rect = Rectangle {
                x: PADDING + LEFT_AXIS_WIDTH,
                y: PADDING,
                width: bounds.width - (PADDING * 2.0) - LEFT_AXIS_WIDTH - RIGHT_AXIS_WIDTH,
                height: bounds.height - (PADDING * 2.0) - BOTTOM_LEGEND_HEIGHT,
            };
            grid_layout.push((
                graph_rect,
                "",
                vec![
                    (true, 100.0, Color::WHITE, 0.0),
                    (false, max_n, c_nd, 0.0),
                    (false, max_i, c_ir, 65.0),
                ],
            ));
        }

        let grid_geom = self.grid_cache.draw(renderer, bounds.size(), |frame| {
            frame.fill(
                &Path::rectangle(Point::ORIGIN, frame.size()),
                Color::from_rgb8(15, 15, 20),
            );
            
            // Calculate total time duration visible on screen
            let total_visible_seconds = (self.visible_len as f64 * self.interval as f64) / 1000.0;

            for (rect, title, axes) in &grid_layout {
                frame.stroke(
                    &Path::rectangle(Point::new(rect.x, rect.y), rect.size()),
                    Stroke::default().with_color(Color::from_rgb8(30, 30, 35)),
                );
                if !title.is_empty() {
                    frame.fill_text(Text {
                        content: title.to_string(),
                        position: Point::new(rect.x + 10.0, rect.y + 10.0),
                        color: Color::WHITE,
                        size: 13.0.into(),
                        ..Text::default()
                    });
                }
                
                // Draw Y-Axis (Values)
                for i in 0..=4 {
                    let y = rect.y + (rect.height * (1.0 - i as f32 / 4.0));
                    frame.stroke(
                        &Path::line(Point::new(rect.x, y), Point::new(rect.x + rect.width, y)),
                        Stroke::default().with_color(Color::from_rgb8(25, 25, 30)),
                    );
                    for (is_left, max_val, col, offset) in axes {
                        let txt = if *max_val == 100.0 {
                            format!("{}%", i * 25)
                        } else {
                            format_short_unit((i as f32 / 4.0) * max_val)
                        };
                        let x_pos = if *is_left {
                            rect.x - 55.0 - offset
                        } else {
                            rect.x + rect.width + 8.0 + offset
                        };
                        frame.fill_text(Text {
                            content: txt,
                            position: Point::new(x_pos, y - 7.0),
                            color: *col,
                            size: 10.0.into(),
                            ..Text::default()
                        });
                    }
                }

                // Draw X-Axis (Time)
                let time_steps = 5;
                for i in 0..=time_steps {
                    let ratio = i as f32 / time_steps as f32;
                    let x = rect.x + (rect.width * ratio);
                    // Calculate time label (reversed, right is 0s)
                    let time_val = total_visible_seconds * (1.0 - ratio as f64);
                    let label = if time_val < 0.5 {
                        "0s".to_string()
                    } else {
                        format!("-{:.0}s", time_val)
                    };
                    
                    // Small tick mark
                    frame.stroke(
                        &Path::line(Point::new(x, rect.y + rect.height), Point::new(x, rect.y + rect.height + 5.0)),
                         Stroke::default().with_color(Color::from_rgb8(100, 100, 100))
                    );

                    frame.fill_text(Text {
                        content: label,
                        position: Point::new(x - 10.0, rect.y + rect.height + 8.0),
                        color: Color::from_rgb8(150, 150, 150),
                        size: 10.0.into(),
                        ..Text::default()
                    });
                }
            }

            let lx = PADDING + LEFT_AXIS_WIDTH;
            let ly1 = bounds.height - BOTTOM_LEGEND_HEIGHT + 40.0;
            let col_w = (bounds.width - (PADDING * 2.0)) / 3.0;
            let mut draw_leg = |t: String, c: Color, x: f32, y: f32| {
                frame.fill(&Path::rectangle(Point::new(x, y), Size::new(10.0, 10.0)), c);
                frame.fill_text(Text {
                    content: t,
                    position: Point::new(x + 15.0, y - 2.0),
                    color: Color::WHITE,
                    size: 12.0.into(),
                    ..Text::default()
                });
            };
            draw_leg("CPU".into(), c_cpu, lx, ly1);
            draw_leg("Mem".into(), c_mem, lx + col_w, ly1);
            draw_leg("Net Down".into(), c_nd, lx + col_w * 2.0, ly1);
            draw_leg("Net Up".into(), c_nu, lx, ly1 + 25.0);
            draw_leg("Disk Read".into(), c_ir, lx + col_w, ly1 + 25.0);
            draw_leg("Disk Write".into(), c_iw, lx + col_w * 2.0, ly1 + 25.0);
            if !self.animations_enabled {
                frame.fill_text(Text {
                    content: "PAUSED".into(),
                    position: Point::new(bounds.width - 80.0, 10.0),
                    color: Color::from_rgb(1.0, 0.5, 0.0),
                    size: 16.0.into(),
                    ..Text::default()
                });
            }
        });

        let line_geom = self.line_cache.draw(renderer, bounds.size(), |frame| {
            let get_slice = |b: &VecDeque<f32>| -> Vec<f32> {
                let end = b.len().saturating_sub(self.scroll_offset);
                let start = end.saturating_sub(self.visible_len);
                b.iter().skip(start).take(end - start).cloned().collect()
            };
            let (d_cpu, d_mem, d_nd, d_nu, d_ir, d_iw) = (
                get_slice(self.cpu),
                get_slice(self.mem),
                get_slice(self.net_down),
                get_slice(self.net_up),
                get_slice(self.io_read),
                get_slice(self.io_write),
            );
            let mut draw_lines = |r: Rectangle, data: Vec<(&Vec<f32>, Color, f32)>| {
                for (h, c, mv) in data {
                    if h.len() < 2 {
                        continue;
                    }
                    let step = r.width / (h.len() as f32 - 1.0);
                    let mut b = Builder::new();
                    for (i, &v) in h.iter().enumerate() {
                        let y = (r.y + r.height) - ((v / mv).min(1.0).max(0.0) * r.height);
                        let x = r.x + i as f32 * step;
                        if i == 0 {
                            b.move_to(Point::new(x, y));
                        } else {
                            b.line_to(Point::new(x, y));
                        }
                    }
                    frame.stroke(&b.build(), Stroke::default().with_color(c).with_width(1.8));
                }
            };
            if self.is_grid_view {
                draw_lines(grid_layout[0].0, vec![(&d_cpu, c_cpu, 100.0)]);
                draw_lines(grid_layout[2].0, vec![(&d_mem, c_mem, 100.0)]);
                draw_lines(
                    grid_layout[1].0,
                    vec![(&d_nd, c_nd, max_n), (&d_nu, c_nu, max_n)],
                );
                draw_lines(
                    grid_layout[3].0,
                    vec![(&d_ir, c_ir, max_i), (&d_iw, c_iw, max_i)],
                );
            } else {
                draw_lines(
                    grid_layout[0].0,
                    vec![
                        (&d_cpu, c_cpu, 100.0),
                        (&d_mem, c_mem, 100.0),
                        (&d_nd, c_nd, max_n),
                        (&d_nu, c_nu, max_n),
                        (&d_ir, c_ir, max_i),
                        (&d_iw, c_iw, max_i),
                    ],
                );
            }
            let lx = PADDING + LEFT_AXIS_WIDTH;
            let ly1 = bounds.height - BOTTOM_LEGEND_HEIGHT + 40.0;
            let col_w = (bounds.width - (PADDING * 2.0)) / 3.0;
            let mut draw_val = |t: String, x: f32, y: f32| {
                frame.fill_text(Text {
                    content: t,
                    position: Point::new(x + 80.0, y - 2.0),
                    color: Color::WHITE,
                    size: 12.0.into(),
                    ..Text::default()
                });
            };
            draw_val(format!("{:.1}%", self.cpu.back().unwrap_or(&0.0)), lx, ly1);
            draw_val(
                format!("{:.1}%", self.mem.back().unwrap_or(&0.0)),
                lx + col_w,
                ly1,
            );
            draw_val(
                format_throughput(*self.rates.get(0).unwrap_or(&0.0)),
                lx + col_w * 2.0,
                ly1,
            );
            draw_val(
                format_throughput(*self.rates.get(1).unwrap_or(&0.0)),
                lx,
                ly1 + 25.0,
            );
            draw_val(
                format_throughput(*self.rates.get(2).unwrap_or(&0.0)),
                lx + col_w,
                ly1 + 25.0,
            );
            draw_val(
                format_throughput(*self.rates.get(3).unwrap_or(&0.0)),
                lx + col_w * 2.0,
                ly1 + 25.0,
            );
        });
        vec![grid_geom, line_geom]
    }
}
fn format_throughput(b: f32) -> String {
    if b >= 1073741824.0 {
        format!("{:.1}GB/s", b / 1073741824.0)
    } else if b >= 1048576.0 {
        format!("{:.1}MB/s", b / 1048576.0)
    } else if b >= 1024.0 {
        format!("{:.1}KB/s", b / 1024.0)
    } else {
        format!("{:.0}B/s", b)
    }
}
fn format_short_unit(v: f32) -> String {
    if v >= 1073741824.0 {
        format!("{:.1}G", v / 1073741824.0)
    } else if v >= 1048576.0 {
        format!("{:.1}M", v / 1048576.0)
    } else if v >= 1024.0 {
        format!("{:.0}K", v / 1024.0)
    } else {
        format!("{:.0}", v)
    }
}
