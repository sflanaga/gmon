use chrono::Local;
use iced::mouse::Cursor;
use iced::widget::canvas::path::Builder;
use iced::widget::canvas::{self, Cache, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Size};
use log::debug;
use std::cell::Cell;
use std::collections::VecDeque;

use crate::cli::TimeMode;
use crate::gui::Message;

// Layout Constants
pub const PADDING: f32 = 20.0;
pub const BOTTOM_LEGEND_HEIGHT: f32 = 120.0;
pub const AXIS_PAD: f32 = 8.0;

/// Estimate rendered text width from character count and font size.
/// Uses ~0.6 average character width ratio for default sans-serif.
pub fn estimate_text_width(text: &str, font_size: f32) -> f32 {
    text.len() as f32 * font_size * 0.6
}

/// Compute the max label width across all tick marks for a given axis scale.
pub fn axis_label_max_width(max_val: f32, font_size: f32) -> f32 {
    (0..=4)
        .map(|i| {
            let txt = if max_val == 100.0 {
                format!("{}%", i * 25)
            } else {
                format_short_unit((i as f32 / 4.0) * max_val)
            };
            estimate_text_width(&txt, font_size)
        })
        .fold(0.0_f32, |a, b| a.max(b))
}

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
    pub show_info: bool,
    pub info_text: &'a str,
    pub drag_highlight: Option<(f32, f32)>,
    pub drag_cache: &'a Cache,
    pub graph_x_bounds: &'a Cell<(f32, f32)>,
    pub time_mode: TimeMode,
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

        let font_size: f32 = 10.0;
        let pct_w = axis_label_max_width(100.0, font_size);
        let net_w = axis_label_max_width(max_n, font_size);
        let io_w = axis_label_max_width(max_i, font_size);

        let mut grid_layout = Vec::new();
        // Computed layout widths depend on view mode
        let left_axis_w;
        if self.is_grid_view {
            // Grid: left panels have left axes; right-bottom has a right axis.
            // The column gap must fit the right-column's left axis labels.
            let left_col_label_w = pct_w.max(net_w);
            left_axis_w = left_col_label_w + AXIS_PAD * 2.0;
            let col_gap = pct_w + AXIS_PAD * 2.0;
            let right_axis_w = io_w + AXIS_PAD * 2.0;

            debug!(
                "grid layout: left_axis_w={:.1} col_gap={:.1} right_axis_w={:.1} (pct_w={:.1} net_w={:.1} io_w={:.1})",
                left_axis_w, col_gap, right_axis_w, pct_w, net_w, io_w
            );

            let usable_w =
                bounds.width - (PADDING * 2.0) - left_axis_w - col_gap - right_axis_w;
            let cell_w = usable_w / 2.0;
            let cell_h = (bounds.height - BOTTOM_LEGEND_HEIGHT - PADDING * 3.0) / 2.0;

            grid_layout.push((
                Rectangle {
                    x: PADDING + left_axis_w,
                    y: PADDING,
                    width: cell_w,
                    height: cell_h,
                },
                "CPU (%)",
                vec![(true, 100.0, c_cpu, 0.0)],
            ));
            grid_layout.push((
                Rectangle {
                    x: PADDING + left_axis_w,
                    y: PADDING * 2.0 + cell_h,
                    width: cell_w,
                    height: cell_h,
                },
                "NETWORK",
                vec![(true, max_n, c_nd, 0.0)],
            ));

            let right_x = PADDING + left_axis_w + cell_w + col_gap;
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
            // Single view: left has %, right has net + IO side by side
            left_axis_w = pct_w + AXIS_PAD * 2.0;
            let io_offset = net_w + AXIS_PAD;
            let right_axis_w = AXIS_PAD + net_w + AXIS_PAD + io_w + AXIS_PAD;

            debug!(
                "single layout: left_axis_w={:.1} right_axis_w={:.1} io_offset={:.1} (pct_w={:.1} net_w={:.1} io_w={:.1})",
                left_axis_w, right_axis_w, io_offset, pct_w, net_w, io_w
            );

            let graph_rect = Rectangle {
                x: PADDING + left_axis_w,
                y: PADDING,
                width: bounds.width - (PADDING * 2.0) - left_axis_w - right_axis_w,
                height: bounds.height - (PADDING * 2.0) - BOTTOM_LEGEND_HEIGHT,
            };
            grid_layout.push((
                graph_rect,
                "",
                vec![
                    (true, 100.0, Color::WHITE, 0.0),
                    (false, max_n, c_nd, 0.0),
                    (false, max_i, c_ir, io_offset),
                ],
            ));
        }

        let grid_geom = self.grid_cache.draw(renderer, bounds.size(), |frame| {
            let r0 = &grid_layout[0].0;
            self.graph_x_bounds.set((r0.x, r0.x + r0.width));
            frame.fill(
                &Path::rectangle(Point::ORIGIN, frame.size()),
                Color::from_rgb8(15, 15, 20),
            );
            
            // Calculate time values considering zoom and scroll offset
            let total_visible_seconds = (self.visible_len as f64 * self.interval as f64) / 1000.0;
            let scroll_seconds = (self.scroll_offset as f64 * self.interval as f64) / 1000.0;
            let now = Local::now();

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
                        let tw = estimate_text_width(&txt, font_size);
                        let x_pos = if *is_left {
                            rect.x - AXIS_PAD - tw - offset
                        } else {
                            rect.x + rect.width + AXIS_PAD + offset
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
                    
                    let time_val = scroll_seconds + (total_visible_seconds * (1.0 - ratio as f64));
                    
                    let label = format_time_label(time_val, total_visible_seconds, self.time_mode, &now);
                    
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
                let pixel_w = (r.width.ceil() as usize).max(1);
                for (h, c, mv) in data {
                    if h.len() < 2 {
                        continue;
                    }
                    let mut stroke_builder = Builder::new();
                    let mut line_points: Vec<Point> = Vec::new();

                    if h.len() <= pixel_w {
                        let step = r.width / (h.len() as f32 - 1.0);
                        for (i, &v) in h.iter().enumerate() {
                            let y = (r.y + r.height) - ((v / mv).clamp(0.0, 1.0) * r.height);
                            let x = r.x + i as f32 * step;
                            let pt = Point::new(x, y);
                            line_points.push(pt);
                            if i == 0 {
                                stroke_builder.move_to(pt);
                            } else {
                                stroke_builder.line_to(pt);
                            }
                        }
                    } else {
                        let bins = pixel_w;
                        let samples_per_bin = h.len() as f64 / bins as f64;
                        for bin in 0..bins {
                            let src_start = (bin as f64 * samples_per_bin) as usize;
                            let src_end = (((bin + 1) as f64 * samples_per_bin) as usize).min(h.len());
                            let slice = &h[src_start..src_end];
                            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
                            for &v in slice {
                                if v < lo {
                                    lo = v;
                                }
                                if v > hi {
                                    hi = v;
                                }
                            }
                            let x = r.x + bin as f32;
                            let y_hi = (r.y + r.height) - ((hi / mv).clamp(0.0, 1.0) * r.height);
                            let y_lo = (r.y + r.height) - ((lo / mv).clamp(0.0, 1.0) * r.height);

                            let pt_hi = Point::new(x, y_hi);
                            line_points.push(pt_hi);

                            if bin == 0 {
                                stroke_builder.move_to(pt_hi);
                            } else {
                                stroke_builder.line_to(pt_hi);
                            }
                            if (y_hi - y_lo).abs() > 0.5 {
                                stroke_builder.line_to(Point::new(x, y_lo));
                                stroke_builder.line_to(pt_hi);
                            }
                        }
                    }

                    if line_points.len() >= 2 {
                        let mut fill_builder = Builder::new();
                        // Outline the line
                        fill_builder.move_to(line_points[0]);
                        for pt in line_points.iter().skip(1) {
                            fill_builder.line_to(*pt);
                        }
                        // Close to baseline to create area fill
                        let last = *line_points.last().unwrap();
                        let first = line_points[0];
                        let base_y = r.y + r.height;
                        fill_builder.line_to(Point::new(last.x, base_y));
                        fill_builder.line_to(Point::new(first.x, base_y));
                        fill_builder.close();

                        let mut fill_color = c;
                        fill_color.a = 0.12;
                        frame.fill(&fill_builder.build(), fill_color);

                        frame.stroke(&stroke_builder.build(), Stroke::default().with_color(c).with_width(1.8));
                    }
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
            let lx = PADDING + left_axis_w;
            let ly1 = bounds.height - BOTTOM_LEGEND_HEIGHT + 40.0;
            let col_w = (bounds.width - (PADDING * 2.0)) / 3.0;
            let mut draw_legend = |label: &str, color: Color, x: f32, y: f32| {
                frame.fill(
                    &Path::rectangle(Point::new(x, y), Size::new(12.0, 12.0)),
                    color,
                );
                frame.fill_text(Text {
                    content: label.to_string(),
                    position: Point::new(x + 18.0, y - 2.0),
                    color: Color::WHITE,
                    size: 12.0.into(),
                    ..Text::default()
                });
            };
            draw_legend("CPU", c_cpu, lx, ly1);
            draw_legend("Mem", c_mem, lx, ly1 + 25.0);
            draw_legend("Net Down", c_nd, lx + col_w, ly1);
            draw_legend("Net Up", c_nu, lx + col_w, ly1 + 25.0);
            draw_legend("IO Read", c_ir, lx + col_w * 2.0, ly1);
            draw_legend("IO Write", c_iw, lx + col_w * 2.0, ly1 + 25.0);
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
                lx,
                ly1 + 25.0,
            );
            draw_val(
                format_throughput(self.rates.first().copied().unwrap_or(0.0)),
                lx + col_w,
                ly1,
            );
            draw_val(
                format_throughput(*self.rates.get(1).unwrap_or(&0.0)),
                lx + col_w,
                ly1 + 25.0,
            );
            draw_val(
                format_throughput(*self.rates.get(2).unwrap_or(&0.0)),
                lx + col_w * 2.0,
                ly1,
            );
            draw_val(
                format_throughput(*self.rates.get(3).unwrap_or(&0.0)),
                lx + col_w * 2.0,
                ly1 + 25.0,
            );

            if !self.animations_enabled {
                frame.fill_text(Text {
                    content: "PAUSED".to_string(),
                    position: Point::new(bounds.width - 100.0, PADDING + 10.0),
                    color: Color::from_rgb(1.0, 0.5, 0.0),
                    size: 18.0.into(),
                    ..Text::default()
                });
            }

            let total_visible_seconds = (self.visible_len as f64 * self.interval as f64) / 1000.0;
            let scroll_seconds = (self.scroll_offset as f64 * self.interval as f64) / 1000.0;
            let zoom_text = format!("Zoom: {}", format_duration_simple(total_visible_seconds));
            frame.fill_text(Text {
                content: zoom_text,
                position: Point::new(lx, ly1 + 50.0),
                color: Color::from_rgb8(150, 255, 150),
                size: 12.0.into(),
                ..Text::default()
            });
            if scroll_seconds > 0.001 {
                let offset_text = format!("Offset: -{}", format_duration_simple(scroll_seconds));
                frame.fill_text(Text {
                    content: offset_text,
                    position: Point::new(lx + 120.0, ly1 + 50.0),
                    color: Color::from_rgb8(255, 200, 100),
                    size: 12.0.into(),
                    ..Text::default()
                });
            }

            if self.show_info {
                // Darken the entire view to reduce interference from underlying content.
                frame.fill(
                    &Path::rectangle(Point::ORIGIN, frame.size()),
                    Color::from_rgba(0.0, 0.0, 0.0, 0.7),
                );

                // Measure text extents to size the help box and center it.
                let title = "Keyboard Shortcuts & Info";
                let title_size = 18.0;
                let body_size = 14.0;
                let mut line_spacing = 20.0;
                let outer_pad = 16.0;
                let mut hpad = 24.0;
                let vpad_top = 20.0;
                let title_gap = 20.0;
                let vpad_bottom = 20.0;
                let lines: Vec<&str> = self.info_text.lines().collect();

                let title_w = estimate_text_width(title, title_size);
                let max_line_w = lines
                    .iter()
                    .map(|l| estimate_text_width(l.trim_start(), body_size))
                    .fold(0.0_f32, f32::max);
                let text_w = title_w.max(max_line_w);

                let max_w = (bounds.width - outer_pad * 2.0).max(60.0);
                let max_h = (bounds.height - outer_pad * 2.0).max(60.0);

                // Width: based on text plus padding, constrained to view.
                let mut box_w = text_w + hpad * 2.0;
                if box_w > max_w {
                    hpad = ((max_w - text_w).max(12.0)) / 2.0;
                    box_w = text_w + hpad * 2.0;
                }

                // Height: title + gap + lines * spacing + padding, constrained to view.
                let lines_count = lines.len().max(1) as f32;
                let mut box_h = vpad_top + title_size + title_gap + lines_count * line_spacing + vpad_bottom;
                if box_h > max_h {
                    let usable = (max_h - (vpad_top + title_size + title_gap + vpad_bottom)).max(10.0);
                    line_spacing = (usable / lines_count).clamp(12.0, line_spacing);
                    box_h = vpad_top + title_size + title_gap + lines_count * line_spacing + vpad_bottom;
                }

                let box_x = ((bounds.width - box_w) / 2.0).max(outer_pad);
                let box_y = ((bounds.height - box_h) / 2.0).max(outer_pad);

                frame.fill(
                    &Path::rectangle(Point::new(box_x, box_y), Size::new(box_w, box_h)),
                    Color::from_rgba(15.0 / 255.0, 15.0 / 255.0, 25.0 / 255.0, 0.92),
                );
                frame.stroke(
                    &Path::rectangle(Point::new(box_x, box_y), Size::new(box_w, box_h)),
                    Stroke::default()
                        .with_color(Color::from_rgb8(120, 140, 180))
                        .with_width(1.6),
                );

                frame.fill_text(Text {
                    content: title.into(),
                    position: Point::new(box_x + hpad, box_y + vpad_top + title_size),
                    color: Color::from_rgb8(210, 230, 255),
                    size: title_size.into(),
                    ..Text::default()
                });

                let mut line_y = box_y + vpad_top + title_size + title_gap;
                for line in lines {
                    frame.fill_text(Text {
                        content: line.trim_start().to_string(),
                        position: Point::new(box_x + hpad, line_y),
                        color: Color::from_rgb8(220, 220, 230),
                        size: body_size.into(),
                        ..Text::default()
                    });
                    line_y += line_spacing;
                }
            }
        });
        let drag_geom = self.drag_cache.draw(renderer, bounds.size(), |frame| {
            if let Some((x1, x2)) = self.drag_highlight {
                let left = x1.min(x2);
                let right = x1.max(x2);
                let sel_top = PADDING;
                let sel_bottom = bounds.height - PADDING - BOTTOM_LEGEND_HEIGHT;
                frame.fill(
                    &Path::rectangle(
                        Point::new(left, sel_top),
                        Size::new(right - left, sel_bottom - sel_top),
                    ),
                    Color::from_rgba(60.0 / 255.0, 120.0 / 255.0, 1.0, 0.15),
                );
                frame.stroke(
                    &Path::line(Point::new(left, sel_top), Point::new(left, sel_bottom)),
                    Stroke::default()
                        .with_color(Color::from_rgba(100.0 / 255.0, 180.0 / 255.0, 1.0, 0.8))
                        .with_width(1.5),
                );
                frame.stroke(
                    &Path::line(Point::new(right, sel_top), Point::new(right, sel_bottom)),
                    Stroke::default()
                        .with_color(Color::from_rgba(100.0 / 255.0, 180.0 / 255.0, 1.0, 0.8))
                        .with_width(1.5),
                );
            }
        });
        vec![grid_geom, line_geom, drag_geom]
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

/// Format a time axis label based on mode and visible span.
fn format_time_label(
    secs_ago: f64,
    total_visible_secs: f64,
    mode: TimeMode,
    now: &chrono::DateTime<Local>,
) -> String {
    match mode {
        TimeMode::Rel => format_relative_time(secs_ago, total_visible_secs),
        TimeMode::Abs => format_absolute_time(secs_ago, total_visible_secs, now),
    }
}

/// Relative mode: smart formatting based on visible time span.
///   < 10s  →  -X.XXs
///  10s–2m  →  -X.Xs
///  2m–10m  →  -Xm XXs
/// 10m–1h   →  -Xm
///  ≥ 1h    →  -Xh XXm
fn format_relative_time(secs_ago: f64, total_visible_secs: f64) -> String {
    if secs_ago.abs() < 0.005 {
        return "0s".into();
    }
    if total_visible_secs < 10.0 {
        format!("-{:.2}s", secs_ago)
    } else if total_visible_secs < 120.0 {
        format!("-{:.1}s", secs_ago)
    } else if total_visible_secs < 600.0 {
        let m = (secs_ago / 60.0).floor() as u32;
        let s = (secs_ago % 60.0).round() as u32;
        if m == 0 {
            format!("-{}s", s)
        } else {
            format!("-{}m {:02}s", m, s)
        }
    } else if total_visible_secs < 3600.0 {
        let m = (secs_ago / 60.0).round() as u32;
        format!("-{}m", m)
    } else {
        let h = (secs_ago / 3600.0).floor() as u32;
        let m = ((secs_ago % 3600.0) / 60.0).round() as u32;
        if h == 0 {
            format!("-{}m", m)
        } else {
            format!("-{}h {:02}m", h, m)
        }
    }
}

/// Absolute mode: wall-clock time.
///  ≤ 30min visible  →  mm:ss.xx  (xx = centiseconds)
///  > 30min visible  →  hh:mm
fn format_absolute_time(
    secs_ago: f64,
    total_visible_secs: f64,
    now: &chrono::DateTime<Local>,
) -> String {
    use chrono::Timelike;
    let t = *now - chrono::Duration::milliseconds((secs_ago * 1000.0) as i64);
    if total_visible_secs > 1800.0 {
        format!("{:02}:{:02}", t.hour(), t.minute())
    } else {
        let centis = t.timestamp_subsec_millis() / 10;
        format!("{:02}:{:02}.{:02}", t.minute(), t.second(), centis)
    }
}

fn format_duration_simple(secs: f64) -> String {
    if secs < 60.0 {
        format!("{:.1}s", secs)
    } else if secs < 3600.0 {
        let m = (secs / 60.0).floor();
        let s = (secs % 60.0).round();
        if s == 0.0 {
            format!("{:.0}m", m)
        } else {
            format!("{:.0}m {:.0}s", m, s)
        }
    } else {
        let h = (secs / 3600.0).floor();
        let m = ((secs % 3600.0) / 60.0).round();
        if m == 0.0 {
            format!("{:.0}h", h)
        } else {
            format!("{:.0}h {:.0}m", h, m)
        }
    }
}
