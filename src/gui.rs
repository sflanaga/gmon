use iced::widget::canvas::{Cache, Canvas};
use iced::{
    event, executor, keyboard, mouse, time, window, Application, Command, Element, Event, Length,
    Point, Settings, Subscription,
};
use log::debug;
use std::cell::Cell;
use std::collections::VecDeque;
use std::time::Duration;

use crate::cli::{Cli, TimeMode};
use crate::render::GraphProgram;
use crate::shm::ShmReader;

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    EventOccurred(Event),
}

pub struct GuiFlags {
    pub cli: Cli,
    pub shm: ShmReader,
}

pub fn run(args: Cli, shm: ShmReader) -> iced::Result {
    let defaults = Settings::<()>::default();
    GmonApp::run(Settings {
        antialiasing: true,
        flags: GuiFlags { cli: args, shm },
        id: defaults.id,
        window: defaults.window,
        default_font: defaults.default_font,
        default_text_size: defaults.default_text_size,
        fonts: defaults.fonts,
    })
}

struct GmonApp {
    shm_reader: ShmReader,
    last_shm_head: usize,
    flags: Cli,
    history_len: usize,

    // History buffers
    cpu_hist: VecDeque<f32>,
    mem_hist: VecDeque<f32>,
    net_down_hist: VecDeque<f32>,
    net_up_hist: VecDeque<f32>,
    io_read_hist: VecDeque<f32>,
    io_write_hist: VecDeque<f32>,
    current_rates: [f32; 4],

    // Scaling state
    net_scale: f32,
    io_scale: f32,

    // View state
    visible_len: usize,
    scroll_offset: usize,
    is_grid_view: bool,
    is_fullscreen: bool,
    animations_enabled: bool,
    is_visible: bool,
    show_info: bool,
    info_text: String,

    // Mouse drag zoom
    cursor_position: Point,
    shift_held: bool,
    drag_start_x: Option<f32>,
    drag_current_x: Option<f32>,
    window_width: f32,
    pre_shift_animations: Option<bool>,
    drag_zoom_occurred: bool,
    graph_x_bounds: Cell<(f32, f32)>,
    tick_count: usize,
    shift_tick_snapshot: usize,

    // Render caches
    grid_cache: Cache,
    line_cache: Cache,
    drag_cache: Cache,
}

impl Application for GmonApp {
    type Executor = executor::Default;
    type Message = Message;
    type Theme = iced::Theme;
    type Flags = GuiFlags;

