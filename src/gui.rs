use iced::widget::canvas::{Cache, Canvas};
use iced::{
    event, executor, keyboard, mouse, time, window, Application, Command, Element, Event, Length,
    Point, Settings, Subscription,
};
use chrono::Local;
use log::debug;
use std::cell::Cell;
use std::collections::VecDeque;
use std::time::Duration;

use crate::cli::{Cli, TimeMode};
use crate::render::GraphProgram;
use crate::shm::ShmReader;
use crate::metrics::{get_default_net_source, get_default_io_source};

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    EventOccurred(Event),
}

/// Everything the cached geometry is derived from.
///
/// Clearing a `Cache` is not free: iced compares primitives by `Arc::ptr_eq`, so
/// an untouched cache produces an empty damage list and the compositor returns
/// without rasterising or presenting anything. A cache cleared on every tick
/// throws that away and repaints the background, the panel frames and ~36 text
/// labels whether or not any of them changed. Comparing this key tells us which
/// caches actually went stale.
#[derive(Clone, Copy, PartialEq, Default)]
struct ViewKey {
    visible_len: usize,
    scroll_offset: usize,
    is_grid_view: bool,
    show_info: bool,
    animations_enabled: bool,
    visible_groups: [bool; 5],
    time_mode: TimeMode,
    interval: u64,
    refresh_interval: u64,
    /// Raw bits — the axis labels are formatted straight off these floats.
    scales: [u32; 4],
    /// Wall-clock bucket behind the `abs` time labels. Always 0 in `rel` mode,
    /// where the labels are offsets and don't move on their own.
    clock_bucket: i64,
}

pub struct GuiFlags {
    pub cli: Cli,
    pub shm: ShmReader,
}

