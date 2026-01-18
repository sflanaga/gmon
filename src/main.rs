use iced::widget::canvas::{self, Cache, Canvas, Geometry, Path, Stroke, Text};
use iced::widget::canvas::path::Builder;
use iced::mouse::Cursor;
use iced::{
    executor, Application, Color, Command, Element, Length, Point, Rectangle, Settings,
    Size, Subscription, Theme, time,
};
use std::collections::VecDeque;
use std::time::Duration;
use sysinfo::{System, Networks}; 

const HISTORY_SIZE: usize = 60;
const UPDATE_RATE_MS: u64 = 1000;
const LEFT_PADDING: f32 = 50.0; // Space for the Y-axis labels

pub fn main() -> iced::Result {
    SystemMonitor::run(Settings {
        antialiasing: true,
        ..Settings::default()
    })
}

struct SystemMonitor {
    sys: System,
    networks: Networks,
    cpu_history: VecDeque<f32>,
    mem_history: VecDeque<f32>,
    net_history: VecDeque<f32>,
    disk_history: VecDeque<f32>,
    last_net_bytes: u64,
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
    type Flags = ();

    fn new(_flags: ()) -> (Self, Command<Message>) {
        let mut sys = System::new_all();
        sys.refresh_all();
        let mut networks = Networks::new_with_refreshed_list();
        let _ = networks.refresh_list();

        let mut zeroes = VecDeque::new();
        for _ in 0..HISTORY_SIZE {
            zeroes.push_back(0.0);
        }

        (
            SystemMonitor {
                sys,
                networks,
                cpu_history: zeroes.clone(),
                mem_history: zeroes.clone(),
                net_history: zeroes.clone(),
                disk_history: zeroes.clone(),
                last_net_bytes: 0,
                graph_cache: Cache::default(),
            },
            Command::none(),
        )
    }

    fn title(&self) -> String {
        String::from("Rust System Monitor")
    }

    fn update(&mut self, message: Message) -> Command<Message> {
        match message {
            Message::Tick => {
                self.sys.refresh_cpu();
                self.sys.refresh_memory();
                self.networks.refresh();
                
                let cpu_usage = self.sys.global_cpu_info().cpu_usage();
                Self::push_history(&mut self.cpu_history, cpu_usage);

                let total_mem = self.sys.total_memory() as f32;
                let used_mem = self.sys.used_memory() as f32;
                let mem_pct = if total_mem > 0.0 { (used_mem / total_mem) * 100.0 } else { 0.0 };
                Self::push_history(&mut self.mem_history, mem_pct);

                let current_net_bytes: u64 = self.networks.iter()
                    .map(|(_, data)| data.received() + data.transmitted())
                    .sum();
                let net_diff = current_net_bytes.saturating_sub(self.last_net_bytes);
                Self::push_history(&mut self.net_history, net_diff as f32);
                self.last_net_bytes = current_net_bytes;

                let used_swap = self.sys.used_swap() as f32;
                let total_swap = self.sys.total_swap() as f32;
                let swap_pct = if total_swap > 0.0 { (used_swap / total_swap) * 100.0 } else { 0.0 };
                Self::push_history(&mut self.disk_history, swap_pct);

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
            disk: &self.disk_history,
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
        if buffer.len() > HISTORY_SIZE {
            buffer.pop_front();
        }
    }
}

struct GraphProgram<'a> {
    cpu: &'a VecDeque<f32>,
    mem: &'a VecDeque<f32>,
    net: &'a VecDeque<f32>,
    disk: &'a VecDeque<f32>,
}

impl<'a> canvas::Program<Message> for GraphProgram<'a> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: Cursor, 
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());

        // Background
        frame.fill(&Path::rectangle(Point::ORIGIN, frame.size()), Color::from_rgb8(30, 30, 46));

        let graph_width = bounds.width - LEFT_PADDING - 20.0;
        let graph_height = bounds.height - 60.0;
        let origin = Point::new(LEFT_PADDING, graph_height);

        // Colors
        let cpu_color = Color::from_rgb8(255, 99, 71);   
        let mem_color = Color::from_rgb8(60, 179, 113);  
        let net_color = Color::from_rgb8(100, 149, 237); 
        let disk_color = Color::from_rgb8(255, 215, 0);  

        // --- DRAW Y-AXIS TICKS ---
        let num_ticks = (graph_height / 60.0).clamp(4.0, 10.0) as usize;
        for i in 0..num_ticks {
            let ratio = i as f32 / (num_ticks - 1) as f32;
            let y = graph_height - (ratio * graph_height);
            let value = ratio * 100.0;

            // Tick Line
            let tick_path = Path::line(Point::new(LEFT_PADDING - 5.0, y), Point::new(LEFT_PADDING, y));
            frame.stroke(&tick_path, Stroke::default().with_color(Color::from_rgb(0.5, 0.5, 0.5)).with_width(1.0));

            // Tick Label
            frame.fill_text(Text {
                content: format!("{:.0}%", value),
                position: Point::new(5.0, y - 7.0),
                color: Color::WHITE,
                size: 12.0.into(),
                ..Text::default()
            });
        }

        // --- DRAW DATA LINES ---
        let net_max = self.net.iter().cloned().fold(1.0, f32::max);
        
        let mut draw_line = |data: &VecDeque<f32>, color: Color, max_scale: f32| {
            let step = graph_width / (HISTORY_SIZE as f32);
            let mut builder = Builder::new();
            
            for (i, &val) in data.iter().enumerate() {
                let x = LEFT_PADDING + (i as f32 * step);
                let normalized = (val / max_scale).min(1.0);
                let y = graph_height - (normalized * graph_height); 
                
                if i == 0 { builder.move_to(Point::new(x, y)); }
                else { builder.line_to(Point::new(x, y)); }
            }
            frame.stroke(&builder.build(), Stroke::default().with_color(color).with_width(2.0));
        };

        draw_line(self.cpu, cpu_color, 100.0);
        draw_line(self.mem, mem_color, 100.0);
        draw_line(self.disk, disk_color, 100.0); 
        draw_line(self.net, net_color, net_max); 

        // --- BOTTOM LEGEND ---
        let legend_y = bounds.height - 30.0;
        let mut draw_legend_item = |label: &str, color: Color, x_pos: f32| {
            frame.fill(&Path::rectangle(Point::new(x_pos, legend_y), Size::new(12.0, 12.0)), color);
            frame.fill_text(Text {
                content: label.to_string(),
                position: Point::new(x_pos + 18.0, legend_y - 2.0),
                color: Color::WHITE,
                size: 14.0.into(),
                ..Text::default()
            });
        };

        draw_legend_item("CPU", cpu_color, LEFT_PADDING);
        draw_legend_item("Mem", mem_color, LEFT_PADDING + 80.0);
        draw_legend_item("Swap", disk_color, LEFT_PADDING + 160.0);
        draw_legend_item("Net", net_color, LEFT_PADDING + 250.0);

        vec![frame.into_geometry()]
    }
}