    fn new(flags: GuiFlags) -> (Self, Command<Message>) {
        // Sync interval from daemon to ensure time calculations are correct
        let daemon_interval = flags.shm.get_interval();
        let daemon_capacity = flags.shm.get_capacity();
        let mut cli_flags = flags.cli.clone();
        
        if cli_flags.interval != daemon_interval {
            debug!("Syncing interval with daemon: {}ms -> {}ms", cli_flags.interval, daemon_interval);
            cli_flags.interval = daemon_interval;
        }

        // Always use daemon's capacity. 
        // Even if user requested less, we might as well show what's available (RAM usage is low).
        // If user requested more, main.rs already warned them they'll only get daemon_capacity.
        let history_len = daemon_capacity;
        
        let mut zeroes = VecDeque::new();
        for _ in 0..history_len {
            zeroes.push_back(0.0);
        }

        // Initialize history from SHM
        let (head, initial_samples) = flags.shm.read_recent(history_len);
        
        let mut monitor = GmonApp {
            shm_reader: flags.shm,
            last_shm_head: head,
            flags: cli_flags,
            history_len,
            visible_len: 60,
            scroll_offset: 0,
            is_grid_view: false,
            is_fullscreen: false,
            animations_enabled: true,
            show_info: false,
            info_text: String::new(), // Set below
            cursor_position: Point::ORIGIN,
            shift_held: false,
            drag_start_x: None,
            drag_current_x: None,
            window_width: 1024.0,
            pre_shift_animations: None,
            drag_zoom_occurred: false,
            cpu_hist: zeroes.clone(),
            mem_hist: zeroes.clone(),
            net_down_hist: zeroes.clone(),
            net_up_hist: zeroes.clone(),
            io_read_hist: zeroes.clone(),
            io_write_hist: zeroes.clone(),
            current_rates: [0.0; 4],
            net_scale: 1024.0,
            io_scale: 1024.0,
            grid_cache: Cache::default(),
            line_cache: Cache::default(),
            drag_cache: Cache::default(),
            graph_x_bounds: Cell::new((0.0, 1024.0)),
            tick_count: 0,
            shift_tick_snapshot: 0,
            is_visible: true,
        };

        // Populate initial buffers
        for s in initial_samples {
            GmonApp::push_hist(&mut monitor.cpu_hist, s.0, history_len);
            GmonApp::push_hist(&mut monitor.mem_hist, s.1, history_len);
            GmonApp::push_hist(&mut monitor.net_down_hist, s.2, history_len);
            GmonApp::push_hist(&mut monitor.net_up_hist, s.3, history_len);
            GmonApp::push_hist(&mut monitor.io_read_hist, s.4, history_len);
            GmonApp::push_hist(&mut monitor.io_write_hist, s.5, history_len);
            monitor.current_rates = [s.2, s.3, s.4, s.5];
        }

        // Initialize scales based on history to avoid first-frame glitch
        let max_visible_net = monitor
            .get_visible_max(&monitor.net_down_hist)
            .max(monitor.get_visible_max(&monitor.net_up_hist));
        monitor.net_scale = GmonApp::update_scale(monitor.net_scale, max_visible_net);

        let max_visible_io = monitor
            .get_visible_max(&monitor.io_read_hist)
            .max(monitor.get_visible_max(&monitor.io_write_hist));
        monitor.io_scale = GmonApp::update_scale(monitor.io_scale, max_visible_io);

        // Calculate duration string for info overlay
        let total_secs = (history_len as u64 * monitor.flags.interval) / 1000;
        let duration_str = if total_secs < 60 {
            format!("{}s", total_secs)
        } else if total_secs < 3600 {
            format!("{}m", total_secs / 60)
        } else {
            format!("{}h {}m", total_secs / 3600, (total_secs % 3600) / 60)
        };

        monitor.info_text = format!(
            "Q             Quit\n\
             S             Toggle Grid/Stack View\n\
             T             Toggle Time Mode (Abs/Rel)\n\
             A             Toggle Animation (Pause/Resume)\n\
             F             Toggle Fullscreen\n\
             H / F1        Toggle this Info Overlay\n\
             Z             Toggle fit-populated / 1:2 sample:pixel zoom\n\
             + / -         Zoom In/Out (visible history)\n\
             Shift+Drag    Select region to zoom into\n\
             Shift+Wheel   Zoom at cursor (fine control)\n\
             Left / J      Scroll History Backward\n\
             Right / K     Scroll History Forward\n\
             \n\
             Monitoring:\n\
             \n\
             Interval      {} ms\n\
             History       {} samples (~{})\n\
             Net source    {}\n\
             IO source     {}",
            monitor.flags.interval,
            history_len,
            duration_str,
            monitor.flags.net_source.as_deref().unwrap_or("all"),
            monitor.flags.io_source.as_deref().unwrap_or("auto"),
        );

        (monitor, Command::none())
    }

    fn title(&self) -> String {
        "gmon".into()
    }