pub fn run(args: Cli, shm: ShmReader) -> iced::Result {
    let defaults = Settings::<()>::default();
    GmonApp::run(Settings {
        // MSAA only ever meant anything to the wgpu backend, where it cost a
        // multisampled target plus a resolve pass. tiny-skia anti-aliases paths
        // itself and ignores this flag.
        antialiasing: false,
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

    // History buffers — system
    cpu_hist: VecDeque<f32>,
    mem_hist: VecDeque<f32>,
    net_down_hist: VecDeque<f32>,
    net_up_hist: VecDeque<f32>,
    io_read_hist: VecDeque<f32>,
    io_write_hist: VecDeque<f32>,
    current_rates: [f32; 4], // net_rx, net_tx, io_read, io_write

    // History buffers — GPU
    gpu_usage_hist: VecDeque<f32>,
    gpu_mem_hist: VecDeque<f32>,
    gpu_decoder_hist: VecDeque<f32>,
    gpu_temp_hist: VecDeque<f32>,
    gpu_fan_hist: VecDeque<f32>,
    gpu_power_hist: VecDeque<f32>,
    current_gpu: [f32; 6], // usage, mem, decoder, temp, fan, power

    // Scaling state
    net_scale: f32,
    io_scale: f32,
    gpu_mem_scale: f32,
    gpu_power_scale: f32,

    // Visibility toggle — groups: 0=CPU/Mem, 1=IO, 2=Net, 3=GPU, 4=GPU Detail
    visible_groups: [bool; 5],
    collected_mask: usize,

    // View state
    visible_len: usize,
    scroll_offset: usize,
    is_grid_view: bool,
    is_fullscreen: bool,
    animations_enabled: bool,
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
    zoom_anchor_idx: Option<f32>,
    graph_x_bounds: Cell<(f32, f32)>,
    tick_count: usize,
    shift_tick_snapshot: usize,
    refresh_interval: u64, // GUI refresh rate in ms (>= daemon interval)
    daemon_interval: u64,  // daemon's sampling interval in ms

    // Render caches
    grid_cache: Cache,
    line_cache: Cache,
    drag_cache: Cache,
    /// State the caches were last drawn for; see [`ViewKey`].
    view_key: ViewKey,
    /// `(visible_len, scroll_offset)` the adaptive scales were last computed for.
    scale_window: (usize, usize),
}

impl Application for GmonApp {
    type Executor = executor::Default;
    type Message = Message;
    type Theme = iced::Theme;
    type Flags = GuiFlags;

    fn new(flags: GuiFlags) -> (Self, Command<Message>) {
        let daemon_interval = flags.shm.get_interval();
        let daemon_capacity = flags.shm.get_capacity();
        let mut cli_flags = flags.cli.clone();
        
        if cli_flags.interval_ms() != daemon_interval {
            debug!("Syncing interval with daemon: {}ms -> {}ms", cli_flags.interval_ms(), daemon_interval);
            cli_flags.interval = format!("{}ms", daemon_interval);
        }

        // GUI refresh interval: clamp to daemon interval minimum
        let refresh_interval = cli_flags.refresh_ms().max(daemon_interval);

        let history_len = daemon_capacity;
        
        let mut zeroes = VecDeque::new();
        for _ in 0..history_len {
            zeroes.push_back(0.0);
        }

        let (head, initial_samples) = flags.shm.read_recent(history_len);
        
        let collected_mask = flags.shm.get_collected_mask();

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
            info_text: String::new(),
            cursor_position: Point::ORIGIN,
            shift_held: false,
            drag_start_x: None,
            drag_current_x: None,
            window_width: 1024.0,
            pre_shift_animations: None,
            drag_zoom_occurred: false,
            zoom_anchor_idx: None,
            cpu_hist: zeroes.clone(),
            mem_hist: zeroes.clone(),
            net_down_hist: zeroes.clone(),
            net_up_hist: zeroes.clone(),
            io_read_hist: zeroes.clone(),
            io_write_hist: zeroes.clone(),
            gpu_usage_hist: zeroes.clone(),
            gpu_mem_hist: zeroes.clone(),
            gpu_decoder_hist: zeroes.clone(),
            gpu_temp_hist: zeroes.clone(),
            gpu_fan_hist: zeroes.clone(),
            gpu_power_hist: zeroes.clone(),
            current_rates: [0.0; 4],
            current_gpu: [0.0; 6],
            net_scale: 1024.0,
            io_scale: 1024.0,
            gpu_mem_scale: 1024.0,
            gpu_power_scale: 100.0,
            visible_groups: [
                collected_mask & crate::shm::COLLECTED_CPU_MEM != 0,
                collected_mask & crate::shm::COLLECTED_IO != 0,
                collected_mask & crate::shm::COLLECTED_NET != 0,
                collected_mask & crate::shm::COLLECTED_GPU != 0,
                collected_mask & crate::shm::COLLECTED_GPU_DETAIL != 0,
            ],
            collected_mask,
            grid_cache: Cache::default(),
            line_cache: Cache::default(),
            drag_cache: Cache::default(),
            graph_x_bounds: Cell::new((0.0, 1024.0)),
            tick_count: 0,
            shift_tick_snapshot: 0,
            refresh_interval,
            daemon_interval,
            // Deliberately stale: the first tick reconciles it and draws once.
            view_key: ViewKey::default(),
            scale_window: (usize::MAX, usize::MAX),
        };

        for s in initial_samples {
            GmonApp::push_hist(&mut monitor.cpu_hist, s.cpu, history_len);
            GmonApp::push_hist(&mut monitor.mem_hist, s.mem, history_len);
            GmonApp::push_hist(&mut monitor.net_down_hist, s.net_rx, history_len);
            GmonApp::push_hist(&mut monitor.net_up_hist, s.net_tx, history_len);
            GmonApp::push_hist(&mut monitor.io_read_hist, s.io_read, history_len);
            GmonApp::push_hist(&mut monitor.io_write_hist, s.io_write, history_len);
            GmonApp::push_hist(&mut monitor.gpu_usage_hist, s.gpu_usage, history_len);
            GmonApp::push_hist(&mut monitor.gpu_mem_hist, s.gpu_mem, history_len);
            GmonApp::push_hist(&mut monitor.gpu_decoder_hist, s.gpu_decoder, history_len);
            GmonApp::push_hist(&mut monitor.gpu_temp_hist, s.gpu_temp, history_len);
            GmonApp::push_hist(&mut monitor.gpu_fan_hist, s.gpu_fan, history_len);
            GmonApp::push_hist(&mut monitor.gpu_power_hist, s.gpu_power, history_len);
            monitor.current_rates = [s.net_rx, s.net_tx, s.io_read, s.io_write];
            monitor.current_gpu = [s.gpu_usage, s.gpu_mem, s.gpu_decoder, s.gpu_temp, s.gpu_fan, s.gpu_power];
        }

        // Initialize scales
        let max_visible_net = monitor
            .get_visible_max(&monitor.net_down_hist)
            .max(monitor.get_visible_max(&monitor.net_up_hist));
        monitor.net_scale = GmonApp::update_scale(monitor.net_scale, max_visible_net);

        let max_visible_io = monitor
            .get_visible_max(&monitor.io_read_hist)
            .max(monitor.get_visible_max(&monitor.io_write_hist));
        monitor.io_scale = GmonApp::update_scale(monitor.io_scale, max_visible_io);

        let max_visible_gpu_mem = monitor.get_visible_max(&monitor.gpu_mem_hist);
        monitor.gpu_mem_scale = GmonApp::update_scale(monitor.gpu_mem_scale, max_visible_gpu_mem);

        let max_visible_gpu_power = monitor.get_visible_max(&monitor.gpu_power_hist);
        monitor.gpu_power_scale = GmonApp::update_power_scale(monitor.gpu_power_scale, max_visible_gpu_power);

        let total_secs = (history_len as u64 * monitor.flags.interval_ms()) / 1000;
        let duration_str = if total_secs < 60 {
            format!("{}s", total_secs)
        } else if total_secs < 3600 {
            format!("{}m", total_secs / 60)
        } else {
            format!("{}h {}m", total_secs / 3600, (total_secs % 3600) / 60)
        };

        // Get the actual devices being monitored
        let net_source = monitor.flags.net_source.as_deref()
            .unwrap_or_else(|| get_default_net_source());
        
        let default_io = get_default_io_source();
        let io_source = monitor.flags.io_source.as_deref()
            .unwrap_or_else(|| {
                default_io.as_deref().unwrap_or("(none detected)")
            });

        monitor.info_text = format!(
            "Q             Quit\n\
             S             Toggle Grid/Stack View\n\
             T             Toggle Time Mode (Abs/Rel)\n\
             A             Toggle Animation (Pause/Resume)\n\
             F             Toggle Fullscreen\n\
             H / F1        Toggle this Info Overlay\n\
             Z             Toggle fit-populated / 1:2 sample:pixel zoom\n\
             + / -         Zoom In/Out (visible history)\n\
             < / >         Halve/Double Refresh Rate\n\
             Shift+Drag    Select region to zoom into\n\
             Shift+Wheel   Zoom at cursor (fine control)\n\
             Left / J      Scroll History Backward\n\
             Right / K     Scroll History Forward\n\
             1             Toggle CPU / Memory\n\
             2             Toggle Disk IO (Read/Write)\n\
             3             Toggle Network (Down/Up)\n\
             4             Toggle GPU (Usage% / Memory) [if collected]\n\
             5             Toggle GPU Detail (Decoder%, Temp, Fan%, Power) [if collected]\n\
             \n\
             Monitoring:\n\
             \n\
             Interval      {} ms\n\
             Refresh       {} ms\n\
             History       {} samples (~{})\n\
             Net source    {}\n\
             IO source     {}\n\
             GPU           {}\n\
             GPU interval  {}\n\
             SHM path      {}",
            monitor.flags.interval_ms(),
            monitor.refresh_interval,
            history_len,
            duration_str,
            net_source,
            io_source,
            if collected_mask & crate::shm::COLLECTED_GPU != 0 { "active" } else { "off" },
            &monitor.flags.gpu_interval,
            monitor.shm_reader.get_os_path(),
        );

        (monitor, Command::none())
    }

    fn title(&self) -> String {
        "gmon".into()
    }

    fn update(&mut self, message: Message) -> Command<Message> {
        let mut data_changed = false;
        match message {
            Message::Tick => {
                self.tick_count += 1;
                
                let (new_head, samples) = self.shm_reader.read_since(self.last_shm_head);
                self.last_shm_head = new_head;

                let new_samples_len = samples.len();

                for s in samples {
                    Self::push_hist(&mut self.cpu_hist, s.cpu, self.history_len);
                    Self::push_hist(&mut self.mem_hist, s.mem, self.history_len);
                    Self::push_hist(&mut self.net_down_hist, s.net_rx, self.history_len);
                    Self::push_hist(&mut self.net_up_hist, s.net_tx, self.history_len);
                    Self::push_hist(&mut self.io_read_hist, s.io_read, self.history_len);
                    Self::push_hist(&mut self.io_write_hist, s.io_write, self.history_len);
                    Self::push_hist(&mut self.gpu_usage_hist, s.gpu_usage, self.history_len);
                    Self::push_hist(&mut self.gpu_mem_hist, s.gpu_mem, self.history_len);
                    Self::push_hist(&mut self.gpu_decoder_hist, s.gpu_decoder, self.history_len);
                    Self::push_hist(&mut self.gpu_temp_hist, s.gpu_temp, self.history_len);
                    Self::push_hist(&mut self.gpu_fan_hist, s.gpu_fan, self.history_len);
                    Self::push_hist(&mut self.gpu_power_hist, s.gpu_power, self.history_len);
                    
                    self.current_rates = [s.net_rx, s.net_tx, s.io_read, s.io_write];
                    self.current_gpu = [s.gpu_usage, s.gpu_mem, s.gpu_decoder, s.gpu_temp, s.gpu_fan, s.gpu_power];
                }

                if !self.animations_enabled && new_samples_len > 0 {
                    // Hold the view still over the same samples. The moved
                    // offset shows up in `ViewKey`, which is what repaints.
                    let max_o = self.history_len.saturating_sub(self.visible_len);
                    self.scroll_offset = (self.scroll_offset + new_samples_len).min(max_o);
                }

                // --- Adaptive Scaling Logic ---
                // Each `get_visible_max` is an O(visible_len) sweep and there are
                // six of them; fully zoomed out over a multi-day history that is
                // millions of comparisons. Nothing can have moved unless a sample
                // arrived or the window over the data changed, so only look then.
                let scale_window = (self.visible_len, self.scroll_offset);
                if new_samples_len > 0 || scale_window != self.scale_window {
                    self.scale_window = scale_window;

                    let max_visible_net = self
                        .get_visible_max(&self.net_down_hist)
                        .max(self.get_visible_max(&self.net_up_hist));
                    self.net_scale = Self::update_scale(self.net_scale, max_visible_net);

                    let max_visible_io = self
                        .get_visible_max(&self.io_read_hist)
                        .max(self.get_visible_max(&self.io_write_hist));
                    self.io_scale = Self::update_scale(self.io_scale, max_visible_io);

                    let max_visible_gpu_mem = self.get_visible_max(&self.gpu_mem_hist);
                    self.gpu_mem_scale = Self::update_scale(self.gpu_mem_scale, max_visible_gpu_mem);

                    let max_visible_gpu_power = self.get_visible_max(&self.gpu_power_hist);
                    self.gpu_power_scale =
                        Self::update_power_scale(self.gpu_power_scale, max_visible_gpu_power);
                }
                // ------------------------------

                // Traces, legend readouts and the status bar follow the data;
                // the grid behind them does not.
                data_changed = self.animations_enabled && new_samples_len > 0;
            }
            Message::EventOccurred(Event::Window(_, window_event)) => match window_event {
                window::Event::Resized { width, .. } => {
                    // `Cache` keys on the canvas size and invalidates itself when
                    // it changes, so there is nothing to clear by hand here.
                    self.window_width = width as f32;
                }
                // Focus and position changes don't alter a single pixel of the
                // content. They used to repaint the whole window, which made
                // alt-tabbing around the desktop cost frames.
                _ => {}
            },
            Message::EventOccurred(Event::Keyboard(keyboard::Event::KeyPressed {
                key, ..
            })) => {
                match key.as_ref() {
                    keyboard::Key::Character("q") | keyboard::Key::Character("Q") => {
                        return window::close(window::Id::MAIN)
                    }
                    keyboard::Key::Character("s") | keyboard::Key::Character("S") => {
                        self.is_grid_view = !self.is_grid_view;
                    }
                    keyboard::Key::Character("t") | keyboard::Key::Character("T") => {
                        self.flags.time_mode = match self.flags.time_mode {
                            TimeMode::Rel => TimeMode::Abs,
                            TimeMode::Abs => TimeMode::Rel,
                        };
                    }
                    keyboard::Key::Character("a") | keyboard::Key::Character("A") => {
                        self.animations_enabled = !self.animations_enabled;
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
                        let populated_raw = self.last_shm_head.min(self.history_len).max(10);
                        let populated_chunks = populated_raw.max(10);
                        
                        let (gl, gr) = self.graph_x_bounds.get();
                        let graph_px = (gr - gl).max(1.0) as usize;
                        let detail_view = (graph_px / 2).max(10).min(self.history_len);
                        
                        if (self.visible_len as i64 - populated_chunks as i64).abs() < 10 {
                            self.visible_len = detail_view;
                        } else {
                            self.visible_len = populated_chunks;
                        }
                        
                        self.scroll_offset = 0;
                        debug!("Z-key: visible_len={} populated={} detail_view={}", 
                            self.visible_len, populated_raw, detail_view);
                    }
                    keyboard::Key::Character("=") => {
                        self.visible_len = (self.visible_len / 2).max(10);
                    }
                    keyboard::Key::Character("-") => {
    self.visible_len = (self.visible_len * 2).min(self.history_len);
}
                    keyboard::Key::Character("h")
                    | keyboard::Key::Character("H") => {
                        self.show_info = !self.show_info;
                    }
                    keyboard::Key::Named(keyboard::key::Named::F1) => {
                        self.show_info = !self.show_info;
                    }
                    keyboard::Key::Named(keyboard::key::Named::ArrowLeft)
                    | keyboard::Key::Character("j")
                    | keyboard::Key::Character("J") => {
                        self.scroll_offset = (self.scroll_offset + (self.visible_len / 10).max(1)).min(self.history_len.saturating_sub(self.visible_len));
                    }
                    keyboard::Key::Named(keyboard::key::Named::ArrowRight)
                    | keyboard::Key::Character("k")
                    | keyboard::Key::Character("K") => {
                        self.scroll_offset = self
                            .scroll_offset
                            .saturating_sub((self.visible_len / 10).max(1));
                    }
                    
keyboard::Key::Character("<") | keyboard::Key::Character(",") => {
    self.refresh_interval = (self.refresh_interval / 2).max(self.daemon_interval);
}
keyboard::Key::Character(">") | keyboard::Key::Character(".") => {
    self.refresh_interval = (self.refresh_interval * 2).min(16000);
}
// --- Stat group visibility toggles (guarded by collected_mask) ---
                    keyboard::Key::Character("1") => {
                        if self.collected_mask & crate::shm::COLLECTED_CPU_MEM != 0 {
                            self.visible_groups[0] = !self.visible_groups[0];
                        }
                    }
                    keyboard::Key::Character("2") => {
                        if self.collected_mask & crate::shm::COLLECTED_IO != 0 {
                            self.visible_groups[1] = !self.visible_groups[1];
                        }
                    }
                    keyboard::Key::Character("3") => {
                        if self.collected_mask & crate::shm::COLLECTED_NET != 0 {
                            self.visible_groups[2] = !self.visible_groups[2];
                        }
                    }
                    keyboard::Key::Character("4") => {
                        if self.collected_mask & crate::shm::COLLECTED_GPU != 0 {
                            self.visible_groups[3] = !self.visible_groups[3];
                        }
                    }
                    keyboard::Key::Character("5") => {
                        if self.collected_mask & crate::shm::COLLECTED_GPU_DETAIL != 0 {
                            self.visible_groups[4] = !self.visible_groups[4];
                        }
                    }
                    _ => {}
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
                } else if !shift_now && self.shift_held {
                    if let Some(was) = self.pre_shift_animations.take()
                        && !self.drag_zoom_occurred
                    {
                        self.animations_enabled = was;
                    }
                    self.zoom_anchor_idx = None;
                    // Drag state is the one thing ViewKey doesn't track, so
                    // dropping the selection has to invalidate its cache here —
                    // otherwise the highlight stays painted after shift is let go.
                    if self.drag_start_x.is_some() || self.drag_current_x.is_some() {
                        self.drag_start_x = None;
                        self.drag_current_x = None;
                        self.drag_cache.clear();
                    }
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
                        mouse::ScrollDelta::Pixels { y, .. } => y / 40.0,
                    };
                    if delta_y.abs() > 0.001 {
                        let (gl, gr) = self.graph_x_bounds.get();
                        let g_w = (gr - gl).max(1.0);
                        let frac = ((self.cursor_position.x - gl) / g_w).clamp(0.0, 1.0);

                        let rfrac = 1.0 - frac;
                        let old_v = self.visible_len as f32;
                        let anchor_tail = self.zoom_anchor_idx.unwrap_or_else(|| {
                            let td = (self.scroll_offset as f32) + rfrac * (old_v - 1.0);
                            self.zoom_anchor_idx = Some(td);
                            td
                        });

                        let mut new_v = if delta_y > 0.0 {
                            (old_v * 0.8).max(10.0)
                        } else {
                            (old_v * 1.25).min(self.history_len as f32)
                        };
                        new_v = new_v.clamp(10.0, self.history_len as f32);

                        let mut new_o = anchor_tail - rfrac * (new_v - 1.0);
                        let max_o = (self.history_len as f32 - new_v).max(0.0);
                        new_o = new_o.clamp(0.0, max_o);

                        let new_v_usize = new_v.round() as usize;
                        let new_o_usize = new_o.round() as usize;
                        if new_v_usize != self.visible_len || new_o_usize != self.scroll_offset {
                            self.visible_len = new_v_usize;
                            self.scroll_offset = new_o_usize;
                        }
                        let actual_anchor = self.scroll_offset as f32
                            + rfrac * (self.visible_len as f32 - 1.0);
                        let drift = (anchor_tail - actual_anchor).round() as isize;
                        if drift != 0 {
                            let max_o = self.history_len.saturating_sub(self.visible_len) as isize;
                            let mut new_o = self.scroll_offset as isize + drift;
                            new_o = new_o.clamp(0, max_o);
                            let new_o_usize = new_o as usize;
                            if new_o_usize != self.scroll_offset {
                                self.scroll_offset = new_o_usize;
                            }
                        }
                        self.zoom_anchor_idx = Some(
                            self.scroll_offset as f32
                                + rfrac * (self.visible_len as f32 - 1.0),
                        );
                    } else {
                        self.zoom_anchor_idx = None;
                    }
                } else {
                    self.zoom_anchor_idx = None;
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
                } else {
                    let (gl, gr) = self.graph_x_bounds.get();
                    let g_w = (gr - gl).max(1.0);
                    let frac = ((self.cursor_position.x - gl) / g_w).clamp(0.0, 1.0);

                    let vl = self.visible_len as f32;
                    let tail_dist = self.scroll_offset as f32 + (1.0 - frac) * (vl - 1.0);

                    let new_vl = (vl * 0.5).max(10.0).min(self.history_len as f32);
                    let mut new_o = tail_dist - 0.5 * (new_vl - 1.0);
                    let max_o = (self.history_len as f32 - new_vl).max(0.0);
                    new_o = new_o.clamp(0.0, max_o);

                    let new_vl_usize = new_vl.round() as usize;
                    let new_o_usize = new_o.round() as usize;
                    if new_vl_usize != self.visible_len || new_o_usize != self.scroll_offset {
                        self.visible_len = new_vl_usize;
                        self.scroll_offset = new_o_usize;
                    }

                    self.zoom_anchor_idx = None;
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
                            let base_scroll_raw = self.scroll_offset
                                + ((1.0 - f_right) * self.visible_len as f32) as usize;
                            let new_scroll_raw = base_scroll_raw + drift; // drift is 1 tick (=1 raw) per tick
                            let new_visible =
                                ((f_right - f_left) * self.visible_len as f32).ceil() as usize;
                            debug!("  computed: base_scroll={} +drift={} => new_scroll={} new_visible={}",
                                base_scroll_raw, drift, new_scroll_raw, new_visible);
                            self.visible_len = new_visible.max(10);
                            self.scroll_offset =
                                new_scroll_raw.min(self.history_len.saturating_sub(self.visible_len));
                            debug!("  AFTER: visible_len={} scroll_offset={}",
                                self.visible_len, self.scroll_offset);
                        }
                    }
                    self.drag_zoom_occurred = true;
                    self.pre_shift_animations = None;
                    self.drag_cache.clear();
                }
            }
            _ => {}
        }
        self.sync_caches(data_changed);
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
            gpu_usage: &self.gpu_usage_hist,
            gpu_mem: &self.gpu_mem_hist,
            gpu_decoder: &self.gpu_decoder_hist,
            gpu_temp: &self.gpu_temp_hist,
            gpu_fan: &self.gpu_fan_hist,
            gpu_power: &self.gpu_power_hist,
            rates: self.current_rates,
            current_gpu: self.current_gpu,
            net_scale: self.net_scale,
            io_scale: self.io_scale,
            gpu_mem_scale: self.gpu_mem_scale,
            gpu_power_scale: self.gpu_power_scale,
            visible_groups: self.visible_groups,
            interval: self.flags.interval_ms(),
            refresh_interval: self.refresh_interval,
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
            time::every(Duration::from_millis(self.refresh_interval)).map(|_| Message::Tick),
            event::listen().map(Message::EventOccurred),
        ])
    }
}

