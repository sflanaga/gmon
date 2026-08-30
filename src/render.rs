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
pub const BOTTOM_LEGEND_HEIGHT: f32 = 140.0;
pub const AXIS_PAD: f32 = 8.0;
pub const INFO_UI_DIM_FACTOR: f32 = 0.65;
pub const INFO_VEIL_ALPHA: f32 = 0.55;
pub const INFO_PANEL_ALPHA: f32 = 0.88;

// ── Colour palette ──────────────────────────────────────────────────────────
// System
pub const C_CPU: Color  = Color { r: 1.0, g: 0.31, b: 0.31, a: 1.0 };   // Red
pub const C_MEM: Color  = Color { r: 0.82, g: 0.50, b: 1.0,  a: 1.0 };  // Purple
pub const C_ND:  Color  = Color { r: 0.0, g: 1.0, b: 1.0, a: 1.0 };     // Cyan
pub const C_NU:  Color  = Color { r: 0.20, g: 0.39, b: 1.0, a: 1.0 };   // Blue
pub const C_IR:  Color  = Color { r: 1.0, g: 1.0, b: 0.0, a: 1.0 };     // Yellow
pub const C_IW:  Color  = Color { r: 1.0, g: 0.71, b: 0.0, a: 1.0 };    // Orange
// GPU
pub const C_GPU:     Color = Color { r: 0.0, g: 0.86, b: 0.39, a: 1.0 }; // Green
pub const C_GPU_MEM: Color = Color { r: 1.0, g: 0.39, b: 0.78, a: 1.0 }; // Pink
pub const C_DECODER: Color = Color { r: 0.0, g: 0.78, b: 0.71, a: 1.0 }; // Teal
pub const C_TEMP:    Color = Color { r: 1.0, g: 0.47, b: 0.24, a: 1.0 }; // Warm orange
pub const C_FAN:     Color = Color { r: 0.39, g: 0.71, b: 1.0, a: 1.0 }; // Light blue
pub const C_POWER:   Color = Color { r: 0.71, g: 1.0, b: 0.0,  a: 1.0 }; // Lime

/// Estimate rendered text width from character count and font size.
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

fn fade_overlay_ui(color: Color, show_info: bool) -> Color {
    if show_info {
        Color {
            r: color.r * INFO_UI_DIM_FACTOR,
            g: color.g * INFO_UI_DIM_FACTOR,
            b: color.b * INFO_UI_DIM_FACTOR,
            ..color
        }
    } else {
        color
    }
}