    fn update(&mut self, message: Message) -> Command<Message> {
        match message {
            Message::Tick => {
                self.tick_count += 1;
                
                // Read new samples from SHM
                let (new_head, samples) = self.shm_reader.read_since(self.last_shm_head);
                self.last_shm_head = new_head;

                for s in samples {
                    Self::push_hist(&mut self.cpu_hist, s.0, self.history_len);
                    Self::push_hist(&mut self.mem_hist, s.1, self.history_len);
                    Self::push_hist(&mut self.net_down_hist, s.2, self.history_len);
                    Self::push_hist(&mut self.net_up_hist, s.3, self.history_len);
                    Self::push_hist(&mut self.io_read_hist, s.4, self.history_len);
                    Self::push_hist(&mut self.io_write_hist, s.5, self.history_len);
                    
                    self.current_rates = [s.2, s.3, s.4, s.5];
                }

                // --- Adaptive Scaling Logic ---
                let max_visible_net = self
                    .get_visible_max(&self.net_down_hist)
                    .max(self.get_visible_max(&self.net_up_hist));
                self.net_scale = Self::update_scale(self.net_scale, max_visible_net);

                let max_visible_io = self
                    .get_visible_max(&self.io_read_hist)
                    .max(self.get_visible_max(&self.io_write_hist));
                self.io_scale = Self::update_scale(self.io_scale, max_visible_io);
                // ------------------------------

                if self.is_visible && self.animations_enabled {
                    self.line_cache.clear();
                    self.grid_cache.clear();
                    self.drag_cache.clear();
                }
            }
            Message::EventOccurred(Event::Window(_, window_event)) => match window_event {
                window::Event::Resized { width, .. } => {
                    self.window_width = width as f32;
                    self.is_visible = true;
                    self.grid_cache.clear();
                    self.drag_cache.clear();
                    if self.animations_enabled {
                        self.line_cache.clear();
                    }
                }
                window::Event::Focused | window::Event::Moved { .. } => {
                    self.is_visible = true;
                    self.grid_cache.clear();
                    self.drag_cache.clear();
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
                    keyboard::Key::Character("t") | keyboard::Key::Character("T") => {
                        self.flags.time_mode = match self.flags.time_mode {
                            TimeMode::Rel => TimeMode::Abs,
                            TimeMode::Abs => TimeMode::Rel,
                        };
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
                        self.drag_cache.clear();
                        return window::change_mode(
                            window::Id::MAIN,
                            if self.is_fullscreen {
                                window::Mode::Fullscreen
                            } else {
                                window::Mode::Windowed
                            },
                        );
                    }
                    keyboard::Key::Character("z") | keyboard::Key::Character("Z") => {
                        // Calculate populated samples (how much valid history we have)
                        // last_shm_head is the total count written. 
                        // history_len is the capacity.
                        // Valid samples = min(head, capacity)
                        let populated = self.last_shm_head.min(self.history_len).max(10);
                        
                        let (gl, gr) = self.graph_x_bounds.get();
                        let graph_px = (gr - gl).max(1.0) as usize;
                        let detail_view = (graph_px / 2).max(10);
                        
                        // Toggle logic:
                        // If we are showing roughly the populated amount (within 10 samples), switch to detail view.
                        // Otherwise, switch to populated view.
                        if (self.visible_len as i64 - populated as i64).abs() < 10 {
                            self.visible_len = detail_view;
                        } else {
                            self.visible_len = populated;
                        }
                        
                        self.scroll_offset = 0;
                        debug!("Z-key: visible_len={} populated={} detail_view={}", 
                            self.visible_len, populated, detail_view);
                        needs_clear = true;
                    }
                    keyboard::Key::Character("=") => {
                        self.visible_len = (self.visible_len / 2).max(10);
                        needs_clear = true;
                    }
                    keyboard::Key::Character("-") => {
                        self.visible_len = (self.visible_len * 2).min(self.history_len);
                        needs_clear = true;
                    }
                    keyboard::Key::Character("h")
                    | keyboard::Key::Character("H") => {
                        self.show_info = !self.show_info;
                        needs_clear = true;
                    }
                    keyboard::Key::Named(keyboard::key::Named::F1) => {
                        self.show_info = !self.show_info;
                        needs_clear = true;
                    }
                    keyboard::Key::Named(keyboard::key::Named::ArrowLeft)
                    | keyboard::Key::Character("j")
                    | keyboard::Key::Character("J") => {
                        self.scroll_offset = (self.scroll_offset + (self.visible_len / 10).max(1))
                            .min(self.history_len - self.visible_len);
                        needs_clear = true;
                    }
                    keyboard::Key::Named(keyboard::key::Named::ArrowRight)
                    | keyboard::Key::Character("k")
                    | keyboard::Key::Character("K") => {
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
                    self.drag_cache.clear();
                }
            }
            Message::EventOccurred(Event::Keyboard(keyboard::Event::ModifiersChanged(m))) => {
                let shift_now = m.shift();
                if shift_now && !self.shift_held {
                    self.pre_shift_animations = Some(self.animations_enabled);
                    self.drag_zoom_occurred = false;
                    self.animations_enabled = false;
                    self.shift_tick_snapshot = self.tick_count;
                    let (gl, gr) = self.graph_x_bounds.get();
                    debug!("SHIFT pressed: graph_x_bounds=({:.1}, {:.1}) visible_len={} scroll_offset={} tick={}",
                        gl, gr, self.visible_len, self.scroll_offset, self.tick_count);
                    self.grid_cache.clear();
                    self.line_cache.clear();
                    self.drag_cache.clear();
                } else if !shift_now && self.shift_held {
                    if let Some(was) = self.pre_shift_animations.take() {
                        if !self.drag_zoom_occurred {
                            self.animations_enabled = was;
                            if was {
                                self.grid_cache.clear();
                                self.line_cache.clear();
                                self.drag_cache.clear();
                            }
                        }
                    }
                    self.drag_start_x = None;
                    self.drag_current_x = None;
                }
                self.shift_held = shift_now;
            }
            Message::EventOccurred(Event::Mouse(mouse::Event::CursorMoved { position })) => {
                self.cursor_position = position;
                if self.drag_start_x.is_some() {
                    self.drag_current_x = Some(position.x);
                    self.drag_cache.clear();
                }
            }
            Message::EventOccurred(Event::Mouse(mouse::Event::WheelScrolled { delta })) => {
                if self.shift_held {
                    let delta_y = match delta {
                        mouse::ScrollDelta::Lines { y, .. } => y,
                        mouse::ScrollDelta::Pixels { y, .. } => y / 40.0, // rough line-equivalent
                    };
                    if delta_y.abs() > 0.001 {
                        let (gl, gr) = self.graph_x_bounds.get();
                        let g_w = (gr - gl).max(1.0);
                        let frac = ((self.cursor_position.x - gl) / g_w).clamp(0.0, 1.0);

                        let old_v = self.visible_len as f32;
                        let old_o = self.scroll_offset as f32;
                        let a_old = frac * (old_v - 1.0);
                        let dist_old = old_o + (old_v - 1.0 - a_old);

                        let mut new_v = if delta_y > 0.0 {
                            (old_v * 0.8).max(10.0)
                        } else {
                            (old_v * 1.25).min(self.history_len as f32)
                        };
                        new_v = new_v.clamp(10.0, self.history_len as f32);

                        let a_new = frac * (new_v - 1.0);
                        let mut new_o = dist_old - (new_v - 1.0 - a_new);
                        let max_o = (self.history_len as f32 - new_v).max(0.0);
                        if new_o < 0.0 {
                            new_o = 0.0;
                        }
                        if new_o > max_o {
                            new_o = max_o;
                        }

                        let new_v_usize = new_v.round() as usize;
                        let new_o_usize = new_o.round() as usize;
                        if new_v_usize != self.visible_len || new_o_usize != self.scroll_offset {
                            self.visible_len = new_v_usize;
                            self.scroll_offset = new_o_usize;
                            if self.is_visible {
                                self.grid_cache.clear();
                                self.line_cache.clear();
                                self.drag_cache.clear();
                            }
                        }
                    }
                }
            }
            Message::EventOccurred(Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left,
            ))) => {
                if self.shift_held {
                    debug!("DRAG START: cursor_x={:.1}", self.cursor_position.x);
                    self.drag_start_x = Some(self.cursor_position.x);
                    self.drag_current_x = Some(self.cursor_position.x);
                    self.drag_cache.clear();
                }
            }
            Message::EventOccurred(Event::Mouse(mouse::Event::ButtonReleased(
                mouse::Button::Left,
            ))) => {
                if let Some(start_x) = self.drag_start_x.take() {
                    let end_x = self.drag_current_x.take().unwrap_or(start_x);
                    let (graph_left, graph_right) = self.graph_x_bounds.get();
                    let graph_w = graph_right - graph_left;
                    let drift = self.tick_count.saturating_sub(self.shift_tick_snapshot);
                    debug!("DRAG END: start_x={:.1} end_x={:.1} graph_left={:.1} graph_right={:.1} graph_w={:.1} drift={}",
                        start_x, end_x, graph_left, graph_right, graph_w, drift);
                    debug!("  BEFORE: visible_len={} scroll_offset={} history_len={}",
                        self.visible_len, self.scroll_offset, self.history_len);
                    if graph_w > 1.0 {
                        let x1 = start_x.min(end_x);
                        let x2 = start_x.max(end_x);
                        let f_left: f32 = ((x1 - graph_left) / graph_w).clamp(0.0, 1.0);
                        let f_right: f32 = ((x2 - graph_left) / graph_w).clamp(0.0, 1.0);
                        debug!("  fractions: f_left={:.4} f_right={:.4} span={:.4}",
                            f_left, f_right, f_right - f_left);
                        if (f_right - f_left) > 0.01 {
                            let base_scroll = self.scroll_offset
                                + ((1.0 - f_right) * self.visible_len as f32) as usize;
                            let new_scroll = base_scroll + drift;
                            let new_visible =
                                ((f_right - f_left) * self.visible_len as f32).ceil() as usize;
                            debug!("  computed: base_scroll={} +drift={} => new_scroll={} new_visible={}",
                                base_scroll, drift, new_scroll, new_visible);
                            self.visible_len = new_visible.max(10);
                            self.scroll_offset =
                                new_scroll.min(self.history_len.saturating_sub(self.visible_len));
                            debug!("  AFTER: visible_len={} scroll_offset={}",
                                self.visible_len, self.scroll_offset);
                        }
                    }
                    self.drag_zoom_occurred = true;
                    self.pre_shift_animations = None;
                    self.grid_cache.clear();
                    self.line_cache.clear();
                    self.drag_cache.clear();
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
            show_info: self.show_info,
            info_text: &self.info_text,
            drag_highlight: match (self.drag_start_x, self.drag_current_x) {
                (Some(a), Some(b)) => Some((a, b)),
                _ => None,
            },
            drag_cache: &self.drag_cache,
            graph_x_bounds: &self.graph_x_bounds,
            time_mode: self.flags.time_mode,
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

impl GmonApp {
    fn push_hist(buffer: &mut VecDeque<f32>, value: f32, max: usize) {
        buffer.push_back(value);
        if buffer.len() > max {
            buffer.pop_front();
        }
    }

    fn get_visible_max(&self, buffer: &VecDeque<f32>) -> f32 {
        let end = buffer.len().saturating_sub(self.scroll_offset);
        let start = end.saturating_sub(self.visible_len);
        buffer
            .iter()
            .skip(start)
            .take(end - start)
            .fold(0.0, |a, &b| a.max(b))
    }

    fn update_scale(current_scale: f32, current_max: f32) -> f32 {
        let target = current_max * 1.1;
        if target > current_scale {
            return target.max(1024.0);
        }
        if target < current_scale * 0.7 {
            return target.max(1024.0);
        }
        current_scale
    }
}