impl GmonApp {
    /// State the cached geometry depends on, as of right now.
    fn current_view_key(&self) -> ViewKey {
        let interval = self.flags.interval_ms();
        let visible_seconds = (self.visible_len as f64 * interval as f64) / 1000.0;
        ViewKey {
            visible_len: self.visible_len,
            scroll_offset: self.scroll_offset,
            is_grid_view: self.is_grid_view,
            show_info: self.show_info,
            animations_enabled: self.animations_enabled,
            visible_groups: self.visible_groups,
            time_mode: self.flags.time_mode,
            interval,
            refresh_interval: self.refresh_interval,
            scales: [
                self.net_scale.to_bits(),
                self.io_scale.to_bits(),
                self.gpu_mem_scale.to_bits(),
                self.gpu_power_scale.to_bits(),
            ],
            clock_bucket: match self.flags.time_mode {
                TimeMode::Rel => 0,
                // Match the resolution `format_absolute_time` actually prints:
                // minutes past a 30min window, centiseconds below it. Under
                // `-T abs` and a short window the labels really do change every
                // frame, and the grid genuinely has to be redrawn.
                TimeMode::Abs => {
                    let now = Local::now();
                    if visible_seconds > 1800.0 {
                        now.timestamp() / 60
                    } else {
                        now.timestamp_millis() / 10
                    }
                }
            },
        }
    }

    /// Invalidate exactly the caches that went stale, and no others.
    ///
    /// A tick where the shm head hasn't moved and nothing was touched clears
    /// nothing at all, which is what lets the compositor skip the frame outright.
    fn sync_caches(&mut self, data_changed: bool) {
        let key = self.current_view_key();
        if key != self.view_key {
            self.view_key = key;
            self.grid_cache.clear();
            self.line_cache.clear();
            self.drag_cache.clear();
        } else if data_changed {
            self.line_cache.clear();
        }
    }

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

    /// Power scale with a smaller minimum (10W) since wattage values are typically small.
    fn update_power_scale(current_scale: f32, current_max: f32) -> f32 {
        let target = current_max * 1.1;
        if target > current_scale {
            return target.max(10.0);
        }
        if target < current_scale * 0.7 {
            return target.max(10.0);
        }
        current_scale
    }
}
