//! Standalone hardware diagnostic for the Valkyrie VK V36 AMG MS9132 panel.
//!
//! Usage: msdiag [frames] [fps]
//! Pushes an animated 480x480 RGB565 test card: four colored orientation quadrants plus
//! a yellow marker sweeping left-to-right across the middle.

use ms9132_driver::{Ms9132Display, FRAME_HEIGHT, FRAME_WIDTH};
use std::time::{Duration, Instant};

fn pack(r: u8, g: u8, b: u8) -> u16 {
    (((r as u16) >> 3) << 11) | (((g as u16) >> 2) << 5) | ((b as u16) >> 3)
}

fn make_test_card(frame: u32) -> Vec<u8> {
    let w = FRAME_WIDTH as usize;
    let h = FRAME_HEIGHT as usize;
    let mut pixels = vec![0u16; w * h];
    let red = pack(255, 0, 0);
    let green = pack(0, 255, 0);
    let blue = pack(0, 0, 255);
    let white = pack(255, 255, 255);
    let yellow = pack(255, 255, 0);
    let black = pack(0, 0, 0);
    for y in 0..h {
        for x in 0..w {
            let mut c = match (x < w / 2, y < h / 2) {
                (true, true) => red,
                (false, true) => green,
                (true, false) => blue,
                (false, false) => white,
            };
            // Static center cross to verify geometry / scaling.
            if (x as i32 - (w as i32 / 2)).abs() < 2 && (y as i32 - 224).abs() < 100 {
                c = black;
            }
            if (y as i32 - (h as i32 / 2)).abs() < 2 && (x as i32 - 240).abs() < 160 {
                c = black;
            }
            // Sweeping marker: 32 px wide, 160 px tall.
            let marker_x = ((frame as usize * 8) % w).min(w - 1);
            if x >= marker_x && x < marker_x + 32 && y >= 160 && y < 320 {
                c = yellow;
            }
            pixels[y * w + x] = c;
        }
    }
    let mut bytes = Vec::with_capacity(pixels.len() * 2);
    for px in pixels {
        bytes.extend_from_slice(&px.to_le_bytes());
    }
    bytes
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let frames: u32 = args
        .get(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(120);
    let fps: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(30).max(1);

    println!("VK V36 AMG MS9132 diagnostic: {FRAME_WIDTH}x{FRAME_HEIGHT}, {frames} frames @ {fps} fps");
    println!("libusb0 runtime available: {}", ms9132_driver::libusb_api_available());

    let mut display = Ms9132Display::new();
    if let Err(e) = display.connect() {
        eprintln!("CONNECT FAILED: {e}");
        std::process::exit(1);
    }
    println!("CONNECTED (HID init command warnings: {})", display.init_warnings());
    let interval = Duration::from_secs_f64(1.0 / fps as f64);
    for i in 0..frames {
        let started = Instant::now();
        let card = make_test_card(i);
        match display.push_frame(&card) {
            Ok(()) => {
                if i < 5 || i + 1 == frames || i % (fps.max(1) * 5) == 0 {
                    println!(
                        "frame {}/{} OK in {:.1} ms (total sent {})",
                        i + 1,
                        frames,
                        started.elapsed().as_secs_f64() * 1000.0,
                        display.frames_sent()
                    );
                }
            }
            Err(e) => {
                eprintln!("frame {}/{} FAILED: {e}", i + 1, frames);
                std::process::exit(1);
            }
        }
        let rest = interval.saturating_sub(started.elapsed());
        if !rest.is_zero() {
            std::thread::sleep(rest);
        }
    }
    display.disconnect();
    println!("DONE: {} frames pushed, disconnected cleanly", frames);
}