pub struct GraphProgram<'a> {
    // System history
    pub cpu: &'a VecDeque<f32>,
    pub mem: &'a VecDeque<f32>,
    pub net_down: &'a VecDeque<f32>,
    pub net_up: &'a VecDeque<f32>,
    pub io_read: &'a VecDeque<f32>,
    pub io_write: &'a VecDeque<f32>,
    // GPU history
    pub gpu_usage: &'a VecDeque<f32>,
    pub gpu_mem: &'a VecDeque<f32>,
    pub gpu_decoder: &'a VecDeque<f32>,
    pub gpu_temp: &'a VecDeque<f32>,
    pub gpu_fan: &'a VecDeque<f32>,
    pub gpu_power: &'a VecDeque<f32>,
    // Current values for legend
    pub rates: [f32; 4],
    pub current_gpu: [f32; 6],
    // Scales
    pub net_scale: f32,
    pub io_scale: f32,
    pub gpu_mem_scale: f32,
    pub gpu_power_scale: f32,
    // Visibility: 0=CPU/Mem, 1=IO, 2=Net, 3=GPU, 4=GPU Detail
    pub visible_groups: [bool; 5],
    // Misc
    pub interval: u64,
    pub refresh_interval: u64,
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
        let vis = self.visible_groups;
        let max_n = self.net_scale;
        let max_i = self.io_scale;
        let max_gm = self.gpu_mem_scale;
        let max_gp = self.gpu_power_scale;
        let ui_color = |color| fade_overlay_ui(color, self.show_info);

        let font_size: f32 = 10.0;
        let pct_w = axis_label_max_width(100.0, font_size);
        let net_w = axis_label_max_width(max_n, font_size);
        let io_w  = axis_label_max_width(max_i, font_size);
        let gm_w  = axis_label_max_width(max_gm, font_size);
        let gp_w  = axis_label_max_width(max_gp, font_size);

        // grid_layout: Vec<(rect, title, axes_vec)>
        //   axes entry: (is_left, max_val, colour, offset_from_edge)
        let mut grid_layout: Vec<(Rectangle, &str, Vec<(bool, f32, Color, f32)>)> = Vec::new();

        let left_axis_w;

        if self.is_grid_view {
            // ── Dynamic grid: one panel per visible group ──────────
            let visible_indices: Vec<usize> = (0..5).filter(|&i| vis[i]).collect();
            let n = visible_indices.len().max(1);
            let cols = match n { 1 => 1, 2 => 2, 3 | 4 => 2, _ => 3 };
            let rows = n.div_ceil(cols);

            let gap = 10.0;
            let usable_w = bounds.width - PADDING * 2.0;
            let usable_h = bounds.height - BOTTOM_LEGEND_HEIGHT - PADDING * 2.0;
            let cell_w = (usable_w - gap * (cols as f32 - 1.0).max(0.0)) / cols as f32;
            let cell_h = (usable_h - gap * (rows as f32 - 1.0).max(0.0)) / rows as f32;

            // We'll set left_axis_w to the max across panels for the graph_x_bounds reference
            let mut max_panel_left = 0.0_f32;

            for (idx, &group) in visible_indices.iter().enumerate() {
                let col = idx % cols;
                let row = idx / cols;
                let cell_x = PADDING + (cell_w + gap) * col as f32;
                let cell_y = PADDING + (cell_h + gap) * row as f32;

                let (title, axes): (&str, Vec<(bool, f32, Color, f32)>) = match group {
                    0 => ("CPU / MEM", vec![(true, 100.0, Color::WHITE, 0.0)]),
                    1 => ("DISK IO",   vec![(true, max_i, C_IR, 0.0)]),
                    2 => ("NETWORK",   vec![(true, max_n, C_ND, 0.0)]),
                    3 => ("GPU",       vec![(true, 100.0, Color::WHITE, 0.0), (false, max_gm, C_GPU_MEM, 0.0)]),
                    4 => ("GPU DETAIL", vec![(true, 100.0, Color::WHITE, 0.0), (false, max_gp, C_POWER, 0.0)]),
                    _ => unreachable!(),
                };

                let panel_left_w = axes.iter()
                    .filter(|(l, _, _, _)| *l)
                    .map(|(_, mv, _, _)| axis_label_max_width(*mv, font_size))
                    .fold(0.0_f32, f32::max)
                    + AXIS_PAD * 2.0;
                let panel_right_w = {
                    let w = axes.iter()
                        .filter(|(l, _, _, _)| !*l)
                        .map(|(_, mv, _, _)| axis_label_max_width(*mv, font_size))
                        .fold(0.0_f32, f32::max);
                    if w > 0.0 { w + AXIS_PAD * 2.0 } else { 0.0 }
                };

                if panel_left_w > max_panel_left { max_panel_left = panel_left_w; }

                let rect = Rectangle {
                    x: cell_x + panel_left_w,
                    y: cell_y,
                    width: (cell_w - panel_left_w - panel_right_w).max(20.0),
                    height: cell_h,
                };
                grid_layout.push((rect, title, axes));
            }
            left_axis_w = max_panel_left;
        } else {
            // ── Single overlay view ───────────────────────────────
            // Left axis: % if any percentage group is visible
            let has_pct = vis[0] || vis[3] || vis[4];
            left_axis_w = if has_pct { pct_w + AXIS_PAD * 2.0 } else { AXIS_PAD };

            // Right axes — accumulated from right edge
            let mut right_offset: f32 = 0.0;
            let mut axes = Vec::new();
            if has_pct {
                axes.push((true, 100.0, Color::WHITE, 0.0));
            }
            if vis[2] {
                axes.push((false, max_n, C_ND, right_offset));
                right_offset += net_w + AXIS_PAD;
            }
            if vis[1] {
                axes.push((false, max_i, C_IR, right_offset));
                right_offset += io_w + AXIS_PAD;
            }
            if vis[3] {
                axes.push((false, max_gm, C_GPU_MEM, right_offset));
                right_offset += gm_w + AXIS_PAD;
            }
            if vis[4] {
                axes.push((false, max_gp, C_POWER, right_offset));
                right_offset += gp_w + AXIS_PAD;
            }
            let right_axis_w = right_offset + AXIS_PAD;

            debug!(
                "single layout: left_axis_w={:.1} right_axis_w={:.1} (pct_w={:.1} net_w={:.1} io_w={:.1} gm_w={:.1} gp_w={:.1})",
                left_axis_w, right_axis_w, pct_w, net_w, io_w, gm_w, gp_w
            );

            let graph_rect = Rectangle {
                x: PADDING + left_axis_w,
                y: PADDING,
                width: (bounds.width - PADDING * 2.0 - left_axis_w - right_axis_w).max(20.0),
                height: bounds.height - PADDING * 2.0 - BOTTOM_LEGEND_HEIGHT,
            };
            grid_layout.push((graph_rect, "", axes));
        }

        // Publish the graph's x-extent for the zoom and drag maths in `gui`.
        // This has to sit outside the cached closure: the closure only runs when
        // the grid is actually redrawn, but the bounds are read on every mouse
        // event.
        {
            let fallback_rect = Rectangle {
                x: PADDING + left_axis_w,
                y: PADDING,
                width: (bounds.width - PADDING * 2.0 - left_axis_w).max(20.0),
                height: bounds.height - PADDING * 2.0 - BOTTOM_LEGEND_HEIGHT,
            };
            let r0 = grid_layout.first().map(|(rect, _, _)| rect).unwrap_or(&fallback_rect);
            self.graph_x_bounds.set((r0.x, r0.x + r0.width));
        }

        // ── Grid / axes geometry (cached) ───────────────────────
        let grid_geom = self.grid_cache.draw(renderer, bounds.size(), |frame| {
            frame.fill(
                &Path::rectangle(Point::ORIGIN, frame.size()),
                Color::from_rgb8(15, 15, 20),
            );

            let total_visible_seconds = (self.visible_len as f64 * self.interval as f64) / 1000.0;
            let scroll_seconds = (self.scroll_offset as f64 * self.interval as f64) / 1000.0;
            let now = Local::now();

            for (rect, title, axes) in &grid_layout {
                frame.stroke(
                    &Path::rectangle(Point::new(rect.x, rect.y), rect.size()),
                    Stroke::default().with_color(ui_color(Color::from_rgb8(30, 30, 35))),
                );
                if !title.is_empty() {
                    frame.fill_text(Text {
                        content: title.to_string(),
                        position: Point::new(rect.x + 10.0, rect.y + 10.0),
                        color: ui_color(Color::WHITE),
                        size: 13.0.into(),
                        ..Text::default()
                    });
                }

                for i in 0..=4 {
                    let y = rect.y + (rect.height * (1.0 - i as f32 / 4.0));
                    frame.stroke(
                        &Path::line(Point::new(rect.x, y), Point::new(rect.x + rect.width, y)),
                        Stroke::default().with_color(ui_color(Color::from_rgb8(25, 25, 30))),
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
                            color: ui_color(*col),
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
                        &Path::line(
                            Point::new(x, rect.y + rect.height),
                            Point::new(x, rect.y + rect.height + 5.0),
                        ),
                        Stroke::default().with_color(ui_color(Color::from_rgb8(100, 100, 100))),
                    );

                    frame.fill_text(Text {
                        content: label,
                        position: Point::new(x - 10.0, rect.y + rect.height + 8.0),
                        color: ui_color(Color::from_rgb8(150, 150, 150)),
                        size: 10.0.into(),
                        ..Text::default()
                    });
                }
            }
        });

        // ── Line + legend geometry (cached) ──────────────────────
        let line_geom = self.line_cache.draw(renderer, bounds.size(), |frame| {
            // Copy out only the series that get drawn — a hidden group used to
            // cost a full slice copy anyway. `range` is exact-size, so each
            // visible one is a single sized allocation rather than a grow loop,
            // and `draw_lines` already skips anything shorter than two points.
            let get_slice = |b: &VecDeque<f32>, wanted: bool| -> Vec<f32> {
                if !wanted {
                    return Vec::new();
                }
                let end = b.len().saturating_sub(self.scroll_offset);
                let start = end.saturating_sub(self.visible_len);
                b.range(start..end).copied().collect()
            };
            // System slices
            let d_cpu = get_slice(self.cpu, vis[0]);
            let d_mem = get_slice(self.mem, vis[0]);
            let d_nd  = get_slice(self.net_down, vis[2]);
            let d_nu  = get_slice(self.net_up, vis[2]);
            let d_ir  = get_slice(self.io_read, vis[1]);
            let d_iw  = get_slice(self.io_write, vis[1]);
            // GPU slices
            let d_gpu  = get_slice(self.gpu_usage, vis[3]);
            let d_gm   = get_slice(self.gpu_mem, vis[3]);
            let d_dec  = get_slice(self.gpu_decoder, vis[4]);
            let d_temp = get_slice(self.gpu_temp, vis[4]);
            let d_fan  = get_slice(self.gpu_fan, vis[4]);
            let d_pow  = get_slice(self.gpu_power, vis[4]);

            let mut draw_lines = |r: Rectangle, data: Vec<(&Vec<f32>, Color, f32)>| {
                let pixel_w = (r.width.ceil() as usize).max(1);
                for (h, c, mv) in data {
                    if h.len() < 2 { continue; }
                    let mut stroke_builder = Builder::new();
                    let mut line_points: Vec<Point> = Vec::new();

                    if h.len() <= pixel_w {
                        let step = r.width / (h.len() as f32 - 1.0);
                        for (i, &v) in h.iter().enumerate() {
                            let y = (r.y + r.height) - ((v / mv).clamp(0.0, 1.0) * r.height);
                            let x = r.x + i as f32 * step;
                            let pt = Point::new(x, y);
                            line_points.push(pt);
                            if i == 0 { stroke_builder.move_to(pt); } else { stroke_builder.line_to(pt); }
                        }
                    } else {
                        let bins = pixel_w;
                        let samples_per_bin = h.len() as f64 / bins as f64;
                        for bin in 0..bins {
                            let src_start = (bin as f64 * samples_per_bin) as usize;
                            let src_end = (((bin + 1) as f64 * samples_per_bin) as usize).min(h.len());
                            let slice = &h[src_start..src_end];
                            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
                            #[allow(clippy::possible_missing_else)]
                    for &v in slice {
                        if v < lo { lo = v; }
                        if v > hi { hi = v; }
                    }
                            let x = r.x + bin as f32;
                            let y_hi = (r.y + r.height) - ((hi / mv).clamp(0.0, 1.0) * r.height);
                            let y_lo = (r.y + r.height) - ((lo / mv).clamp(0.0, 1.0) * r.height);
                            let pt_hi = Point::new(x, y_hi);
                            line_points.push(pt_hi);
                            if bin == 0 { stroke_builder.move_to(pt_hi); } else { stroke_builder.line_to(pt_hi); }
                            if (y_hi - y_lo).abs() > 0.5 {
                                stroke_builder.line_to(Point::new(x, y_lo));
                                stroke_builder.line_to(pt_hi);
                            }
                        }
                    }

                    if line_points.len() >= 2 {
                        // The translucent area under each trace is the single most
                        // expensive thing on screen. Each one spans from the trace
                        // down to the baseline, and in the overlay view twelve of
                        // them blend over the same pixels every frame — around 30%
                        // of all CPU in the software rasteriser, nearly all of it in
                        // `source_over`. Grid view gives each group its own rect
                        // with two (or four) series in it, so the overdraw is
                        // bounded and the fill still reads as depth; the overlay
                        // view is where it turns into a wash and costs real frames.
                        if self.is_grid_view {
                            let mut fill_builder = Builder::new();
                            fill_builder.move_to(line_points[0]);
                            for pt in line_points.iter().skip(1) { fill_builder.line_to(*pt); }
                            let last = *line_points.last().unwrap();
                            let first = line_points[0];
                            let base_y = r.y + r.height;
                            fill_builder.line_to(Point::new(last.x, base_y));
                            fill_builder.line_to(Point::new(first.x, base_y));
                            fill_builder.close();

                            let mut fill_color = c;
                            fill_color.a = 0.12;
                            frame.fill(&fill_builder.build(), fill_color);
                        }
                        frame.stroke(&stroke_builder.build(), Stroke::default().with_color(c).with_width(1.8));
                    }
                }
            };

            // ── Draw series on panels ────────────────────────────
            if self.is_grid_view {
                let visible_indices: Vec<usize> = (0..5).filter(|&i| vis[i]).collect();
                for (panel_idx, &group) in visible_indices.iter().enumerate() {
                    if panel_idx >= grid_layout.len() { break; }
                    let rect = grid_layout[panel_idx].0;
                    match group {
                        0 => draw_lines(rect, vec![(&d_cpu, C_CPU, 100.0), (&d_mem, C_MEM, 100.0)]),
                        1 => draw_lines(rect, vec![(&d_ir, C_IR, max_i), (&d_iw, C_IW, max_i)]),
                        2 => draw_lines(rect, vec![(&d_nd, C_ND, max_n), (&d_nu, C_NU, max_n)]),
                        3 => draw_lines(rect, vec![(&d_gpu, C_GPU, 100.0), (&d_gm, C_GPU_MEM, max_gm)]),
                        4 => draw_lines(rect, vec![
                            (&d_dec, C_DECODER, 100.0),
                            (&d_temp, C_TEMP, 100.0),
                            (&d_fan, C_FAN, 100.0),
                            (&d_pow, C_POWER, max_gp),
                        ]),
                        _ => {}
                    }
                }
            } else {
                // Single view — overlay all visible series
                let rect = grid_layout[0].0;
                let mut all_series: Vec<(&Vec<f32>, Color, f32)> = Vec::new();
                if vis[0] {
                    all_series.push((&d_cpu, C_CPU, 100.0));
                    all_series.push((&d_mem, C_MEM, 100.0));
                }
                if vis[1] {
                    all_series.push((&d_ir, C_IR, max_i));
                    all_series.push((&d_iw, C_IW, max_i));
                }
                if vis[2] {
                    all_series.push((&d_nd, C_ND, max_n));
                    all_series.push((&d_nu, C_NU, max_n));
                }
                if vis[3] {
                    all_series.push((&d_gpu, C_GPU, 100.0));
                    all_series.push((&d_gm, C_GPU_MEM, max_gm));
                }
                if vis[4] {
                    all_series.push((&d_dec, C_DECODER, 100.0));
                    all_series.push((&d_temp, C_TEMP, 100.0));
                    all_series.push((&d_fan, C_FAN, 100.0));
                    all_series.push((&d_pow, C_POWER, max_gp));
                }
                draw_lines(rect, all_series);
            }

            // ── Legend ───────────────────────────────────────────
            let lx = PADDING + left_axis_w;
            let ly_base = bounds.height - BOTTOM_LEGEND_HEIGHT + 20.0;
            let vis_count: usize = vis.iter().filter(|&&v| v).count().max(1);
            let col_w = (bounds.width - PADDING * 2.0) / vis_count as f32;

            let mut draw_entry = |label: &str, color: Color, value: &str, x: f32, y: f32| {
                frame.fill(
                    &Path::rectangle(Point::new(x, y), Size::new(12.0, 12.0)),
                    ui_color(color),
                );
                frame.fill_text(Text {
                    content: label.to_string(),
                    position: Point::new(x + 18.0, y - 2.0),
                    color: ui_color(Color::WHITE),
                    size: 12.0.into(),
                    ..Text::default()
                });
                frame.fill_text(Text {
                    content: value.to_string(),
                    position: Point::new(x + 80.0, y - 2.0),
                    color: ui_color(Color::WHITE),
                    size: 12.0.into(),
                    ..Text::default()
                });
            };

            let row_h = 20.0;
            let mut col_idx = 0_usize;

            if vis[0] {
                let x = lx + col_idx as f32 * col_w;
                draw_entry("CPU", C_CPU, &format!("{:.1}%", self.cpu.back().unwrap_or(&0.0)), x, ly_base);
                draw_entry("Mem", C_MEM, &format!("{:.1}%", self.mem.back().unwrap_or(&0.0)), x, ly_base + row_h);
                col_idx += 1;
            }
            if vis[1] {
                let x = lx + col_idx as f32 * col_w;
                draw_entry("IO Read",  C_IR, &format_throughput(*self.rates.get(2).unwrap_or(&0.0)), x, ly_base);
                draw_entry("IO Write", C_IW, &format_throughput(*self.rates.get(3).unwrap_or(&0.0)), x, ly_base + row_h);
                col_idx += 1;
            }
            if vis[2] {
                let x = lx + col_idx as f32 * col_w;
                draw_entry("Net Down", C_ND, &format_throughput(self.rates.first().copied().unwrap_or(0.0)), x, ly_base);
                draw_entry("Net Up",   C_NU, &format_throughput(*self.rates.get(1).unwrap_or(&0.0)), x, ly_base + row_h);
                col_idx += 1;
            }
            if vis[3] {
                let x = lx + col_idx as f32 * col_w;
                draw_entry("GPU",     C_GPU,     &format!("{:.0}%", self.current_gpu[0]), x, ly_base);
                draw_entry("GPU Mem", C_GPU_MEM, &format_short_unit(self.current_gpu[1]), x, ly_base + row_h);
                col_idx += 1;
            }
            if vis[4] {
                let x = lx + col_idx as f32 * col_w;
                draw_entry("Decoder", C_DECODER, &format!("{:.0}%", self.current_gpu[2]), x, ly_base);
                draw_entry("Temp",    C_TEMP,    &format!("{:.0}°C", self.current_gpu[3]), x, ly_base + row_h);
                draw_entry("Fan",     C_FAN,     &format!("{:.0}%", self.current_gpu[4]), x, ly_base + row_h * 2.0);
                draw_entry("Power",   C_POWER,   &format!("{:.0}W", self.current_gpu[5]), x, ly_base + row_h * 3.0);
                // col_idx += 1; // last group
            }

            // ── Status bar ──────────────────────────────────────
            if !self.animations_enabled {
                frame.fill_text(Text {
                    content: "PAUSED".to_string(),
                    position: Point::new(bounds.width - 100.0, PADDING + 10.0),
                    color: ui_color(Color::from_rgb(1.0, 0.5, 0.0)),
                    size: 18.0.into(),
                    ..Text::default()
                });
            }

            let total_visible_seconds = (self.visible_len as f64 * self.interval as f64) / 1000.0;
            let scroll_seconds = (self.scroll_offset as f64 * self.interval as f64) / 1000.0;
            let status_y = ly_base + row_h * 4.5;
            let zoom_text = format!("Zoom: {}", format_duration_simple(total_visible_seconds));
            frame.fill_text(Text {
                content: zoom_text,
                position: Point::new(lx, status_y),
                color: ui_color(Color::from_rgb8(150, 255, 150)),
                size: 12.0.into(),
                ..Text::default()
            });
            if scroll_seconds > 0.001 {
                let offset_text = format!("Offset: -{}", format_duration_simple(scroll_seconds));
                frame.fill_text(Text {
                    content: offset_text,
                    position: Point::new(lx + 120.0, status_y),
                    color: ui_color(Color::from_rgb8(255, 200, 100)),
                    size: 12.0.into(),
                    ..Text::default()
                });
            }

            if self.refresh_interval > self.interval {
                let rate_text = format!("Draw: {}ms", self.refresh_interval);
                frame.fill_text(Text {
                    content: rate_text,
                    position: Point::new(lx + 280.0, status_y),
                    color: ui_color(Color::from_rgb8(180, 180, 255)),
                    size: 12.0.into(),
                    ..Text::default()
                });
            }

            // ── Info overlay ────────────────────────────────────
            if self.show_info {
                frame.fill(
                    &Path::rectangle(Point::ORIGIN, frame.size()),
                    Color::from_rgba(0.0, 0.0, 0.0, INFO_VEIL_ALPHA),
                );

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

                let mut box_w = text_w + hpad * 2.0;
                if box_w > max_w {
                    hpad = ((max_w - text_w).max(12.0)) / 2.0;
                    box_w = text_w + hpad * 2.0;
                }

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
                    Color::from_rgba(15.0 / 255.0, 15.0 / 255.0, 25.0 / 255.0, INFO_PANEL_ALPHA),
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

        // ── Drag highlight overlay ──────────────────────────────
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

// ── Formatting helpers ──────────────────────────────────────────────────────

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
