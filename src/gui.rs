use iced::widget::canvas::{Cache, Canvas};
use iced::{
    event, executor, keyboard, time, window, Application, Command, Element, Event, Length,
    Settings, Subscription,
};
use std::collections::VecDeque;
use std::time::Duration;

use crate::cli::Cli;
use crate::metrics::SystemSampler;
use crate::render::GraphProgram;

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    EventOccurred(Event),
}

pub fn run(args: Cli) -> iced::Result {
    SystemMonitor::run(Settings {
        antialiasing: true,
        flags: args,
        ..Settings::default()
    })
}

struct SystemMonitor {
    sampler: SystemSampler,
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

    // Render caches
    grid_cache: Cache,
    line_cache: Cache,
}

impl Application for SystemMonitor {
    type Executor = executor::Default;
    type Message = Message;
    type Theme = iced::Theme;
    type Flags = Cli;

    fn new(flags: Cli) -> (Self, Command<Message>) {
        let history_len = flags.history_samples();
        let mut zeroes = VecDeque::new();
        for _ in 0..history_len {
            zeroes.push_back(0.0);
        }

        let sampler = SystemSampler::new(flags.interval, &flags.net_source, &flags.io_source);

        let info_text = format!(
            "Keyboard Shortcuts:\n\
             \n\
             Q             Quit\n\
             S             Toggle Grid/Stack View\n\
             A             Toggle Animation (Pause/Resume)\n\
             F             Toggle Fullscreen\n\
             I / ? / F1    Toggle this Info Overlay\n\
             + / -         Zoom In/Out (visible history)\n\
             Left / J      Scroll History Backward\n\
             Right / K     Scroll History Forward\n\
             \n\
             Monitoring:\n\
             \n\
             Interval      {} ms\n\
             History       {} samples ({})\n\
             Net source    {}\n\
             IO source     {}",
            flags.interval,
            history_len,
            flags.history,
            sampler.net_source_name().unwrap_or("all".into()),
            sampler.io_source_name().unwrap_or("auto".into()),
        );

        (
            SystemMonitor {
                sampler,
                history_len,
                visible_len: 60,
                scroll_offset: 0,
                is_grid_view: false,
                is_fullscreen: false,
                animations_enabled: true,
                show_info: false,
                info_text,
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
                is_visible: true,
                flags,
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
                let s = self.sampler.sample();

                Self::push_hist(&mut self.cpu_hist, s.cpu_usage, self.history_len);
                Self::push_hist(&mut self.mem_hist, s.mem_usage, self.history_len);
                Self::push_hist(&mut self.net_down_hist, s.net_rx_rate, self.history_len);
                Self::push_hist(&mut self.net_up_hist, s.net_tx_rate, self.history_len);
                Self::push_hist(&mut self.io_read_hist, s.io_read_rate, self.history_len);
                Self::push_hist(&mut self.io_write_hist, s.io_write_rate, self.history_len);

                self.current_rates = [
                    s.net_rx_rate,
                    s.net_tx_rate,
                    s.io_read_rate,
                    s.io_write_rate,
                ];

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
                        self.visible_len = (self.visible_len * 2).min(self.history_len);
                        needs_clear = true;
                    }
                    keyboard::Key::Character("i")
                    | keyboard::Key::Character("I")
                    | keyboard::Key::Character("?") => {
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
