use crate::telemetry::TelemetrySnapshot;
use crate::usb_display::{FRAME_BYTES, FRAME_HEIGHT, FRAME_WIDTH};
use crate::free_layout::{self, FreeLayout, LayoutMode};
use ab_glyph::{Font, FontArc, FontVec, PxScale, ScaleFont};
use image::codecs::gif::GifDecoder;
use image::imageops::FilterType;
use image::{AnimationDecoder, DynamicImage, GenericImageView};
use std::fs::File;
use std::io::{BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

const CREATE_NO_WINDOW: u32 = 0x08000000;
const PIXEL_COUNT: usize = (FRAME_WIDTH * FRAME_HEIGHT) as usize;

/// 4x4 Bayer matrix for ordered dithering. Values 0..15 map uniformly onto [0, 1).
const BAYER_4X4: [[u32; 4]; 4] = [
    [0, 8, 2, 10],
    [12, 4, 14, 6],
    [3, 11, 1, 9],
    [15, 7, 13, 5],
];

/// Normalize a user-supplied rotation to one of the four supported clockwise quadrants.
pub fn normalize_rotation(angle: u16) -> u16 {
    match angle % 360 {
        90 => 90,
        180 => 180,
        270 => 270,
        _ => 0,
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Builtin,
    Image,
    Gif,
    Video,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BuiltinTheme {
    Glacier,
    Daylight,
    Sky,
    Mint,
    Aurora,
    Precision,
}

impl BuiltinTheme {
    pub fn is_light(self) -> bool {
        matches!(self, Self::Glacier | Self::Daylight | Self::Sky | Self::Mint)
    }
}

impl Default for BuiltinTheme {
    fn default() -> Self {
        Self::Glacier
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DisplayConfig {
    pub media_kind: MediaKind,
    pub builtin_theme: BuiltinTheme,
    pub media_path: Option<String>,
    pub fps: u32, // 0 = Static, 15, 24, 30
    pub brightness: u8,
    /// Clockwise screen rotation in degrees: 0, 90, 180 or 270.
    pub rotation: u16,
    pub pushing: bool,
    pub swap_rb: bool,
    /// `classic` keeps the original watch faces/HUD; `free` renders the editable widget canvas.
    pub layout_mode: LayoutMode,
    pub free_layout: FreeLayout,
    pub show_cpu_temp: bool,
    pub show_cpu_usage: bool,
    pub show_cpu_power: bool,
    pub show_cpu_freq: bool,
    pub show_gpu_temp: bool,
    pub show_gpu_usage: bool,
    pub show_gpu_power: bool,
    pub show_gpu_freq: bool,
    pub show_gpu_hotspot: bool,
    pub show_gpu_vram_temp: bool,
    pub show_gpu_fan: bool,
    pub show_cpu_fan: bool,
    pub show_ram_usage: bool,
    pub show_clock: bool,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            media_kind: MediaKind::Builtin,
            builtin_theme: BuiltinTheme::Glacier,
            media_path: None,
            fps: 24,
            brightness: 88,
            rotation: 0,
            pushing: true,
            swap_rb: false,
            layout_mode: LayoutMode::Classic,
            free_layout: FreeLayout::default(),
            show_cpu_temp: true,
            show_cpu_usage: true,
            show_cpu_power: false,
            show_cpu_freq: false,
            show_gpu_temp: true,
            show_gpu_usage: false,
            show_gpu_power: false,
            show_gpu_freq: false,
            show_gpu_hotspot: true,
            show_gpu_vram_temp: true,
            show_gpu_fan: true,
            show_cpu_fan: true,
            show_ram_usage: false,
            show_clock: true,
        }
    }

}

/// Pre-decoded frame store in compact RGB565 (460 KB/frame — 50% less RAM than RGBA).
pub struct DecodedMedia {
    pub frames_rgb565: Vec<Vec<u16>>,
}

pub struct FrameCompositor {
    frames_rgb565: Vec<Vec<u16>>,
    frame_index: usize,
    font: Option<FontArc>,
    /// CJK-capable face used only for free-layout captions; classic themes keep their original font.
    free_font: Option<FontArc>,
    /// Reusable working RGB565 pixel buffer (zero per-frame heap allocation)
    work_pixels: Vec<u16>,
    /// Reusable rotated RGB565 buffer; used when `rotation` is 90/180/270.
    rotation_pixels: Vec<u16>,
    /// Reusable wire byte buffer (460,800 bytes)
    out_bytes: Vec<u8>,
}

/// Rotate a full RGB565 frame clockwise into `dst` without allocating.
fn rotate_pixels(src: &[u16], dst: &mut [u16], rotation: u16) {
    let w = FRAME_WIDTH as usize;
    let h = FRAME_HEIGHT as usize;
    debug_assert_eq!(src.len(), w * h);
    debug_assert_eq!(dst.len(), w * h);
    match normalize_rotation(rotation) {
        0 => dst.copy_from_slice(src),
        90 => {
            for sy in 0..h {
                for sx in 0..w {
                    let dx = h - 1 - sy;
                    let dy = sx;
                    dst[dy * w + dx] = src[sy * w + sx];
                }
            }
        }
        180 => {
            for sy in 0..h {
                for sx in 0..w {
                    let dx = w - 1 - sx;
                    let dy = h - 1 - sy;
                    dst[dy * w + dx] = src[sy * w + sx];
                }
            }
        }
        270 => {
            for sy in 0..h {
                for sx in 0..w {
                    let dx = sy;
                    let dy = w - 1 - sx;
                    dst[dy * w + dx] = src[sy * w + sx];
                }
            }
        }
        _ => unreachable!(),
    }
}

impl FrameCompositor {
    pub fn new(initial_theme: &BuiltinTheme) -> Self {
        let font = load_system_font();
        let free_font = load_free_layout_font();
        let frames = vec![generate_builtin_theme(initial_theme)];
        Self {
            frames_rgb565: frames,
            frame_index: 0,
            font,
            free_font,
            work_pixels: vec![0u16; PIXEL_COUNT],
            rotation_pixels: vec![0u16; PIXEL_COUNT],
            out_bytes: vec![0u8; FRAME_BYTES],
        }
    }

    pub fn replace_media(&mut self, decoded: DecodedMedia) {
        self.frames_rgb565 = decoded.frames_rgb565;
        self.frame_index = 0;
    }

    pub fn frame_count(&self) -> usize {
        self.frames_rgb565.len()
    }

    /// Return a lightweight 240x240 RGBA8 preview directly from already-decoded RGB565 RAM frames.
    /// Zero FFmpeg overhead, zero browser video hardware decoding (0% Video Decode GPU usage).
    pub fn current_preview_rgba240(&self) -> Vec<u8> {
        const PW: usize = 240;
        const PH: usize = 240;
        let mut rgba = vec![0u8; PW * PH * 4];
        if self.frames_rgb565.is_empty() {
            return rgba;
        }
        let idx = self.frame_index.min(self.frames_rgb565.len() - 1);
        let src = &self.frames_rgb565[idx];
        if src.len() < PIXEL_COUNT {
            return rgba;
        }
        let w = FRAME_WIDTH as usize;
        for py in 0..PH {
            let sy = py * 2;
            let dst_row = py * PW * 4;
            for px_x in 0..PW {
                let sx = px_x * 2;
                // Box-filter each 2x2 source block instead of picking the top-left sample.
                // This both avoids aliasing and averages the ordered dither pattern back to
                // its intended smooth color in the half-resolution preview.
                let mut r_sum = 0u32;
                let mut g_sum = 0u32;
                let mut b_sum = 0u32;
                for dy in 0..2 {
                    let row_off = (sy + dy) * w;
                    for dx in 0..2 {
                        let px = src[row_off + sx + dx];
                        let r5 = ((px >> 11) & 0x1F) as u32;
                        let g6 = ((px >> 5) & 0x3F) as u32;
                        let b5 = (px & 0x1F) as u32;
                        r_sum += (r5 << 3) | (r5 >> 2);
                        g_sum += (g6 << 2) | (g6 >> 4);
                        b_sum += (b5 << 3) | (b5 >> 2);
                    }
                }
                let di = dst_row + px_x * 4;
                rgba[di] = ((r_sum + 2) >> 2) as u8;
                rgba[di + 1] = ((g_sum + 2) >> 2) as u8;
                rgba[di + 2] = ((b_sum + 2) >> 2) as u8;
                rgba[di + 3] = 255;
            }
        }
        rgba
    }

    /// Latest composed free-layout frame as full-resolution RGBA8 for the editor preview.
    pub fn current_rendered_rgba480(&self) -> Vec<u8> {
        let mut rgba = vec![0u8; (FRAME_WIDTH * FRAME_HEIGHT * 4) as usize];
        for (px, dst) in self.work_pixels.iter().zip(rgba.chunks_exact_mut(4)) {
            let r5 = ((px >> 11) & 0x1F) as u8;
            let g6 = ((px >> 5) & 0x3F) as u8;
            let b5 = (px & 0x1F) as u8;
            dst[0] = (r5 << 3) | (r5 >> 2);
            dst[1] = (g6 << 2) | (g6 >> 4);
            dst[2] = (b5 << 3) | (b5 >> 2);
            dst[3] = 255;
        }
        rgba
    }

    /// Compose next frame directly in RGB565 with zero per-frame allocations and integer LUT brightness.
    pub fn render_next_rgb565(
        &mut self,
        cfg: &DisplayConfig,
        telemetry: &TelemetrySnapshot,
        advance_frame: bool,
    ) -> &[u8] {
        if self.frames_rgb565.is_empty() {
            self.frames_rgb565 = vec![generate_builtin_theme(&cfg.builtin_theme)];
        }
        if advance_frame && self.frames_rgb565.len() > 1 {
            self.frame_index = (self.frame_index + 1) % self.frames_rgb565.len();
        } else if self.frame_index >= self.frames_rgb565.len() {
            self.frame_index = 0;
        }

        let src = &self.frames_rgb565[self.frame_index];
        self.work_pixels.copy_from_slice(src);

        let is_light_hud = cfg.media_kind == MediaKind::Builtin && cfg.builtin_theme.is_light();
        self.draw_hud(cfg, telemetry, is_light_hud);
        self.encode_work_pixels(cfg)
    }

    /// Free-layout compositor: keep the background source (built-in gradient preset or decoded
    /// custom media frames), draw freely positioned widgets, then apply the same brightness /
    /// RGB565 output encoding as classic mode.
    pub fn render_next_free_layout(
        &mut self,
        cfg: &DisplayConfig,
        telemetry: &TelemetrySnapshot,
        advance_frame: bool,
    ) -> &[u8] {
        let preset_background = cfg.media_kind == MediaKind::Builtin || cfg.media_path.is_none();
        if preset_background {
            free_layout::paint_background(&mut self.work_pixels, &cfg.free_layout.background);
        } else {
            if self.frames_rgb565.is_empty() {
                self.frames_rgb565 = vec![generate_builtin_theme(&cfg.builtin_theme)];
            }
            if advance_frame && self.frames_rgb565.len() > 1 {
                self.frame_index = (self.frame_index + 1) % self.frames_rgb565.len();
            } else if self.frame_index >= self.frames_rgb565.len() {
                self.frame_index = 0;
            }
            let src = &self.frames_rgb565[self.frame_index];
            self.work_pixels.copy_from_slice(src);
        }
        if let Some(font) = self.free_font.clone() {
            free_layout::render_widgets(&mut self.work_pixels, &font, &cfg.free_layout, telemetry);
        }
        self.encode_work_pixels(cfg)
    }

    /// Apply brightness via integer LUT and encode logical RGB565 little-endian bytes.
    fn encode_work_pixels(&mut self, cfg: &DisplayConfig) -> &[u8] {
        let rotation = normalize_rotation(cfg.rotation);
        if rotation != 0 {
            rotate_pixels(&self.work_pixels, &mut self.rotation_pixels, rotation);
        }
        let pixels: &[u16] = if rotation == 0 {
            &self.work_pixels
        } else {
            &self.rotation_pixels
        };
        let b = cfg.brightness.min(100) as u32;
        let mut r_lut = [0u16; 32];
        let mut g_lut = [0u16; 64];
        let mut b_lut = [0u16; 32];
        for i in 0..32 {
            r_lut[i] = ((i as u32 * b + 50) / 100).min(31) as u16;
            b_lut[i] = r_lut[i];
        }
        for i in 0..64 {
            g_lut[i] = ((i as u32 * b + 50) / 100).min(63) as u16;
        }

        // MS9132 expects logical RGB565 here; the driver converts it to YUV422/UYVY itself.
        // The legacy WinUSB-only R/B swap is therefore intentionally not applied.
        let _ = cfg.swap_rb;
        if cfg.brightness >= 100 {
            for (i, &px) in pixels.iter().enumerate() {
                let bytes = px.to_le_bytes();
                self.out_bytes[i * 2] = bytes[0];
                self.out_bytes[i * 2 + 1] = bytes[1];
            }
        } else {
            for (i, &px) in pixels.iter().enumerate() {
                let r = r_lut[((px >> 11) & 0x1F) as usize];
                let g = g_lut[((px >> 5) & 0x3F) as usize];
                let bl = b_lut[(px & 0x1F) as usize];
                let out_px = (r << 11) | (g << 5) | bl;
                let bytes = out_px.to_le_bytes();
                self.out_bytes[i * 2] = bytes[0];
                self.out_bytes[i * 2 + 1] = bytes[1];
            }
        }

        &self.out_bytes
    }

    fn draw_hud(&mut self, cfg: &DisplayConfig, t: &TelemetrySnapshot, light_mode: bool) {
        let Some(font) = self.font.clone() else {
            return;
        };

        let (pill_bg, cpu_col, gpu_col, ram_col, sub_col, clock_col, _date_col) = if light_mode {
            (
                [255u8, 255, 255, 218],
                [2u8, 132, 199, 255],   // Sky 600
                [5u8, 150, 105, 255],   // Emerald 600
                [99u8, 102, 241, 255],  // Indigo 500
                [51u8, 65, 85, 255],    // Slate 700
                [15u8, 23, 42, 255],    // Slate 900
                [71u8, 85, 105, 255],   // Slate 600
            )
        } else {
            (
                [10u8, 15, 26, 194],
                [56u8, 189, 248, 255],  // Sky 400
                [52u8, 211, 153, 255],  // Emerald 400
                [167u8, 139, 250, 255], // Violet 400
                [203u8, 213, 225, 255], // Slate 300
                [248u8, 250, 252, 255], // Slate 50
                [148u8, 163, 184, 255], // Slate 400
            )
        };

        let main_scale = PxScale::from(22.0);
        let sub_scale = PxScale::from(19.0);

        // Top-left: one adaptive CPU capsule. Primary readings are the main line;
        // power/frequency and the optional CPU fan RPM are centered sub-lines.
        let mut cpu_l1 = Vec::new();
        if cfg.show_cpu_temp {
            cpu_l1.push(t.cpu_temp.map(|v| format!("{v}°C")).unwrap_or_else(|| "--°C".to_string()));
        }
        if cfg.show_cpu_usage {
            cpu_l1.push(format!("{}%", t.cpu_usage));
        }
        let mut cpu_l2 = Vec::new();
        if cfg.show_cpu_power {
            cpu_l2.push(t.cpu_power_w.map(|v| format!("{v}W")).unwrap_or_else(|| "--W".to_string()));
        }
        if cfg.show_cpu_freq {
            cpu_l2.push(t.cpu_freq_ghz.map(|v| format!("{v:.2}G")).unwrap_or_else(|| "--G".to_string()));
        }
        let mut cpu_aux = Vec::new();
        if cfg.show_cpu_fan {
            cpu_aux.push(format!(
                "风扇 {}",
                t.cpu_fan_rpm.map(|v| format!("{v} RPM")).unwrap_or_else(|| "-- RPM".into())
            ));
        }
        let mut cpu_lines: Vec<(String, PxScale, [u8; 4])> = Vec::new();
        if !cpu_l1.is_empty() {
            cpu_lines.push((format!("CPU {}", cpu_l1.join(" · ")), main_scale, cpu_col));
            if !cpu_l2.is_empty() {
                cpu_lines.push((cpu_l2.join(" · "), sub_scale, sub_col));
            }
            for aux in &cpu_aux {
                cpu_lines.push((aux.clone(), sub_scale, sub_col));
            }
        } else if !cpu_l2.is_empty() {
            cpu_lines.push((format!("CPU {}", cpu_l2.join(" · ")), main_scale, cpu_col));
            for aux in &cpu_aux {
                cpu_lines.push((aux.clone(), sub_scale, sub_col));
            }
        } else if !cpu_aux.is_empty() {
            cpu_lines.push((format!("CPU {}", cpu_aux.join(" · ")), main_scale, cpu_col));
        }
        if !cpu_lines.is_empty() {
            draw_stacked_pill(&mut self.work_pixels, &font, false, &cpu_lines, pill_bg);
        }

        // Top-right: one adaptive GPU capsule. Hotspot + VRAM temperatures share one
        // sub-line, and the GPU fan RPM follows, so the capsule never exceeds four lines.
        let mut gpu_l1 = Vec::new();
        if cfg.show_gpu_temp {
            gpu_l1.push(t.gpu_temp.map(|v| format!("{v}°C")).unwrap_or_else(|| "--°C".to_string()));
        }
        if cfg.show_gpu_usage {
            gpu_l1.push(t.gpu_usage.map(|v| format!("{v}%")).unwrap_or_else(|| "--%".to_string()));
        }
        let mut gpu_l2 = Vec::new();
        if cfg.show_gpu_power {
            gpu_l2.push(t.gpu_power_w.map(|v| format!("{v}W")).unwrap_or_else(|| "--W".to_string()));
        }
        if cfg.show_gpu_freq {
            gpu_l2.push(t.gpu_freq_mhz.map(|v| format!("{v}M")).unwrap_or_else(|| "--M".to_string()));
        }
        let mut gpu_aux = Vec::new();
        let mut gpu_temps = Vec::new();
        if cfg.show_gpu_hotspot {
            gpu_temps.push(format!(
                "热点 {}",
                t.gpu_hotspot_temp.map(|v| format!("{v}°C")).unwrap_or_else(|| "--°C".into())
            ));
        }
        if cfg.show_gpu_vram_temp {
            gpu_temps.push(format!(
                "显存 {}",
                t.gpu_vram_temp.map(|v| format!("{v}°C")).unwrap_or_else(|| "--°C".into())
            ));
        }
        if !gpu_temps.is_empty() {
            gpu_aux.push(gpu_temps.join(" · "));
        }
        if cfg.show_gpu_fan {
            gpu_aux.push(format!(
                "风扇 {}",
                t.gpu_fan_rpm.map(|v| format!("{v} RPM")).unwrap_or_else(|| "-- RPM".into())
            ));
        }
        let mut gpu_lines: Vec<(String, PxScale, [u8; 4])> = Vec::new();
        if !gpu_l1.is_empty() {
            gpu_lines.push((format!("GPU {}", gpu_l1.join(" · ")), main_scale, gpu_col));
            if !gpu_l2.is_empty() {
                gpu_lines.push((gpu_l2.join(" · "), sub_scale, sub_col));
            }
            for aux in &gpu_aux {
                gpu_lines.push((aux.clone(), sub_scale, sub_col));
            }
        } else if !gpu_l2.is_empty() {
            gpu_lines.push((format!("GPU {}", gpu_l2.join(" · ")), main_scale, gpu_col));
            for aux in &gpu_aux {
                gpu_lines.push((aux.clone(), sub_scale, sub_col));
            }
        } else if !gpu_aux.is_empty() {
            gpu_lines.push(("GPU".to_string(), main_scale, gpu_col));
            for aux in &gpu_aux {
                gpu_lines.push((aux.clone(), sub_scale, sub_col));
            }
        }
        if !gpu_lines.is_empty() {
            draw_stacked_pill(&mut self.work_pixels, &font, true, &gpu_lines, pill_bg);
        }

        // Center-stage clock (with live ticking second hand / 60s sweeping arc) for Builtin themes + optional bottom RAM pill
        if cfg.media_kind == MediaKind::Builtin {
            if cfg.show_clock {
                self.draw_builtin_clock(&font, cfg.builtin_theme, t);
            }
            if cfg.show_ram_usage {
                let label = format!("RAM {}%", t.ram_usage);
                let scale = PxScale::from(21.0);
                let rw = measure_text_width(&font, scale, &label);
                let pw = (rw.ceil() as u32 + 28).clamp(114, 196);
                let x0 = (FRAME_WIDTH - pw) / 2;
                let y0 = FRAME_HEIGHT - 56;
                blend_rounded_rect_565(&mut self.work_pixels, x0, y0, pw, 38, 13, pill_bg);
                draw_text_565(&mut self.work_pixels, &font, scale, &label, x0 as f32 + (pw as f32 - rw) * 0.5, (y0 + 8) as f32, ram_col);
            }
        } else {
            // Custom Video/GIF/Image: bottom pill(s) — clock & optional RAM side-by-side
            match (cfg.show_clock, cfg.show_ram_usage) {
                (true, true) => {
                    let clock_scale = PxScale::from(38.0);
                    let cw = measure_text_width(&font, clock_scale, &t.clock);
                    let c_pw = (cw.ceil() as u32 + 36).clamp(138, 196);

                    let ram_label = format!("RAM {}%", t.ram_usage);
                    let ram_scale = PxScale::from(24.0);
                    let rw = measure_text_width(&font, ram_scale, &ram_label);
                    let r_pw = (rw.ceil() as u32 + 28).clamp(118, 176);

                    let gap = 12u32;
                    let total_w = c_pw + gap + r_pw;
                    let start_x = (FRAME_WIDTH.saturating_sub(total_w)) / 2;
                    let y0 = FRAME_HEIGHT - 78;

                    blend_rounded_rect_565(&mut self.work_pixels, start_x, y0, c_pw, 54, 16, pill_bg);
                    draw_text_565(&mut self.work_pixels, &font, clock_scale, &t.clock, start_x as f32 + (c_pw as f32 - cw) * 0.5, (y0 + 8) as f32, clock_col);

                    let rx0 = start_x + c_pw + gap;
                    blend_rounded_rect_565(&mut self.work_pixels, rx0, y0, r_pw, 54, 16, pill_bg);
                    draw_text_565(&mut self.work_pixels, &font, ram_scale, &ram_label, rx0 as f32 + (r_pw as f32 - rw) * 0.5, (y0 + 15) as f32, ram_col);
                }
                (true, false) => {
                    let clock_scale = PxScale::from(42.0);
                    let cw = measure_text_width(&font, clock_scale, &t.clock);
                    let pw = (cw.ceil() as u32 + 44).clamp(152, 240);
                    let x0 = (FRAME_WIDTH - pw) / 2;
                    blend_rounded_rect_565(&mut self.work_pixels, x0, FRAME_HEIGHT - 84, pw, 60, 18, pill_bg);
                    let cx = (FRAME_WIDTH as f32 - cw) * 0.5;
                    draw_text_565(&mut self.work_pixels, &font, clock_scale, &t.clock, cx, (FRAME_HEIGHT - 75) as f32, clock_col);
                }
                (false, true) => {
                    let ram_label = format!("RAM {}%", t.ram_usage);
                    let ram_scale = PxScale::from(24.0);
                    let rw = measure_text_width(&font, ram_scale, &ram_label);
                    let pw = (rw.ceil() as u32 + 34).clamp(128, 200);
                    let x0 = (FRAME_WIDTH - pw) / 2;
                    let y0 = FRAME_HEIGHT - 70;
                    blend_rounded_rect_565(&mut self.work_pixels, x0, y0, pw, 46, 15, pill_bg);
                    draw_text_565(&mut self.work_pixels, &font, ram_scale, &ram_label, x0 as f32 + (pw as f32 - rw) * 0.5, (y0 + 11) as f32, ram_col);
                }
                (false, false) => {}
            }
        }
    }

    /// Draw crisp high-visibility 480x480 clock face with live ticking second hand or 60-second sweeping arc.
    fn draw_builtin_clock(&mut self, font: &FontArc, theme: BuiltinTheme, t: &TelemetrySnapshot) {
        let cx = 240.0f32;
        let cy = 256.0f32;
        let sec = (t.second % 60) as f32;
        let min = (t.minute % 60) as f32 + sec / 60.0;
        let hr = (t.hour % 12) as f32 + min / 60.0;

        let sec_ang = (sec / 60.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let min_ang = (min / 60.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let hr_ang = (hr / 12.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;

        match theme {
            BuiltinTheme::Glacier | BuiltinTheme::Mint | BuiltinTheme::Precision => {
                // High-contrast analog watch face with bold hour/minute hands, vivid ticking second hand, and digital HH:MM:SS
                let (hr_col, min_col, sec_col, pivot_in, date_col, dig_col, dig_bg) = match theme {
                    BuiltinTheme::Glacier => (
                        [15u8, 23, 42, 255],    // Slate 900
                        [30u8, 41, 59, 255],    // Slate 800
                        [249u8, 115, 22, 255],  // Vivid Orange second hand
                        [255u8, 255, 255, 255],
                        [71u8, 85, 105, 255],
                        [2u8, 132, 199, 255],
                        [241u8, 245, 249, 235],
                    ),
                    BuiltinTheme::Mint => (
                        [6u8, 78, 59, 255],     // Emerald 900
                        [15u8, 118, 110, 255],  // Teal 700
                        [16u8, 185, 129, 255],  // Vivid Emerald second hand
                        [255u8, 255, 255, 255],
                        [15u8, 118, 110, 220],
                        [5u8, 150, 105, 255],
                        [236u8, 253, 245, 235],
                    ),
                    _ => (
                        [248u8, 250, 252, 255], // White hour hand
                        [203u8, 213, 225, 255], // Silver minute hand
                        [239u8, 68, 68, 255],   // Racing Red second hand
                        [15u8, 23, 42, 255],
                        [148u8, 163, 184, 255],
                        [56u8, 189, 248, 255],
                        [15u8, 23, 42, 210],
                    ),
                };

                // Date label cleanly in upper half of dial (above pivot)
                let date_scale = PxScale::from(20.0);
                let dw = measure_text_width(font, date_scale, &t.date_str);
                draw_text_565(&mut self.work_pixels, font, date_scale, &t.date_str, cx - dw * 0.5, cy - 82.0, date_col);

                // Crisp digital HH:MM:SS pill in lower half of dial
                let dig_scale = PxScale::from(24.0);
                let tw = measure_text_width(font, dig_scale, &t.clock_sec);
                let pw = (tw.ceil() as u32 + 24).clamp(116, 168);
                let px0 = (cx as u32).saturating_sub(pw / 2);
                let py0 = (cy + 48.0) as u32;
                blend_rounded_rect_565(&mut self.work_pixels, px0, py0, pw, 34, 10, dig_bg);
                draw_text_565(&mut self.work_pixels, font, dig_scale, &t.clock_sec, cx - tw * 0.5, (py0 + 5) as f32, dig_col);

                // Hour hand (thick, unmistakable at 480x480)
                draw_capsule_line_565(
                    &mut self.work_pixels,
                    cx - hr_ang.cos() * 16.0,
                    cy - hr_ang.sin() * 16.0,
                    cx + hr_ang.cos() * 76.0,
                    cy + hr_ang.sin() * 76.0,
                    5.2,
                    hr_col,
                );
                // Minute hand
                draw_capsule_line_565(
                    &mut self.work_pixels,
                    cx - min_ang.cos() * 20.0,
                    cy - min_ang.sin() * 20.0,
                    cx + min_ang.cos() * 114.0,
                    cy + min_ang.sin() * 114.0,
                    3.6,
                    min_col,
                );
                // Vivid ticking second hand + counterweight tail
                draw_capsule_line_565(
                    &mut self.work_pixels,
                    cx - sec_ang.cos() * 28.0,
                    cy - sec_ang.sin() * 28.0,
                    cx + sec_ang.cos() * 128.0,
                    cy + sec_ang.sin() * 128.0,
                    1.9,
                    sec_col,
                );
                // Center pivot cap
                fill_circle_565(&mut self.work_pixels, cx, cy, 8.5, sec_col);
                fill_circle_565(&mut self.work_pixels, cx, cy, 3.6, pivot_in);
            }
            BuiltinTheme::Daylight | BuiltinTheme::Sky | BuiltinTheme::Aurora => {
                // High-legibility large digital clock + live 60-second sweeping ring + bold :SS readout
                let (ring_col, dot_col, clock_col, sec_col, date_col) = match theme {
                    BuiltinTheme::Daylight => (
                        [239u8, 68, 68, 255],   // Swiss Red arc
                        [220u8, 38, 38, 255],
                        [15u8, 23, 42, 255],    // Deep Black digits
                        [239u8, 68, 68, 255],   // Red :SS
                        [100u8, 116, 139, 255],
                    ),
                    BuiltinTheme::Sky => (
                        [2u8, 132, 199, 255],   // Sky 600 arc
                        [14u8, 165, 233, 255],
                        [12u8, 74, 110, 255],   // Deep Ocean digits
                        [2u8, 132, 199, 255],   // Sky :SS
                        [71u8, 85, 105, 255],
                    ),
                    _ => (
                        [34u8, 211, 238, 255],  // Luminous Cyan arc
                        [224u8, 242, 254, 255],
                        [248u8, 250, 252, 255], // Crisp White digits
                        [34u8, 211, 238, 255],  // Cyan :SS
                        [148u8, 163, 184, 255],
                    ),
                };

                // Sweeping 60-second progress arc along r=156 (starts at 12 o'clock)
                let sweep = ((sec + 1.0) / 60.0) * std::f32::consts::TAU;
                draw_ring_arc_565(
                    &mut self.work_pixels,
                    cx,
                    cy,
                    156.0,
                    5.2,
                    -std::f32::consts::FRAC_PI_2,
                    sweep,
                    ring_col,
                );
                // Prominent live ticking orb at the exact current second position
                let tip_x = cx + sec_ang.cos() * 156.0;
                let tip_y = cy + sec_ang.sin() * 156.0;
                fill_circle_565(&mut self.work_pixels, tip_x, tip_y, 9.0, dot_col);
                fill_circle_565(&mut self.work_pixels, tip_x, tip_y, 3.8, [255, 255, 255, 255]);

                // Giant legible HH:MM
                let clock_scale = PxScale::from(88.0);
                let cw = measure_text_width(font, clock_scale, &t.clock);
                draw_text_565(&mut self.work_pixels, font, clock_scale, &t.clock, cx - cw * 0.5, cy - 64.0, clock_col);

                // Bold live :SS readout right below HH:MM
                let sec_str = format!(":{:02}", t.second % 60);
                let sec_scale = PxScale::from(36.0);
                let sw = measure_text_width(font, sec_scale, &sec_str);
                draw_text_565(&mut self.work_pixels, font, sec_scale, &sec_str, cx - sw * 0.5, cy + 28.0, sec_col);

                // Crisp date underneath
                let date_scale = PxScale::from(21.0);
                let dw = measure_text_width(font, date_scale, &t.date_str);
                draw_text_565(&mut self.work_pixels, font, date_scale, &t.date_str, cx - dw * 0.5, cy + 74.0, date_col);
            }
        }
    }
}

/// Lock-free media decoding function — safe to run on background threads without blocking UI or USB push.
pub fn decode_media_frames(
    kind: &MediaKind,
    theme: &BuiltinTheme,
    path: Option<&str>,
    target_fps: u32,
) -> Result<DecodedMedia, String> {
    let detected = match path {
        Some(p) if *kind != MediaKind::Builtin => detect_media_kind(p),
        _ => kind.clone(),
    };

    match detected {
        MediaKind::Builtin => Ok(DecodedMedia {
            frames_rgb565: vec![generate_builtin_theme(theme)],
        }),
        MediaKind::Image => {
            let p = path.ok_or("未提供图片路径")?;
            let img = image::open(p).map_err(|e| format!("无法打开图片: {e}"))?;
            let frame = resize_cover_480_to_rgb565(&img);
            Ok(DecodedMedia {
                frames_rgb565: vec![frame],
            })
        }
        MediaKind::Gif => {
            let p = path.ok_or("未提供 GIF 路径")?;
            let file = File::open(p).map_err(|e| format!("无法打开 GIF: {e}"))?;
            let decoder = GifDecoder::new(BufReader::new(file))
                .map_err(|e| format!("GIF 解码失败: {e}"))?;
            let frames = decoder
                .into_frames()
                .collect_frames()
                .map_err(|e| format!("GIF 帧读取失败: {e}"))?;

            let limit = if target_fps == 0 { 1 } else { 300 };
            let mut out = Vec::with_capacity(frames.len().min(limit));
            for f in frames.into_iter().take(limit) {
                let dyn_img = DynamicImage::ImageRgba8(f.into_buffer());
                out.push(resize_cover_480_to_rgb565(&dyn_img));
            }
            if out.is_empty() {
                return Err("GIF 中没有有效帧".to_string());
            }
            Ok(DecodedMedia { frames_rgb565: out })
        }
        MediaKind::Video => {
            let p = path.ok_or("未提供视频路径")?;
            let max_frames = if target_fps == 0 { 1 } else if target_fps >= 60 { 360 } else { 240 };
            let fps = if target_fps == 0 { 1 } else { target_fps.clamp(10, 60) };
            let frames = decode_video_with_ffmpeg(p, fps, max_frames)?;
            Ok(DecodedMedia { frames_rgb565: frames })
        }
    }

}

pub fn detect_media_kind(path: &str) -> MediaKind {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "gif" => MediaKind::Gif,
        "png" | "jpg" | "jpeg" | "webp" | "bmp" => MediaKind::Image,
        _ => MediaKind::Video,
    }
}

/// Generate crisp 480x480 procedural themes (4 bright light faces + 2 high-contrast dark faces).
fn generate_builtin_theme(theme: &BuiltinTheme) -> Vec<u16> {
    let mut pixels = vec![0u16; PIXEL_COUNT];
    let w = FRAME_WIDTH as f32;
    let h = FRAME_HEIGHT as f32;
    let cx = 240.0f32;
    let cy = 256.0f32;

    match theme {
        BuiltinTheme::Glacier => {
            // Crisp bright ice-white studio backdrop + pure white analog dial face
            for y in 0..FRAME_HEIGHT {
                for x in 0..FRAME_WIDTH {
                    let u = x as f32 / w;
                    let v = y as f32 / h;
                    let t = (u * 0.35 + v * 0.65).clamp(0.0, 1.0);
                    let r = 244.0 - t * 24.0;
                    let g = 249.0 - t * 14.0;
                    let b = 255.0 - t * 6.0;
                    pixels[(y * FRAME_WIDTH + x) as usize] = pack_rgb565_dithered(
                        r.clamp(0.0, 255.0).round() as u8,
                        g.clamp(0.0, 255.0).round() as u8,
                        b.clamp(0.0, 255.0).round() as u8,
                        x,
                        y,
                    );
                }
            }
            // Crisp pure-white raised dial face + bold ocean-blue rim + 12 bold hour ticks
            fill_circle_565(&mut pixels, cx, cy, 160.0, [203, 213, 225, 255]);
            fill_circle_565(&mut pixels, cx, cy, 156.0, [255, 255, 255, 255]);
            draw_watch_ticks_565(&mut pixels, cx, cy, 148.0, [15, 23, 42, 240], [100, 116, 139, 150], [2, 132, 199, 255]);
        }
        BuiltinTheme::Daylight => {
            // Warm Swiss gallery white + subtle precision 60s track ring
            for y in 0..FRAME_HEIGHT {
                for x in 0..FRAME_WIDTH {
                    let v = y as f32 / h;
                    let r = 253.0 - v * 10.0;
                    let g = 252.0 - v * 12.0;
                    let b = 248.0 - v * 16.0;
                    pixels[(y * FRAME_WIDTH + x) as usize] = pack_rgb565_dithered(
                        r.clamp(0.0, 255.0).round() as u8,
                        g.clamp(0.0, 255.0).round() as u8,
                        b.clamp(0.0, 255.0).round() as u8,
                        x,
                        y,
                    );
                }
            }
            fill_circle_565(&mut pixels, cx, cy, 162.0, [255, 255, 255, 230]);
            draw_ring_arc_565(&mut pixels, cx, cy, 156.0, 5.2, 0.0, std::f32::consts::TAU, [226, 232, 240, 255]);
            for i in 0..12 {
                let a = (i as f32 / 12.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                let tx = cx + a.cos() * 138.0;
                let ty = cy + a.sin() * 138.0;
                fill_circle_565(&mut pixels, tx, ty, if i % 3 == 0 { 3.5 } else { 2.2 }, [148, 163, 184, 220]);
            }
        }
        BuiltinTheme::Sky => {
            // Luminous sky-blue-to-white airy gradient + crisp sky track ring
            for y in 0..FRAME_HEIGHT {
                for x in 0..FRAME_WIDTH {
                    let u = x as f32 / w;
                    let v = y as f32 / h;
                    let t = (u * 0.25 + v * 0.75).clamp(0.0, 1.0);
                    let r = 207.0 + t * 44.0;
                    let g = 235.0 + t * 18.0;
                    let b = 254.0;
                    pixels[(y * FRAME_WIDTH + x) as usize] = pack_rgb565_dithered(
                        r.clamp(0.0, 255.0).round() as u8,
                        g.clamp(0.0, 255.0).round() as u8,
                        b as u8,
                        x,
                        y,
                    );
                }
            }
            fill_circle_565(&mut pixels, cx, cy, 162.0, [255, 255, 255, 236]);
            draw_ring_arc_565(&mut pixels, cx, cy, 156.0, 5.2, 0.0, std::f32::consts::TAU, [186, 230, 253, 255]);
            for i in 0..12 {
                let a = (i as f32 / 12.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                let tx = cx + a.cos() * 138.0;
                let ty = cy + a.sin() * 138.0;
                fill_circle_565(&mut pixels, tx, ty, if i % 3 == 0 { 3.6 } else { 2.2 }, [56, 189, 248, 220]);
            }
        }
        BuiltinTheme::Mint => {
            // Fresh pale mint-ceramic bright backdrop + pure white watch face + forest-teal ticks
            for y in 0..FRAME_HEIGHT {
                for x in 0..FRAME_WIDTH {
                    let u = x as f32 / w;
                    let v = y as f32 / h;
                    let t = (u * 0.35 + v * 0.65).clamp(0.0, 1.0);
                    let r = 236.0 - t * 28.0;
                    let g = 253.0 - t * 10.0;
                    let b = 245.0 - t * 18.0;
                    pixels[(y * FRAME_WIDTH + x) as usize] = pack_rgb565_dithered(
                        r.clamp(0.0, 255.0).round() as u8,
                        g.clamp(0.0, 255.0).round() as u8,
                        b.clamp(0.0, 255.0).round() as u8,
                        x,
                        y,
                    );
                }
            }
            fill_circle_565(&mut pixels, cx, cy, 160.0, [167, 243, 208, 255]);
            fill_circle_565(&mut pixels, cx, cy, 156.0, [255, 255, 255, 255]);
            draw_watch_ticks_565(&mut pixels, cx, cy, 148.0, [6, 78, 59, 240], [110, 175, 150, 160], [16, 185, 129, 255]);
        }
        BuiltinTheme::Aurora => {
            // Smooth silk aurora ribbons on deep midnight slate + luminous track ring
            for y in 0..FRAME_HEIGHT {
                for x in 0..FRAME_WIDTH {
                    let u = x as f32 / w;
                    let v = y as f32 / h;
                    let wave1 = (u * 4.2 + v * 1.4).sin() * 0.16 + 0.42;
                    let band1 = (-((v - wave1) * 5.2).powi(2)).exp();
                    let wave2 = (u * 3.1 - v * 1.1 + 1.8).cos() * 0.14 + 0.60;
                    let band2 = (-((v - wave2) * 4.5).powi(2)).exp();
                    let dx = u - 0.5;
                    let dy = v - 0.5;
                    let vig = (1.0 - (dx * dx + dy * dy).sqrt() * 0.65).clamp(0.45, 1.0);
                    let r = (10.0 + band1 * 22.0 + band2 * 95.0) * vig;
                    let g = (18.0 + band1 * 185.0 + band2 * 105.0) * vig;
                    let b = (36.0 + band1 * 210.0 + band2 * 225.0) * vig;
                    pixels[(y * FRAME_WIDTH + x) as usize] = pack_rgb565_dithered(
                        r.clamp(0.0, 255.0).round() as u8,
                        g.clamp(0.0, 255.0).round() as u8,
                        b.clamp(0.0, 255.0).round() as u8,
                        x,
                        y,
                    );
                }
            }
            fill_circle_565(&mut pixels, cx, cy, 162.0, [10, 18, 34, 150]);
            draw_ring_arc_565(&mut pixels, cx, cy, 156.0, 5.2, 0.0, std::f32::consts::TAU, [51, 65, 85, 200]);
        }
        BuiltinTheme::Precision => {
            // High-contrast obsidian luxury chronograph + bold luminous watch indices
            for y in 0..FRAME_HEIGHT {
                for x in 0..FRAME_WIDTH {
                    let dx = x as f32 - cx;
                    let dy = y as f32 - cy;
                    let dist = (dx * dx + dy * dy).sqrt();
                    let radial = (1.0 - (dist / 290.0).min(1.0)).powf(1.5);
                    let r = 13.0 + radial * 18.0;
                    let g = 18.0 + radial * 24.0;
                    let b = 28.0 + radial * 32.0;
                    pixels[(y * FRAME_WIDTH + x) as usize] = pack_rgb565_dithered(
                        r.clamp(0.0, 255.0).round() as u8,
                        g.clamp(0.0, 255.0).round() as u8,
                        b.clamp(0.0, 255.0).round() as u8,
                        x,
                        y,
                    );
                }
            }
            fill_circle_565(&mut pixels, cx, cy, 160.0, [51, 65, 85, 255]);
            fill_circle_565(&mut pixels, cx, cy, 156.0, [15, 23, 42, 255]);
            draw_watch_ticks_565(&mut pixels, cx, cy, 148.0, [241, 245, 249, 245], [100, 116, 139, 175], [56, 189, 248, 255]);
        }
    }

    pixels
}

fn draw_watch_ticks_565(
    pixels: &mut [u16],
    cx: f32,
    cy: f32,
    r_outer: f32,
    major_col: [u8; 4],
    minor_col: [u8; 4],
    cardinal_col: [u8; 4],
) {
    for i in 0..60 {
        let a = (i as f32 / 60.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let is_cardinal = i % 15 == 0;
        let is_major = i % 5 == 0;
        let (r_in, hw, col) = if is_cardinal {
            (r_outer - 20.0, 3.4, cardinal_col)
        } else if is_major {
            (r_outer - 15.0, 2.3, major_col)
        } else {
            (r_outer - 7.0, 1.0, minor_col)
        };
        draw_capsule_line_565(
            pixels,
            cx + a.cos() * r_in,
            cy + a.sin() * r_in,
            cx + a.cos() * r_outer,
            cy + a.sin() * r_outer,
            hw,
            col,
        );
    }
}

/// Draw one rounded HUD capsule with a main line and up to three centered sub-lines.
/// Width is shared by every line (capped at 216 px so the CPU/GPU capsules never overlap);
/// height and baselines grow only when optional readings are enabled.
fn draw_stacked_pill(
    pixels: &mut [u16],
    font: &FontArc,
    right_anchored: bool,
    lines: &[(String, PxScale, [u8; 4])],
    background: [u8; 4],
) -> u32 {
    let lines = &lines[..lines.len().min(4)];
    if lines.is_empty() {
        return 0;
    }
    let widths: Vec<f32> = lines
        .iter()
        .map(|(text, scale, _)| measure_text_width(font, *scale, text))
        .collect();
    let max_width = widths.iter().copied().fold(0.0f32, f32::max);
    let (y0, height, main_top): (u32, u32, f32) = match lines.len() {
        1 => (22, 44, 32.0),
        2 => (20, 72, 29.0),
        3 => (20, 99, 28.0),
        _ => (20, 126, 28.0),
    };
    let min_width = if lines.len() == 1 { 112 } else { 118 };
    let pill_width = (max_width.ceil() as u32 + 26).clamp(min_width, 216);
    let x0 = if right_anchored {
        FRAME_WIDTH as i32 - 20 - pill_width as i32
    } else {
        20
    } as u32;
    blend_rounded_rect_565(pixels, x0, y0, pill_width, height, 14, background);
    for (index, ((text, scale, color), width)) in lines.iter().zip(widths.iter()).enumerate() {
        let top = if index == 0 {
            main_top
        } else {
            match (lines.len(), index) {
                (2, 1) => 59.0,
                (3, 1) => 56.0,
                (3, 2) => 83.0,
                (4, 1) => 55.0,
                (4, 2) => 81.0,
                (4, 3) => 107.0,
                _ => 59.0,
            }
        };
        let x = x0 as f32 + (pill_width as f32 - *width) * 0.5;
        draw_text_565(pixels, font, *scale, text, x, top, *color);
    }
    pill_width
}

fn load_system_font() -> Option<FontArc> {
    let candidates = [
        r"C:\Windows\Fonts\segoeuib.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\consolab.ttf",
        r"C:\Windows\Fonts\arialbd.ttf",
        r"C:\Windows\Fonts\arial.ttf",
    ];
    for p in candidates {
        if Path::new(p).exists() {
            if let Ok(bytes) = std::fs::read(p) {
                if let Ok(font) = FontArc::try_from_vec(bytes) {
                    return Some(font);
                }
            }
        }
    }
    None
}

/// Free-layout captions can contain Chinese; Segoe UI Bold has no CJK glyphs. Prefer Microsoft
/// YaHei Bold (TTC index 0), then YaHei regular / SimHei, and finally the classic font.
fn load_free_layout_font() -> Option<FontArc> {
    for path in [r"C:\Windows\Fonts\msyhbd.ttc", r"C:\Windows\Fonts\msyh.ttc"] {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(font) = FontVec::try_from_vec_and_index(bytes, 0) {
                return Some(FontArc::new(font));
            }
        }
    }
    for path in [r"C:\Windows\Fonts\simhei.ttf", r"C:\Windows\Fonts\segoeuib.ttf"] {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(font) = FontArc::try_from_vec(bytes) {
                return Some(font);
            }
        }
    }
    load_system_font()
}

fn resize_cover_480_to_rgb565(img: &DynamicImage) -> Vec<u16> {
    let (w, h) = img.dimensions();
    let target = FRAME_WIDTH;
    let scale = (target as f32 / w as f32).max(target as f32 / h as f32);
    let new_w = (w as f32 * scale).round().max(target as f32) as u32;
    let new_h = (h as f32 * scale).round().max(target as f32) as u32;
    let resized = img.resize_exact(new_w, new_h, FilterType::Triangle);
    let crop_x = (new_w.saturating_sub(target)) / 2;
    let crop_y = (new_h.saturating_sub(target)) / 2;
    let cropped = resized.crop_imm(crop_x, crop_y, target, target).to_rgb8();

    let mut out = Vec::with_capacity(PIXEL_COUNT);
    for (index, px) in cropped.as_raw().chunks_exact(3).enumerate() {
        let x = (index as u32) % target;
        let y = (index as u32) / target;
        out.push(pack_rgb565_dithered(px[0], px[1], px[2], x, y));
    }
    out
}

fn decode_video_with_ffmpeg(path: &str, fps: u32, max_frames: usize) -> Result<Vec<Vec<u16>>, String> {
    let ffmpeg_bin = if Path::new(r"C:\tools\ffmpeg\bin\ffmpeg.exe").exists() {
        r"C:\tools\ffmpeg\bin\ffmpeg.exe"
    } else {
        "ffmpeg"
    };

    let vf = format!(
        "fps={fps},scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}",
        w = FRAME_WIDTH,
        h = FRAME_HEIGHT
    );

    let mut child = Command::new(ffmpeg_bin)
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            path,
            "-vf",
            &vf,
            "-frames:v",
            &max_frames.to_string(),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb565le",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动 ffmpeg: {e}"))?;

    let mut raw = Vec::new();
    if let Some(mut stdout) = child.stdout.take() {
        stdout
            .read_to_end(&mut raw)
            .map_err(|e| format!("读取 ffmpeg 输出失败: {e}"))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("等待 ffmpeg 失败: {e}"))?;

    if !output.status.success() && raw.is_empty() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffmpeg 解码错误: {err}"));
    }

    let frames: Vec<Vec<u16>> = raw
        .chunks_exact(FRAME_BYTES)
        .map(|chunk| {
            let mut f = Vec::with_capacity(PIXEL_COUNT);
            for pair in chunk.chunks_exact(2) {
                f.push(u16::from_le_bytes([pair[0], pair[1]]));
            }
            f
        })
        .collect();

    if frames.is_empty() {
        return Err("未能从视频中解码出有效帧".to_string());
    }
    Ok(frames)
}

#[inline]
pub(crate) fn pack_rgb565(r: u8, g: u8, b: u8) -> u16 {
    (((r as u16) & 0xF8) << 8) | (((g as u16) & 0xFC) << 3) | ((b as u16) >> 3)
}

/// Pack 8-bit RGB into RGB565 using 4x4 ordered (Bayer) dithering.
///
/// Plain RGB565 truncation turns smooth gradients into wide, flat bands. Applying a
/// per-pixel threshold before quantising keeps the local average colour unbiased while
/// trading visible stair-step bands for a much finer, less objectionable dither texture.
#[inline]
pub(crate) fn pack_rgb565_dithered(r: u8, g: u8, b: u8, x: u32, y: u32) -> u16 {
    let threshold = BAYER_4X4[(y & 3) as usize][(x & 3) as usize];
    // floor(channel / 255 * (levels - 1) + threshold / 16), kept in integer arithmetic.
    // Both 5-bit and 6-bit channels share the 255 * 16 denominator.
    let r5 = ((r as u32 * 496 + threshold * 255) / 4080).min(31) as u16;
    let g6 = ((g as u32 * 1008 + threshold * 255) / 4080).min(63) as u16;
    let b5 = ((b as u32 * 496 + threshold * 255) / 4080).min(31) as u16;
    (r5 << 11) | (g6 << 5) | b5
}

#[inline]
pub(crate) fn blend_pixel_565(dst: &mut u16, sr: u8, sg: u8, sb: u8, alpha: u16) {
    if alpha == 0 {
        return;
    }
    if alpha >= 255 {
        *dst = pack_rgb565(sr, sg, sb);
        return;
    }
    let px = *dst;
    let dr = (((px >> 11) & 0x1F) * 255 / 31) as u16;
    let dg = (((px >> 5) & 0x3F) * 255 / 63) as u16;
    let db = ((px & 0x1F) * 255 / 31) as u16;
    let inv = 255 - alpha;
    let r = ((sr as u16 * alpha + dr * inv) / 255) as u8;
    let g = ((sg as u16 * alpha + dg * inv) / 255) as u8;
    let b = ((sb as u16 * alpha + db * inv) / 255) as u8;
    *dst = pack_rgb565(r, g, b);
}

fn fill_circle_565(pixels: &mut [u16], cx: f32, cy: f32, radius: f32, rgba: [u8; 4]) {
    let min_x = ((cx - radius - 1.5).floor() as i32).max(0);
    let max_x = ((cx + radius + 1.5).ceil() as i32).min(FRAME_WIDTH as i32 - 1);
    let min_y = ((cy - radius - 1.5).floor() as i32).max(0);
    let max_y = ((cy + radius + 1.5).ceil() as i32).min(FRAME_HEIGHT as i32 - 1);
    let base_a = rgba[3] as f32;
    for y in min_y..=max_y {
        let dy = y as f32 + 0.5 - cy;
        let row_off = (y as u32 * FRAME_WIDTH) as usize;
        for x in min_x..=max_x {
            let dx = x as f32 + 0.5 - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = (radius + 0.7 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                let a = (cov * base_a).round() as u16;
                blend_pixel_565(&mut pixels[row_off + x as usize], rgba[0], rgba[1], rgba[2], a);
            }
        }
    }
}

fn draw_capsule_line_565(
    pixels: &mut [u16],
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    half_width: f32,
    rgba: [u8; 4],
) {
    let min_x = (x0.min(x1) - half_width - 1.5).floor().max(0.0) as i32;
    let max_x = (x0.max(x1) + half_width + 1.5).ceil().min(FRAME_WIDTH as f32 - 1.0) as i32;
    let min_y = (y0.min(y1) - half_width - 1.5).floor().max(0.0) as i32;
    let max_y = (y0.max(y1) + half_width + 1.5).ceil().min(FRAME_HEIGHT as f32 - 1.0) as i32;
    let vx = x1 - x0;
    let vy = y1 - y0;
    let len_sq = (vx * vx + vy * vy).max(1e-6);
    let base_a = rgba[3] as f32;

    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        let row_off = (y as u32 * FRAME_WIDTH) as usize;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let t = (((px - x0) * vx + (py - y0) * vy) / len_sq).clamp(0.0, 1.0);
            let dx = px - (x0 + t * vx);
            let dy = py - (y0 + t * vy);
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = (half_width + 0.75 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                let a = (cov * base_a).round() as u16;
                blend_pixel_565(&mut pixels[row_off + x as usize], rgba[0], rgba[1], rgba[2], a);
            }
        }
    }
}

pub(crate) fn draw_ring_arc_565(
    pixels: &mut [u16],
    cx: f32,
    cy: f32,
    radius: f32,
    half_width: f32,
    start_angle: f32,
    sweep_angle: f32,
    rgba: [u8; 4],
) {
    let outer = radius + half_width + 1.5;
    let min_x = (cx - outer).floor().max(0.0) as i32;
    let max_x = (cx + outer).ceil().min(FRAME_WIDTH as f32 - 1.0) as i32;
    let min_y = (cy - outer).floor().max(0.0) as i32;
    let max_y = (cy + outer).ceil().min(FRAME_HEIGHT as f32 - 1.0) as i32;
    let base_a = rgba[3] as f32;
    let full = sweep_angle >= std::f32::consts::TAU - 0.001;

    for y in min_y..=max_y {
        let dy = y as f32 + 0.5 - cy;
        let row_off = (y as u32 * FRAME_WIDTH) as usize;
        for x in min_x..=max_x {
            let dx = x as f32 + 0.5 - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            let radial_cov = (half_width + 0.75 - (dist - radius).abs()).clamp(0.0, 1.0);
            if radial_cov <= 0.0 {
                continue;
            }
            if !full {
                let ang = (dy.atan2(dx) - start_angle).rem_euclid(std::f32::consts::TAU);
                if ang > sweep_angle {
                    continue;
                }
            }
            let a = (radial_cov * base_a).round() as u16;
            blend_pixel_565(&mut pixels[row_off + x as usize], rgba[0], rgba[1], rgba[2], a);
        }
    }
}

pub(crate) fn blend_rounded_rect_565(pixels: &mut [u16], x0: u32, y0: u32, w: u32, h: u32, radius: u32, rgba: [u8; 4]) {
    let alpha = rgba[3] as u16;
    let r_sq = (radius * radius) as i32;

    for dy in 0..h {
        let py = y0 + dy;
        if py >= FRAME_HEIGHT {
            continue;
        }
        let row_off = (py * FRAME_WIDTH) as usize;
        for dx in 0..w {
            let px = x0 + dx;
            if px >= FRAME_WIDTH {
                continue;
            }
            let cx = if dx < radius {
                Some(radius as i32 - dx as i32)
            } else if dx >= w - radius {
                Some(dx as i32 - (w - radius - 1) as i32)
            } else {
                None
            };
            let cy = if dy < radius {
                Some(radius as i32 - dy as i32)
            } else if dy >= h - radius {
                Some(dy as i32 - (h - radius - 1) as i32)
            } else {
                None
            };
            if let (Some(rx), Some(ry)) = (cx, cy) {
                if rx * rx + ry * ry > r_sq {
                    continue;
                }
            }
            blend_pixel_565(&mut pixels[row_off + px as usize], rgba[0], rgba[1], rgba[2], alpha);
        }
    }

}

pub(crate) fn measure_text_width(font: &FontArc, scale: PxScale, text: &str) -> f32 {
    let scaled = font.as_scaled(scale);
    let mut total_w = 0.0f32;
    let mut prev = None;
    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        if let Some(p) = prev {
            total_w += scaled.kern(p, gid);
        }
        total_w += scaled.h_advance(gid);
        prev = Some(gid);
    }
    total_w
}

