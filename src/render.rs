use iced::mouse::Cursor;
use iced::widget::canvas::path::Builder;
use iced::widget::canvas::{self, Cache, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Size};
use std::collections::VecDeque;

use crate::gui::Message;

// Layout Constants
pub const PADDING: f32 = 20.0;
pub const LEFT_AXIS_WIDTH: f32 = 60.0;
pub const RIGHT_AXIS_WIDTH: f32 = 80.0;
pub const COLUMN_GAP: f32 = 60.0;
pub const BOTTOM_LEGEND_HEIGHT: f32 = 120.0;

pub struct GraphProgram<'a> {
    pub cpu: &'a VecDeque<f32>,
    pub mem: &'a VecDeque<f32>,
    pub net_down: &'a VecDeque<f32>,
    pub net_up: &'a VecDeque<f32>,
    pub io_read: &'a VecDeque<f32>,
    pub io_write: &'a VecDeque<f32>,
    pub rates: [f32; 4],
    pub net_scale: f32,
    pub io_scale: f32,
    pub interval: u64,
    pub scroll_offset: usize,
    pub is_grid_view: bool,
    pub visible_len: usize,
    pub grid_cache: &'a Cache,
    pub line_cache: &'a Cache,
    pub animations_enabled: bool,
}

impl<'a> canvas::Program<Message> for GraphProgram<'a> {
    type State = ();
    fn draw(
        &self,
        _st: &Self::State,
        renderer: &iced::Renderer,
        _th: &iced::Theme,
        bounds: Rectangle,
        _cu: Cursor,
    ) -> Vec<Geometry> {
        let c_cpu = Color::from_rgb8(255, 80, 80);
        let c_mem = Color::from_rgb8(208, 128, 255);
        let c_nd = Color::from_rgb8(0, 255, 255);
        let c_nu = Color::from_rgb8(50, 100, 255);
        let c_ir = Color::from_rgb8(255, 255, 0);
        let c_iw = Color::from_rgb8(255, 180, 0);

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
            
            // Calculate time values considering zoom and scroll offset
            let total_visible_seconds = (self.visible_len as f64 * self.interval as f64) / 1000.0;
            let scroll_seconds = (self.scroll_offset as f64 * self.interval as f64) / 1000.0;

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

                let time_steps = 5;
                for i in 0..=time_steps {
                    let ratio = i as f32 / time_steps as f32;
                    let x = rect.x + (rect.width * ratio);
                    
                    // Time Calculation:
                    // Right edge (ratio=1.0) = scroll_seconds ago
                    // Left edge (ratio=0.0) = scroll_seconds + total_visible_seconds ago
                    let time_val = scroll_seconds + (total_visible_seconds * (1.0 - ratio as f64));
                    
                    let label = if time_val < 0.5 {
                        "0s".to_string()
                    } else {
                        format!("-{:.0}s", time_val)
                    };
                    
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

pub fn format_throughput(b: f32) -> String {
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

pub fn format_short_unit(v: f32) -> String {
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
