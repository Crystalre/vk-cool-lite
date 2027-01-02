//! Free-form layout mode for the 480x480 VK V36 AMG panel.
//!
//! Design is inspired by the square-screen "free layout" workbench in
//! aie1123/vk-cool-lite (MIT): widgets have a metric, style, rectangle, font size,
//! colours and opacity; they are rendered directly into the existing RGB565 pipeline.
//! The data model here is intentionally self-contained so the MS9132 driver and the
//! classic themes stay untouched.

use crate::compositor::{
    blend_pixel_565, blend_rounded_rect_565, draw_ring_arc_565, measure_text_width,
    pack_rgb565_dithered,
};
use crate::telemetry::TelemetrySnapshot;
use ab_glyph::{point, Font, FontArc, PxScale, ScaleFont};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

pub const WIDTH: i32 = 480;
pub const HEIGHT: i32 = 480;
const MAX_WIDGETS: usize = 64;

pub const BACKGROUNDS: [&str; 6] = ["midnight", "aurora", "ocean", "ember", "ice", "graphite"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMode {
    #[default]
    Classic,
    Free,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    CpuUsage,
    CpuTemp,
    CpuPower,
    CpuFreq,
    GpuUsage,
    GpuTemp,
    GpuPower,
    GpuFreq,
    GpuHotspot,
    GpuVramTemp,
    GpuFanRpm,
    CpuFanRpm,
    RamUsage,
    #[default]
    Clock,
    ClockShort,
    Date,
    Text,
}

impl Metric {
    pub fn default_caption(self) -> &'static str {
        match self {
            Self::CpuUsage => "CPU 占用",
            Self::CpuTemp => "CPU 温度",
            Self::CpuPower => "CPU 功耗",
            Self::CpuFreq => "CPU 频率",
            Self::GpuUsage => "GPU 占用",
            Self::GpuTemp => "GPU 温度",
            Self::GpuPower => "GPU 功耗",
            Self::GpuFreq => "GPU 频率",
            Self::GpuHotspot => "GPU 热点温度",
            Self::GpuVramTemp => "显存温度",
            Self::GpuFanRpm => "GPU 风扇转速",
            Self::CpuFanRpm => "CPU 风扇转速",
            Self::RamUsage => "内存占用",
            Self::Clock | Self::ClockShort => "时间",
            Self::Date => "日期",
            Self::Text => "自定义文本",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WidgetStyle {
    #[default]
    Text,
    Bar,
    Gauge,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutWidget {
    pub id: String,
    pub metric: Metric,
    pub style: WidgetStyle,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub size: u32,
    pub color: [u8; 3],
    pub fill: [u8; 3],
    pub align: String,
    pub alpha: u8,
    pub panel: u8,
    pub caption: String,
    pub show_label: bool,
    pub limit: u32,
}

impl Default for LayoutWidget {
    fn default() -> Self {
        Self {
            id: String::new(),
            metric: Metric::Clock,
            style: WidgetStyle::Text,
            x: 0,
            y: 0,
            width: 280,
            height: 80,
            size: 44,
            color: [230, 240, 255],
            fill: [98, 232, 189],
            align: "left".into(),
            alpha: 100,
            panel: 0,
            caption: String::new(),
            show_label: true,
            limit: 100,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FreeLayout {
    /// Built-in gradient shown when the background source is not a custom media file.
    pub background: String,
    pub widgets: Vec<LayoutWidget>,
}

impl Default for FreeLayout {
    fn default() -> Self {
        let white = [230u8, 240, 255];
        Self {
            background: "midnight".into(),
            widgets: vec![
                LayoutWidget {
                    id: "clock".into(),
                    metric: Metric::Clock,
                    style: WidgetStyle::Text,
                    x: 28,
                    y: 24,
                    width: 424,
                    height: 100,
                    size: 89,
                    color: white,
                    fill: white,
                    align: "center".into(),
                    show_label: false,
                    ..Default::default()
                },
                LayoutWidget {
                    id: "cpu-gauge".into(),
                    metric: Metric::CpuUsage,
                    style: WidgetStyle::Gauge,
                    x: 20,
                    y: 143,
                    width: 209,
                    height: 197,
                    size: 53,
                    color: white,
                    fill: [98, 232, 189],
                    align: "center".into(),
                    caption: "CPU 占用".into(),
                    ..Default::default()
                },
                LayoutWidget {
                    id: "gpu-gauge".into(),
                    metric: Metric::GpuUsage,
                    style: WidgetStyle::Gauge,
                    x: 250,
                    y: 143,
                    width: 209,
                    height: 197,
                    size: 53,
                    color: white,
                    fill: [122, 178, 255],
                    align: "center".into(),
                    caption: "GPU 占用".into(),
                    ..Default::default()
                },
                LayoutWidget {
                    id: "ram-bar".into(),
                    metric: Metric::RamUsage,
                    style: WidgetStyle::Bar,
                    x: 37,
                    y: 361,
                    width: 406,
                    height: 88,
                    size: 34,
                    color: white,
                    fill: [203, 165, 255],
                    align: "center".into(),
                    caption: "内存占用".into(),
                    ..Default::default()
                },
            ],
        }
    }
}

impl FreeLayout {
    /// Clamp untrusted/degenerate values coming from persisted JSON or the webview.
    pub fn sanitize(&mut self) {
        if !BACKGROUNDS.contains(&self.background.as_str()) {
            self.background = "midnight".into();
        }
        self.widgets.truncate(MAX_WIDGETS);
        for (i, w) in self.widgets.iter_mut().enumerate() {
            if w.id.trim().is_empty() {
                w.id = format!("widget-{i}");
            }
            w.id = w.id.chars().take(64).collect();
            w.width = w.width.clamp(24, WIDTH as u32);
            w.height = w.height.clamp(20, HEIGHT as u32);
            w.x = w.x.clamp(0, WIDTH - w.width as i32);
            w.y = w.y.clamp(0, HEIGHT - w.height as i32);
            w.size = w.size.clamp(10, 160);
            w.alpha = w.alpha.min(100);
            w.panel = w.panel.min(100);
            w.limit = w.limit.clamp(1, 1_000_000);
            w.caption = w.caption.chars().take(120).collect();
            if !matches!(w.align.as_str(), "left" | "center" | "right") {
                w.align = "left".into();
            }
        }
    }
}

struct MetricValue {
    text: String,
    /// Raw reading in the metric's own unit (%, °C, W, GHz, MHz). Normalised only when drawing.
    numeric: Option<f32>,
}

fn metric_value(metric: Metric, t: &TelemetrySnapshot) -> MetricValue {
    let temp = |v: Option<u32>| v.map(|v| format!("{v}°C")).unwrap_or_else(|| "--°C".into());
    let power = |v: Option<u32>| v.map(|v| format!("{v}W")).unwrap_or_else(|| "--W".into());
    let (text, numeric) = match metric {
        Metric::CpuUsage => (format!("{}%", t.cpu_usage), Some(t.cpu_usage as f32)),
        Metric::CpuTemp => (temp(t.cpu_temp), t.cpu_temp.map(|v| v as f32)),
        Metric::CpuPower => (power(t.cpu_power_w), t.cpu_power_w.map(|v| v as f32)),
        Metric::CpuFreq => (
            t.cpu_freq_ghz.map(|v| format!("{v:.2} GHz")).unwrap_or_else(|| "-- GHz".into()),
            t.cpu_freq_ghz,
        ),
        Metric::GpuUsage => (
            t.gpu_usage.map(|v| format!("{v}%")).unwrap_or_else(|| "--%".into()),
            t.gpu_usage.map(|v| v as f32),
        ),
        Metric::GpuTemp => (temp(t.gpu_temp), t.gpu_temp.map(|v| v as f32)),
        Metric::GpuPower => (power(t.gpu_power_w), t.gpu_power_w.map(|v| v as f32)),
        Metric::GpuHotspot => (temp(t.gpu_hotspot_temp), t.gpu_hotspot_temp.map(|v| v as f32)),
        Metric::GpuVramTemp => (temp(t.gpu_vram_temp), t.gpu_vram_temp.map(|v| v as f32)),
        Metric::GpuFreq => (
            t.gpu_freq_mhz.map(|v| format!("{v} MHz")).unwrap_or_else(|| "-- MHz".into()),
            t.gpu_freq_mhz.map(|v| v as f32),
        ),
        Metric::GpuFanRpm => (
            t.gpu_fan_rpm.map(|v| format!("{v} RPM")).unwrap_or_else(|| "-- RPM".into()),
            t.gpu_fan_rpm.map(|v| v as f32),
        ),
        Metric::CpuFanRpm => (
            t.cpu_fan_rpm.map(|v| format!("{v} RPM")).unwrap_or_else(|| "-- RPM".into()),
            t.cpu_fan_rpm.map(|v| v as f32),
        ),
        Metric::RamUsage => (format!("{}%", t.ram_usage), Some(t.ram_usage as f32)),
        Metric::Clock => (t.clock_sec.clone(), None),
        Metric::ClockShort => (t.clock.clone(), None),
        Metric::Date => (t.date_str.clone(), None),
        Metric::Text => (String::new(), None),
    };
    MetricValue { text, numeric }
}

/// Convert a raw reading into the 0..=1 fill fraction using the widget's full-scale `limit`.
fn progress_fraction(raw: Option<f32>, limit: u32) -> Option<f32> {
    raw.map(|value| (value / limit.max(1) as f32).clamp(0.0, 1.0))
}

/// Render all widgets back-to-front into a 480x480 RGB565 buffer.
pub fn render_widgets(
    pixels: &mut [u16],
    font: &FontArc,
    layout: &FreeLayout,
    telemetry: &TelemetrySnapshot,
) {
    for w in &layout.widgets {
        draw_widget(pixels, font, w, telemetry);
    }
}

fn draw_widget(pixels: &mut [u16], font: &FontArc, w: &LayoutWidget, t: &TelemetrySnapshot) {
    let x = w.x.max(0);
    let y = w.y.max(0);
    let right = (w.x + w.width as i32).min(WIDTH);
    let bottom = (w.y + w.height as i32).min(HEIGHT);
    if right <= x || bottom <= y {
        return;
    }
    let clip = (x, y, right, bottom);

    if w.panel > 0 {
        let radius = match w.style {
            WidgetStyle::Gauge => 24,
            WidgetStyle::Bar => 18,
            WidgetStyle::Text => 14,
        }
        .min(w.width / 2)
        .min(w.height / 2);
        let alpha = (w.panel as u16 * 255 / 100) as u8;
        blend_rounded_rect_565(
            pixels,
            w.x.max(0) as u32,
            w.y.max(0) as u32,
            w.width,
            w.height,
            radius,
            [8, 14, 26, alpha],
        );
    }

    let alpha = (w.alpha.min(100) as u16 * 255 / 100) as u8;
    let color = [w.color[0], w.color[1], w.color[2], alpha];
    let secondary = [
        w.color[0],
        w.color[1],
        w.color[2],
        ((alpha as u16) * 78 / 100) as u8,
    ];
    let fill = [w.fill[0], w.fill[1], w.fill[2], alpha];

    let mut value = metric_value(w.metric, t);
    if w.metric == Metric::Text {
        value.text = w.caption.clone();
    }
    let caption = if w.show_label && w.metric != Metric::Text {
        w.caption.trim()
    } else {
        ""
    };

    match w.style {
        WidgetStyle::Text => draw_text_style(pixels, font, w, &value, caption, clip, color, secondary),
        WidgetStyle::Bar => draw_bar_style(pixels, font, w, &value, caption, clip, color, secondary, fill),
        WidgetStyle::Gauge => match value.numeric {
            Some(_) => draw_gauge_style(pixels, font, w, &value, caption, clip, color, secondary, fill),
            None => draw_text_style(pixels, font, w, &value, caption, clip, color, secondary),
        },
    }
}

fn draw_text_style(
    pixels: &mut [u16],
    font: &FontArc,
    w: &LayoutWidget,
    value: &MetricValue,
    caption: &str,
    clip: (i32, i32, i32, i32),
    color: [u8; 4],
    secondary: [u8; 4],
) {
    let pad = 4.0f32.min(w.width as f32 * 0.08);
    let inner_w = (w.width as f32 - pad * 2.0).max(8.0);
    let label_size = (w.size as f32 * 0.34).clamp(11.0, 22.0);
    let has_label = !caption.is_empty();
    let gap = if has_label { 3.0 } else { 0.0 };
    let label_h = if has_label {
        font.as_scaled(PxScale::from(label_size)).height() + gap
    } else {
        0.0
    };
    let value_size = fit_size(font, &value.text, w.size as f32, inner_w, 10.0);
    let value_scale = PxScale::from(value_size);
    let value_h = font.as_scaled(value_scale).height();
    let total_h = label_h + value_h;
    let top = w.y as f32 + ((w.height as f32 - total_h) * 0.5).max(2.0);

    let place = |text: &str, scale: PxScale| -> f32 {
        let tw = measure_text_width(font, scale, text);
        match w.align.as_str() {
            "center" => w.x as f32 + (w.width as f32 - tw) * 0.5,
            "right" => w.x as f32 + w.width as f32 - pad - tw,
            _ => w.x as f32 + pad,
        }
    };

    if has_label {
        let ls = PxScale::from(label_size);
        let lx = place(caption, ls);
        draw_text_clipped(pixels, font, ls, caption, lx, top, clip, secondary);
    }
    let vx = place(&value.text, value_scale);
    draw_text_clipped(pixels, font, value_scale, &value.text, vx, top + label_h, clip, color);
}

#[allow(clippy::too_many_arguments)]
fn draw_bar_style(
    pixels: &mut [u16],
    font: &FontArc,
    w: &LayoutWidget,
    value: &MetricValue,
    caption: &str,
    clip: (i32, i32, i32, i32),
    color: [u8; 4],
    secondary: [u8; 4],
    fill: [u8; 4],
) {
    let pad = (w.width as f32 * 0.04).clamp(9.0, 16.0);
    let top = w.y as f32 + (w.height as f32 * 0.1).clamp(6.0, 12.0);
    let bar_h = (w.height as f32 * 0.18).clamp(8.0, 22.0);
    let bottom_pad = (w.height as f32 * 0.12).clamp(7.0, 14.0);
    let track_x = w.x as f32 + pad;
    let track_w = (w.width as f32 - pad * 2.0).max(8.0);
    let track_y = w.y as f32 + w.height as f32 - bottom_pad - bar_h;

    let label_size = (w.size as f32 * 0.50).clamp(13.0, 26.0);
    if !caption.is_empty() {
        let ls = PxScale::from(label_size);
        draw_text_clipped(pixels, font, ls, caption, track_x, top, clip, secondary);
    }
    let max_value_w = track_w * if caption.is_empty() { 1.0 } else { 0.58 };
    let value_size = fit_size(font, &value.text, w.size as f32, max_value_w, 12.0);
    let vs = PxScale::from(value_size);
    let vw = measure_text_width(font, vs, &value.text);
    let vx = w.x as f32 + w.width as f32 - pad - vw;
    draw_text_clipped(pixels, font, vs, &value.text, vx, top, clip, color);

    // Track and value fill are drawn last so they can never cover the text.
    if track_w >= 4.0 && bar_h >= 4.0 && track_y >= w.y as f32 {
        let radius = (bar_h / 2.0).round() as u32;
        let track_rgba = [w.fill[0], w.fill[1], w.fill[2], ((fill[3] as u16) * 24 / 100) as u8];
        blend_rounded_rect_565(
            pixels,
            track_x.round() as u32,
            track_y.round() as u32,
            track_w.round() as u32,
            bar_h.round() as u32,
            radius,
            track_rgba,
        );
        if let Some(frac) = progress_fraction(value.numeric, w.limit) {
            if frac > 0.0 {
                let fw = (track_w * frac).max(bar_h).min(track_w);
                blend_rounded_rect_565(
                    pixels,
                    track_x.round() as u32,
                    track_y.round() as u32,
                    fw.round() as u32,
                    bar_h.round() as u32,
                    radius,
                    fill,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_gauge_style(
    pixels: &mut [u16],
    font: &FontArc,
    w: &LayoutWidget,
    value: &MetricValue,
    caption: &str,
    clip: (i32, i32, i32, i32),
    color: [u8; 4],
    secondary: [u8; 4],
    fill: [u8; 4],
) {
    let cx = w.x as f32 + w.width as f32 * 0.5;
    let cy = w.y as f32 + w.height as f32 * 0.43;
    let radius = (w.width.min(w.height) as f32 * 0.34).max(14.0);
    let half_width = (radius * 0.13).clamp(4.0, 10.0);
    let start = PI * 0.75;
    let sweep = PI * 1.5;
    let track = [w.fill[0], w.fill[1], w.fill[2], ((fill[3] as u16) * 20 / 100) as u8];
    draw_ring_arc_565(pixels, cx, cy, radius, half_width, start, sweep, track);
    if let Some(frac) = progress_fraction(value.numeric, w.limit) {
        if frac > 0.001 {
            draw_ring_arc_565(pixels, cx, cy, radius, half_width, start, sweep * frac, fill);
            // Rounded moving cap at the end of the progress arc.
            let ang = start + sweep * frac;
            let end = [w.fill[0], w.fill[1], w.fill[2], fill[3]];
            blend_circle(pixels, cx + ang.cos() * radius, cy + ang.sin() * radius, half_width, end, clip);
        }
    }
    let max_text_w = radius * 1.72;
    let size = fit_size(font, &value.text, w.size as f32, max_text_w, 12.0);
    let scale = PxScale::from(size);
    let tw = measure_text_width(font, scale, &value.text);
    let th = font.as_scaled(scale).height();
    draw_text_clipped(pixels, font, scale, &value.text, cx - tw * 0.5, cy - th * 0.48, clip, color);
    if !caption.is_empty() {
        let cap_size = (w.size as f32 * 0.36).clamp(12.0, 22.0);
        let cs = PxScale::from(cap_size);
        let cw = measure_text_width(font, cs, caption);
        let ch = font.as_scaled(cs).height();
        let cap_top = (w.y as f32 + w.height as f32 - ch - (w.height as f32 * 0.06).max(2.0))
            .min(cy + radius + half_width + 2.0);
        draw_text_clipped(pixels, font, cs, caption, cx - cw * 0.5, cap_top, clip, secondary);
    }
}

fn fit_size(font: &FontArc, text: &str, preferred: f32, max_width: f32, min_size: f32) -> f32 {
    if text.is_empty() || max_width <= 1.0 {
        return preferred.max(min_size);
    }
    let mut size = preferred.max(min_size);
    for _ in 0..24 {
        let w = measure_text_width(font, PxScale::from(size), text);
        if w <= max_width || size <= min_size {
            break;
        }
        size = (size * (max_width / w)).max(min_size).min(size - 0.5);
    }
    size
}

#[allow(clippy::too_many_arguments)]
fn draw_text_clipped(
    pixels: &mut [u16],
    font: &FontArc,
    scale: PxScale,
    text: &str,
    x_start: f32,
    y_top: f32,
    clip: (i32, i32, i32, i32),
    rgba: [u8; 4],
) {
    let scaled = font.as_scaled(scale);
    let baseline = y_top + scaled.ascent();
    let mut cursor = x_start;
    let mut prev = None;
    let base_alpha = rgba[3] as f32;
    let (clip_x0, clip_y0, clip_x1, clip_y1) = clip;
    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        if let Some(p) = prev {
            cursor += scaled.kern(p, gid);
        }
        let glyph = gid.with_scale_and_position(scale, point(cursor, baseline));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, cov| {
                let px = bounds.min.x as i32 + gx as i32;
                let py = bounds.min.y as i32 + gy as i32;
                if px >= clip_x0 && py >= clip_y0 && px < clip_x1 && py < clip_y1 {
                    let a = (cov * base_alpha).round().clamp(0.0, 255.0) as u16;
                    let idx = (py as u32 * WIDTH as u32 + px as u32) as usize;
                    blend_pixel_565(&mut pixels[idx], rgba[0], rgba[1], rgba[2], a);
                }
            });
        }
        cursor += scaled.h_advance(gid);
        prev = Some(gid);
    }
}

fn blend_circle(
    pixels: &mut [u16],
    cx: f32,
    cy: f32,
    radius: f32,
    rgba: [u8; 4],
    clip: (i32, i32, i32, i32),
) {
    let min_x = ((cx - radius - 1.0).floor() as i32).max(clip.0);
    let max_x = ((cx + radius + 1.0).ceil() as i32).min(clip.2 - 1);
    let min_y = ((cy - radius - 1.0).floor() as i32).max(clip.1);
    let max_y = ((cy + radius + 1.0).ceil() as i32).min(clip.3 - 1);
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let cov = (radius + 0.65 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            if cov > 0.0 {
                let a = (cov * rgba[3] as f32).round() as u16;
                let idx = (y as u32 * WIDTH as u32 + x as u32) as usize;
                blend_pixel_565(&mut pixels[idx], rgba[0], rgba[1], rgba[2], a);
            }
        }
    }
}

/// Draw one of the built-in dark/light gradient backgrounds (RGB565).
pub fn paint_background(pixels: &mut [u16], preset: &str) {
    let (top, bottom, glow, gy, gr) = match preset {
        "aurora" => ([6.0, 18.0, 32.0], [18.0, 16.0, 48.0], [22.0, 128.0, 126.0], 0.28, 0.72),
        "ocean" => ([4.0, 29.0, 48.0], [3.0, 68.0, 96.0], [24.0, 132.0, 164.0], 0.25, 0.62),
        "ember" => ([28.0, 12.0, 14.0], [64.0, 22.0, 18.0], [170.0, 74.0, 28.0], 0.24, 0.66),
        "ice" => ([240.0, 248.0, 255.0], [198.0, 224.0, 246.0], [255.0, 255.0, 255.0], 0.20, 0.70),
        "graphite" => ([19.0, 21.0, 26.0], [38.0, 42.0, 50.0], [82.0, 88.0, 102.0], 0.18, 0.68),
        _ => ([8.0, 13.0, 28.0], [18.0, 34.0, 62.0], [36.0, 68.0, 122.0], 0.20, 0.70),
    };
    let r_scale: f32 = 255.0;
    for y in 0..HEIGHT {
        let fy = y as f32 / (HEIGHT - 1) as f32;
        for x in 0..WIDTH {
            let fx = x as f32 / (WIDTH - 1) as f32;
            let t = (fy * 0.72 + fx * 0.28).clamp(0.0, 1.0);
            let mut r = top[0] + (bottom[0] - top[0]) * t;
            let mut g = top[1] + (bottom[1] - top[1]) * t;
            let mut b = top[2] + (bottom[2] - top[2]) * t;
            // Soft light bloom near the upper-left / top area.
            let dx = fx - 0.18;
            let dy = (fy - gy) * 0.82;
            let dist2 = dx * dx + dy * dy;
            let strength = (-dist2 / (gr * gr) * 3.2).exp() * 0.85;
            r += (glow[0] - r) * strength;
            g += (glow[1] - g) * strength;
            b += (glow[2] - b) * strength;
            // A faint diagonal sheen gives the flat gradient some depth.
            let sheen = ((fx * 1.7 + fy * 0.9).fract() * PI).sin().abs() * 4.0 - 2.0;
            // Round to 8-bit first, then use ordered dithering for the RGB565 step. A plain
            // truncating pack turns these very smooth gradients into obvious colour bands.
            let r = (r * r_scale / 255.0 + sheen).clamp(0.0, 255.0).round() as u8;
            let g = (g * r_scale / 255.0 + sheen).clamp(0.0, 255.0).round() as u8;
            let b = (b * r_scale / 255.0 + sheen).clamp(0.0, 255.0).round() as u8;
            pixels[(y as usize) * WIDTH as usize + x as usize] =
                pack_rgb565_dithered(r, g, b, x as u32, y as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::pack_rgb565;
    use std::collections::HashSet;

    fn sample_telemetry() -> TelemetrySnapshot {
        TelemetrySnapshot {
            cpu_usage: 10,
            cpu_temp: Some(59),
            cpu_power_w: Some(62),
            cpu_freq_ghz: Some(4.37),
            cpu_temp_note: None,
            cpu_temp_action: None,
            gpu_temp: Some(25),
            gpu_hotspot_temp: Some(34),
            gpu_vram_temp: Some(56),
            gpu_usage: Some(1),
            gpu_power_w: Some(97),
            gpu_freq_mhz: Some(234),
            gpu_fan_rpm: Some(895),
            cpu_fan_rpm: Some(1500),
            ram_usage: 17,
            clock: "15:06".into(),
            clock_sec: "15:06:35".into(),
            hour: 15,
            minute: 6,
            second: 35,
            date_str: "12/27 SUN".into(),
        }
    }

    #[test]
    fn default_layout_is_valid_and_matches_reference_square_scaffold() {
        let mut layout = FreeLayout::default();
        layout.sanitize();
        assert_eq!(layout.widgets.len(), 4);
        assert_eq!(layout.widgets[0].metric, Metric::Clock);
        assert_eq!(layout.widgets[1].style, WidgetStyle::Gauge);
        assert_eq!(layout.widgets[3].style, WidgetStyle::Bar);
        for w in &layout.widgets {
            assert!(w.x >= 0 && w.y >= 0);
            assert!(w.x + w.width as i32 <= WIDTH);
            assert!(w.y + w.height as i32 <= HEIGHT);
        }
        assert_eq!(layout.widgets[2].id, "gpu-gauge");
    }

    #[test]
    fn sanitize_clamps_out_of_bounds_values() {
        let mut layout = FreeLayout::default();
        layout.background = "not-a-preset".into();
        layout.widgets = vec![LayoutWidget {
            id: "".into(),
            x: 999,
            y: -40,
            width: 9999,
            height: 1,
            size: 999,
            alpha: 200,
            panel: 255,
            limit: 0,
            align: "weird".into(),
            ..Default::default()
        }];
        layout.sanitize();
        let w = &layout.widgets[0];
        assert_eq!(layout.background, "midnight");
        assert_eq!(w.id, "widget-0");
        assert_eq!(w.width, 480);
        assert_eq!(w.height, 20);
        assert_eq!(w.x, 0);
        assert_eq!(w.y, 0);
        assert_eq!(w.size, 160);
        assert_eq!(w.alpha, 100);
        assert_eq!(w.panel, 100);
        assert_eq!(w.limit, 1);
        assert_eq!(w.align, "left");
    }

    #[test]
    fn metric_values_format_as_expected() {
        let t = sample_telemetry();
        assert_eq!(metric_value(Metric::CpuUsage, &t).text, "10%");
        assert_eq!(metric_value(Metric::CpuTemp, &t).text, "59°C");
        assert_eq!(metric_value(Metric::CpuPower, &t).text, "62W");
        assert_eq!(metric_value(Metric::CpuFreq, &t).text, "4.37 GHz");
        assert_eq!(metric_value(Metric::GpuFreq, &t).text, "234 MHz");
        assert_eq!(metric_value(Metric::GpuHotspot, &t).text, "34°C");
        assert_eq!(metric_value(Metric::GpuVramTemp, &t).text, "56°C");
        assert_eq!(metric_value(Metric::GpuFanRpm, &t).text, "895 RPM");
        assert_eq!(metric_value(Metric::CpuFanRpm, &t).text, "1500 RPM");
        assert_eq!(metric_value(Metric::RamUsage, &t).text, "17%");
        assert_eq!(metric_value(Metric::Clock, &t).text, "15:06:35");
        assert_eq!(metric_value(Metric::Date, &t).text, "12/27 SUN");
        let v = metric_value(Metric::GpuTemp, &t);
        assert_eq!(v.numeric, Some(25.0));
    }

    #[test]
    fn progress_fraction_uses_widget_full_scale() {
        assert_eq!(progress_fraction(Some(25.0), 100), Some(0.25));
        assert_eq!(progress_fraction(Some(48.0), 100), Some(0.48));
        assert_eq!(progress_fraction(Some(150.0), 100), Some(1.0));
        assert_eq!(progress_fraction(Some(-5.0), 100), Some(0.0));
        assert!(progress_fraction(None, 100).is_none());
        let ghz = progress_fraction(Some(4.37), 6).unwrap();
        assert!((ghz - 4.37 / 6.0).abs() < 0.0001);
    }

    #[test]
    fn low_percentage_bar_shows_distinct_filled_and_track_colors() {
        use ab_glyph::FontVec;
        let bytes = std::fs::read(r"C:\Windows\Fonts\msyhbd.ttc").unwrap();
        let font = FontArc::new(FontVec::try_from_vec_and_index(bytes, 0).unwrap());
        let t = sample_telemetry(); // RAM 17% -> fill must be only 17% of the track, not 100%.
        let background = pack_rgb565(8, 13, 28);
        let mut pixels = vec![background; (WIDTH * HEIGHT) as usize];
        let w = LayoutWidget {
            id: "bar-test".into(),
            metric: Metric::RamUsage,
            style: WidgetStyle::Bar,
            x: 40,
            y: 40,
            width: 400,
            height: 88,
            size: 34,
            fill: [203, 165, 255],
            caption: String::new(),
            show_label: false,
            limit: 100,
            ..Default::default()
        };
        let value = metric_value(Metric::RamUsage, &t);
        let clip = (40, 40, 440, 128);
        draw_bar_style(
            &mut pixels,
            &font,
            &w,
            &value,
            "",
            clip,
            [230, 240, 255, 255],
            [230, 240, 255, 180],
            [203, 165, 255, 255],
        );
        let px = |x: usize, y: usize| pixels[y * WIDTH as usize + x];
        let lum = |p: u16| ((p >> 11) & 31) as u32 * 2 + ((p >> 5) & 63) as u32 + (p & 31) as u32;
        let near_start = px(60, 110);
        let far_end = px(300, 110);
        assert_ne!(near_start, background, "value fill should be drawn near the track start");
        assert_ne!(far_end, background, "dim track should still be visible after 17%");
        assert_ne!(near_start, far_end, "filled part and unfilled track must have different colors");
        assert!(lum(near_start) > lum(far_end) + 15, "value fill must be brighter than the track");
        // Rounded track ends leave the area before the track and well past it untouched.
        assert_eq!(px(20, 110), background);
        assert_eq!(px(470, 110), background);
    }

    #[test]
    fn json_roundtrip_uses_snake_case_metrics_and_styles() {
        let layout = FreeLayout::default();
        let json = serde_json::to_string(&layout).unwrap();
        assert!(json.contains("\"metric\":\"cpu_usage\""));
        assert!(json.contains("\"style\":\"gauge\""));
        let back: FreeLayout = serde_json::from_str(&json).unwrap();
        assert_eq!(back, layout);
        // Missing optional fields fall back to defaults (forward/backward compatible config).
        let partial: LayoutWidget = serde_json::from_str(r#"{"metric":"gpu_temp","x":10,"y":20}"#).unwrap();
        assert_eq!(partial.metric, Metric::GpuTemp);
        assert_eq!(partial.x, 10);
        assert_eq!(partial.width, 280);
    }

    #[test]
    fn background_and_widget_renderer_produce_non_empty_output() {
        let mut pixels = vec![0u16; (WIDTH * HEIGHT) as usize];
        paint_background(&mut pixels, "midnight");
        assert!(pixels.iter().any(|&p| p != 0));
        assert_ne!(pixels[0], pixels[pixels.len() - 1]);
        // The production compositor uses Microsoft YaHei for free-layout captions so Chinese
        // labels never degrade to .notdef boxes.
        use ab_glyph::FontVec;
        let bytes = std::fs::read(r"C:\Windows\Fonts\msyhbd.ttc").unwrap();
        let font = FontArc::new(FontVec::try_from_vec_and_index(bytes, 0).unwrap());
        assert_ne!(font.glyph_id('占'), ab_glyph::GlyphId(0), "CJK glyph should be present");
        assert_ne!(font.glyph_id('°'), ab_glyph::GlyphId(0), "degree glyph should be present");
        let layout = FreeLayout::default();
        let before = pixels.clone();
        render_widgets(&mut pixels, &font, &layout, &sample_telemetry());
        assert_ne!(before, pixels, "widgets should draw over the background");
        assert!(pixels.iter().any(|&p| p != before[0]));
    }

    #[test]
    fn gradient_backgrounds_use_ordered_dithering_instead_of_flat_bands() {
        let mut pixels = vec![0u16; (WIDTH * HEIGHT) as usize];
        paint_background(&mut pixels, "midnight");

        // A 4x4 patch at the top-left is almost constant before quantisation. With ordered
        // dithering it must contain more than one RGB565 level; without it the same patch
        // collapses to a single flat colour and long bands are visible across the frame.
        let mut tile = HashSet::new();
        for y in 0..4usize {
            for x in 0..4usize {
                tile.insert(pixels[y * WIDTH as usize + x]);
            }
        }
        assert!(
            tile.len() > 1,
            "midnight gradient patch should be dithered, got {} level(s)",
            tile.len()
        );

        // Neighbouring rows/columns in the gradient should not alternate between giant
        // single-colour bands. Sample a 64-pixel run where the ideal value moves by well
        // under one RGB565 step.
        let mut run = HashSet::new();
        let row = 120usize;
        for x in 120..184usize {
            run.insert(pixels[row * WIDTH as usize + x]);
        }
        assert!(
            run.len() >= 3,
            "expected dither transitions across the smooth background run, got {} level(s)",
            run.len()
        );
    }

}