fn draw_text_565(
    pixels: &mut [u16],
    font: &FontArc,
    scale: PxScale,
    text: &str,
    mut x_cursor: f32,
    y_top: f32,
    rgba: [u8; 4],
) {
    let scaled = font.as_scaled(scale);
    let baseline = y_top + scaled.ascent();
    let mut prev = None;
    let base_alpha = rgba[3] as f32;

    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        if let Some(p) = prev {
            x_cursor += scaled.kern(p, gid);
        }
        let glyph = gid.with_scale_and_position(scale, ab_glyph::point(x_cursor, baseline));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, cov| {
                let px = bounds.min.x as i32 + gx as i32;
                let py = bounds.min.y as i32 + gy as i32;
                if px >= 0 && py >= 0 && px < FRAME_WIDTH as i32 && py < FRAME_HEIGHT as i32 {
                    let a = (cov * base_alpha).round().clamp(0.0, 255.0) as u16;
                    let idx = (py as u32 * FRAME_WIDTH + px as u32) as usize;
                    blend_pixel_565(&mut pixels[idx], rgba[0], rgba[1], rgba[2], a);
                }
            });
        }
        x_cursor += scaled.h_advance(gid);
        prev = Some(gid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_normalizes_to_supported_quadrants() {
        for (input, expected) in [(0, 0), (90, 90), (180, 180), (270, 270), (360, 0), (450, 90), (45, 0)] {
            assert_eq!(normalize_rotation(input), expected, "input={input}");
        }
    }

    #[test]
    fn rotation_maps_corners_clockwise() {
        let w = FRAME_WIDTH as usize;
        let h = FRAME_HEIGHT as usize;
        let mut src = vec![0u16; PIXEL_COUNT];
        src[0] = 1; // top-left
        src[w - 1] = 2; // top-right
        src[(h - 1) * w + (w - 1)] = 3; // bottom-right
        src[(h - 1) * w] = 4; // bottom-left
        let mut dst = vec![0u16; PIXEL_COUNT];

        rotate_pixels(&src, &mut dst, 90);
        assert_eq!(dst[w - 1], 1);
        assert_eq!(dst[(h - 1) * w + (w - 1)], 2);
        assert_eq!(dst[(h - 1) * w], 3);
        assert_eq!(dst[0], 4);

        rotate_pixels(&src, &mut dst, 180);
        assert_eq!(dst[(h - 1) * w + (w - 1)], 1);
        assert_eq!(dst[(h - 1) * w], 2);
        assert_eq!(dst[0], 3);
        assert_eq!(dst[w - 1], 4);

        rotate_pixels(&src, &mut dst, 270);
        assert_eq!(dst[(h - 1) * w], 1);
        assert_eq!(dst[0], 2);
        assert_eq!(dst[w - 1], 3);
        assert_eq!(dst[(h - 1) * w + (w - 1)], 4);
    }

    #[test]
    fn ordered_dither_breaks_up_midpoint_without_changing_average_colour() {
        use std::collections::HashSet;

        let mut r_levels = HashSet::new();
        let mut g_levels = HashSet::new();
        let mut b_levels = HashSet::new();
        let mut r_sum = 0u32;
        let mut g_sum = 0u32;
        let mut b_sum = 0u32;
        const SAMPLES: u32 = 16 * 16;

        // 128 is almost exactly half-way between adjacent 5-bit levels and just below a
        // 6-bit midpoint. Ordered dithering must distribute each channel over both
        // neighbouring levels while keeping the 4x4-tile mean close to the input colour.
        for y in 0..16u32 {
            for x in 0..16u32 {
                let px = pack_rgb565_dithered(128, 128, 128, x, y);
                let r5 = (px >> 11) & 0x1F;
                let g6 = (px >> 5) & 0x3F;
                let b5 = px & 0x1F;
                r_levels.insert(r5);
                g_levels.insert(g6);
                b_levels.insert(b5);
                r_sum += ((r5 as u32) << 3) | ((r5 as u32) >> 2);
                g_sum += ((g6 as u32) << 2) | ((g6 as u32) >> 4);
                b_sum += ((b5 as u32) << 3) | ((b5 as u32) >> 2);
            }
        }

        assert_eq!(r_levels, HashSet::from([15u16, 16]));
        assert_eq!(g_levels, HashSet::from([31u16, 32]));
        assert_eq!(b_levels, HashSet::from([15u16, 16]));
        // RGB565 expansion itself has half-step rounding; the tile mean must stay within
        // half of one 8-bit level of the original input.
        assert!((r_sum as f32 / SAMPLES as f32 - 128.0).abs() <= 0.51);
        assert!((g_sum as f32 / SAMPLES as f32 - 128.0).abs() <= 0.51);
        assert!((b_sum as f32 / SAMPLES as f32 - 128.0).abs() <= 0.51);

        // Exact endpoints stay constant instead of shimmering.
        for y in 0..4u32 {
            for x in 0..4u32 {
                assert_eq!(pack_rgb565_dithered(0, 0, 0, x, y), 0x0000);
                assert_eq!(pack_rgb565_dithered(255, 255, 255, x, y), 0xFFFF);
            }
        }
    }

    #[test]
    fn preview_downsample_averages_each_2x2_block() {
        let mut comp = FrameCompositor::new(&BuiltinTheme::Glacier);
        let w = FRAME_WIDTH as usize;
        let h = FRAME_HEIGHT as usize;
        let mut frame = vec![0u16; PIXEL_COUNT];
        for y in 0..h {
            for x in 0..w {
                frame[y * w + x] = match (x % 2, y % 2) {
                    (0, 0) => 0xF800, // red
                    (1, 0) => 0x07E0, // green
                    (0, 1) => 0x001F, // blue
                    _ => 0xFFFF,      // white
                };
            }
        }
        comp.frames_rgb565 = vec![frame];
        comp.frame_index = 0;

        let rgba = comp.current_preview_rgba240();
        assert_eq!(rgba.len(), 240 * 240 * 4);
        // Averaging red/green/blue/white gives neutral mid-grey; nearest-neighbour sampling
        // would instead return the top-left red sample and make both preview and dither
        // patterns alias badly.
        for pixel in rgba.chunks_exact(4).take(1024) {
            assert_eq!(pixel, [128, 128, 128, 255]);
        }
    }

}
