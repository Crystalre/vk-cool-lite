//! MacroSilicon MS9132 USB display driver for the Valkyrie VK V36 AMG cooler.
//!
//! Hardware: `USB\VID_345F&PID_9132` (MS USB Display)
//!   * `MI_00` HID feature reports (9 bytes, report id 0) -> init / geometry / keep-alive
//!   * `MI_03` bulk OUT endpoint 0x04, bound to libusb-win32 (`libusb0.sys`) -> pixel stream
//!
//! The panel is a 480x480 IPS LCD driven with VIC 143 and YUV422 (UYVY, format code 0x22).
//! Those values were read back from the official WinUsbDisplay driver log on this machine:
//!   `[usb] set_video_in: 480x480, color=0x22, colSel=0x0`
//!   `[usb] set_video_out: vic=143, color=0x0, 480x480`
//!   `start screen for data size 460816`
//!
//! IMPORTANT: never call `usb_reset` / reset the USB device. The MS9132 firmware hangs
//! until its parent hub is restarted. This crate only claims interface 3 and closes handles.

mod uyvy;
mod win;

use std::time::Duration;

pub use uyvy::UyvyTables;

pub const MS_VID: u16 = 0x345F;
pub const MS_PID: u16 = 0x9132;

pub const FRAME_WIDTH: u32 = 480;
pub const FRAME_HEIGHT: u32 = 480;
/// Size of one RGB565 frame produced by the compositor.
pub const FRAME_BYTES: usize = (FRAME_WIDTH * FRAME_HEIGHT * 2) as usize; // 460,800
/// Size of one MS9132 wire frame: 8-byte header + UYVY pixels + 8-byte footer.
pub const WIRE_BYTES: usize = FRAME_BYTES + 16; // 460,816

pub const VIC_V36_AMG: u8 = 143;
pub const PIXFMT_YUV422: u8 = 0x22;

const BULK_INTERFACE: i32 = 3;
const EP_OUT: u8 = 0x04;
/// 64 KiB bulk chunks, matching the known-good MS9132 sender implementation.
const BULK_CHUNK: usize = 64 * 1024;
const BULK_TIMEOUT_MS: i32 = 2000;
/// Official software commits about every 38 frames; 30 is the community-validated value.
const COMMIT_EVERY: u64 = 30;

/// 8-byte big-endian frame header for a full 480x480 refresh:
/// FF 00 | x/16=0 | y(BE16)=0 | width/16=30 | height(BE16)=480
const FRAME_HEADER: [u8; 8] = [0xFF, 0x00, 0x00, 0x00, 0x00, 0x1E, 0x01, 0xE0];
const FRAME_FOOTER: [u8; 8] = [0xFF, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];

/// Build the MS9132 HID initialization sequence: 76 feature-report payloads of 8 bytes each.
///
/// Sequence structure comes from the open-source LcdFusion / valkyrie-240-lcd work validated
/// on MS9132 hardware; geometry is parameterised for the V36 AMG's 480x480 / VIC 143 panel.
pub fn build_init_sequence() -> Vec<([u8; 8], bool)> {
    let mut seq: Vec<([u8; 8], bool)> = Vec::with_capacity(76);
    macro_rules! cmd {
        ($need_read:expr, $($b:expr),+) => {{
            let mut payload = [0u8; 8];
            let bytes = [$($b as u8),+];
            payload[..bytes.len()].copy_from_slice(&bytes);
            seq.push((payload, $need_read));
        }};
    }

    // --- Transfer mode / screen gate ------------------------------------------------
    cmd!(false, 0xA6, 0x03, 0x03);
    cmd!(true, 0xB5, 0xC5, 0x58);
    cmd!(false, 0xB6, 0xDE, 0xEE, 0x01);
    cmd!(false, 0xA6, 0x07, 0x01, 0x02);
    cmd!(true, 0xB5, 0xC4, 0x54);
    cmd!(false, 0xA6, 0x05, 0x00);
    cmd!(true, 0xB5, 0xC5, 0x55);
    cmd!(true, 0xB5, 0xF0, 0x04);
    cmd!(false, 0xB6, 0xF0, 0x04, 0x6D); // addr 0xf004 <- 0x6d

    // --- Panel controller registers / gamma ramp (required to light the panel) ------
    for addr in [0xE0u8, 0xE8, 0xF0, 0xF8] {
        cmd!(true, 0xF5, 0x00, 0x1F, addr);
    }
    cmd!(true, 0xB5, 0xC4, 0x24);
    cmd!(true, 0xB5, 0xC6, 0x50);
    cmd!(true, 0xB5, 0xC3, 0x0F);
    cmd!(true, 0xB5, 0xFF, 0x00);
    cmd!(true, 0xB5, 0xF0, 0x00);
    cmd!(true, 0xB5, 0x00, 0x31);
    cmd!(true, 0xB5, 0x00, 0x30);
    cmd!(true, 0xB5, 0x00, 0x32);
    cmd!(true, 0xB5, 0x00, 0x32);
    let mut value = 0x00u16;
    while value <= 0x7C {
        cmd!(true, 0xB5, 0xC0, value as u8);
        value += 4;
    }
    for addr in [0xE0u8, 0xE8, 0xF0, 0xF8] {
        cmd!(true, 0xF5, 0x00, 0x1F, addr);
    }
    cmd!(true, 0xB5, 0x00, 0x32);

    // --- Geometry / enable: A6 01 = pixel format+size, A6 02 = VIC -------------------
    cmd!(false, 0xA6, 0x05, 0x00);
    cmd!(true, 0xB5, 0xC5, 0x55);
    cmd!(true, 0xB5, 0xF5, 0x07);
    cmd!(false, 0xB6, 0xF5, 0x07, 0x02); // addr 0xf507 <- 0x02 (mem freeze)
    cmd!(false, 0xA6, 0x04, 0x00);
    cmd!(true, 0xB5, 0xC5, 0x55);
    cmd!(true, 0xB5, 0x00, 0x32);
    cmd!(false, 0xA6, 0x03, 0x03);
    cmd!(true, 0xB5, 0xC5, 0x58);

    // A6 01 [W:BE16] [H:BE16] [FMT] [colSel]
    cmd!(
        false,
        0xA6,
        0x01,
        (FRAME_WIDTH >> 8) as u8,
        FRAME_WIDTH as u8,
        (FRAME_HEIGHT >> 8) as u8,
        FRAME_HEIGHT as u8,
        PIXFMT_YUV422,
        0x00
    );
    cmd!(true, 0xB5, 0xC5, 0x55);
    // A6 02 [VIC] [colSel] [W:BE16] [H:BE16]
    cmd!(
        true,
        0xA6,
        0x02,
        VIC_V36_AMG,
        0x00,
        (FRAME_WIDTH >> 8) as u8,
        FRAME_WIDTH as u8,
        (FRAME_HEIGHT >> 8) as u8,
        FRAME_HEIGHT as u8
    );

    // --- Finish: release mem freeze, enable video output -----------------------------
    cmd!(false, 0xA6, 0x04, 0x01, 0x00);
    cmd!(true, 0xB5, 0xC5, 0x55);
    cmd!(false, 0xB6, 0xF2, 0x4E, 0x00);
    cmd!(true, 0xB5, 0x00, 0x32);
    cmd!(true, 0xB5, 0xF2, 0x42, 0x00);

    seq
}

/// Send after the first frame, otherwise the panel stays in mem-freeze and never refreshes.
const POST_FRAME_SEQUENCE: [([u8; 8], bool); 4] = [
    ([0xB5, 0xF5, 0x07, 0, 0, 0, 0, 0], true),
    ([0xB6, 0xF5, 0x07, 0x00, 0, 0, 0, 0], false),
    ([0xA6, 0x05, 0x01, 0x00, 0, 0, 0, 0], false),
    ([0xB5, 0xC5, 0x55, 0, 0, 0, 0, 0], true),
];
const COMMIT_CMD: [u8; 8] = [0xB5, 0x00, 0x32, 0, 0, 0, 0, 0];

pub struct Ms9132Display {
    control: Option<win::HidControl>,
    bulk: Option<win::BulkHandle>,
    tables: UyvyTables,
    wire: Vec<u8>,
    frames_sent: u64,
    first_frame_done: bool,
    frames_since_commit: u64,
    consecutive_errors: u32,
    init_warnings: usize,
    last_error: Option<String>,
}

impl Ms9132Display {
    pub fn new() -> Self {
        let mut wire = vec![0u8; WIRE_BYTES];
        wire[..8].copy_from_slice(&FRAME_HEADER);
        wire[WIRE_BYTES - 8..].copy_from_slice(&FRAME_FOOTER);
        Self {
            control: None,
            bulk: None,
            tables: UyvyTables::new(),
            wire,
            frames_sent: 0,
            first_frame_done: false,
            frames_since_commit: 0,
            consecutive_errors: 0,
            init_warnings: 0,
            last_error: None,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.control.is_some() && self.bulk.is_some()
    }

    pub fn frames_sent(&self) -> u64 {
        self.frames_sent
    }

    /// Number of HID init commands that returned an error during the last connect.
    pub fn init_warnings(&self) -> usize {
        self.init_warnings
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.clone()
    }

    /// Open HID MI_00, run the 76-command panel init, then claim bulk interface 3 on MI_03.
    pub fn connect(&mut self) -> Result<(), String> {
        self.disconnect();

        let control = win::HidControl::open().map_err(|e| {
            let msg = format!("打开 HID 控制接口 (345F:9132 MI_00) 失败: {e}");
            self.last_error = Some(msg.clone());
            msg
        })?;

        let mut warnings = 0usize;
        for (payload, need_read) in build_init_sequence() {
            match control.set_feature(&payload) {
                Ok(()) => {
                    if need_read {
                        let _ = control.get_feature();
                    }
                }
                Err(_) => warnings += 1,
            }
        }
        self.init_warnings = warnings;

        let bulk = match win::BulkHandle::open() {
            Ok(b) => b,
            Err(e) => {
                let msg = format!("打开 MS9132 像素通道 (MI_03 / libusb0) 失败: {e}");
                self.last_error = Some(msg.clone());
                return Err(msg);
            }
        };

        self.control = Some(control);
        self.bulk = Some(bulk);
        self.frames_sent = 0;
        self.first_frame_done = false;
        self.frames_since_commit = 0;
        self.consecutive_errors = 0;
        if warnings == 0 {
            self.last_error = None;
        } else {
            self.last_error = Some(format!("HID 初始化有 {warnings} 条命令返回错误"));
        }
        Ok(())
    }

    /// Release both handles. Never resets the USB device (MS9132 firmware would hang).
    pub fn disconnect(&mut self) {
        // Drop the bulk handle first: release interface 3, then close.
        self.bulk = None;
        self.control = None;
        self.first_frame_done = false;
    }

    fn hid_command(&self, payload: &[u8; 8], need_read: bool) -> Result<(), String> {
        let control = self.control.as_ref().ok_or("HID 控制接口未连接")?;
        control.set_feature(payload)?;
        if need_read {
            control.get_feature()?;
        }
        Ok(())
    }

    fn post_first_frame_sequence(&self) {
        for (payload, need_read) in POST_FRAME_SEQUENCE {
            let _ = self.hid_command(&payload, need_read);
        }
    }

    fn commit(&self) {
        let _ = self.hid_command(&COMMIT_CMD, true);
    }

    fn write_wire(&self) -> Result<(), String> {
        let bulk = self.bulk.as_ref().ok_or("USB 像素通道未连接")?;
        bulk.write_all(&self.wire)
    }

    /// Convert an RGB565 (little-endian) frame from the compositor to UYVY and push it.
    pub fn push_frame(&mut self, frame_rgb565: &[u8]) -> Result<(), String> {
        if frame_rgb565.len() != FRAME_BYTES {
            return Err(format!(
                "帧长度异常: {} (期望 {FRAME_BYTES})",
                frame_rgb565.len()
            ));
        }
        if !self.is_connected() {
            self.connect()?;
        }

        self.tables
            .rgb565le_to_uyvy(frame_rgb565, &mut self.wire[8..8 + FRAME_BYTES]);

        if let Err(first_err) = self.write_wire() {
            // Recover from a transient endpoint stall and retry the same frame once.
            if let Some(bulk) = self.bulk.as_ref() {
                let _ = bulk.clear_halt(EP_OUT);
                std::thread::sleep(Duration::from_millis(8));
            }
            match self.write_wire() {
                Ok(()) => {}
                Err(second_err) => {
                    self.consecutive_errors += 1;
                    let msg = format!("{first_err}; 重试失败: {second_err}");
                    self.last_error = Some(msg.clone());
                    if self.consecutive_errors >= 3 {
                        self.disconnect();
                    }
                    return Err(msg);
                }
            }
        }

        self.consecutive_errors = 0;
        if self.init_warnings == 0 {
            self.last_error = None;
        }
        self.frames_sent += 1;
        self.after_frame();
        Ok(())
    }

    fn after_frame(&mut self) {
        if !self.first_frame_done {
            self.post_first_frame_sequence();
            self.first_frame_done = true;
            self.frames_since_commit = 0;
        } else {
            self.frames_since_commit += 1;
            if self.frames_since_commit >= COMMIT_EVERY {
                self.commit();
                self.frames_since_commit = 0;
            }
        }
    }
}

impl Default for Ms9132Display {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Ms9132Display {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// A small helper so binaries can check the raw FFI path without constructing the driver.
pub fn libusb_api_available() -> bool {
    win::LibusbApi::get().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_sequence_matches_ms9132_layout() {
        let seq = build_init_sequence();
        assert_eq!(seq.len(), 76, "expected exactly 76 HID commands");
        // First and last commands from the validated MS9132 sequence.
        assert_eq!(seq[0].0[..3], [0xA6, 0x03, 0x03]);
        assert_eq!(seq[75].0[..4], [0xB5, 0xF2, 0x42, 0x00]);
        // Geometry for 480x480, YUV422, VIC 143.
        assert!(seq
            .iter()
            .any(|(p, _)| p == &[0xA6, 0x01, 0x01, 0xE0, 0x01, 0xE0, 0x22, 0x00]));
        assert!(seq
            .iter()
            .any(|(p, _)| p == &[0xA6, 0x02, 0x8F, 0x00, 0x01, 0xE0, 0x01, 0xE0]));
        // Gamma ramp: 0x00..=0x7C step 4 => 32 commands.
        let gamma = seq
            .iter()
            .filter(|(p, _)| p[..3] == [0xB5, 0xC0, 0x00] || p[..2] == [0xB5, 0xC0])
            .count();
        assert_eq!(gamma, 32);
    }

    #[test]
    fn wire_frame_size_is_official_460816() {
        assert_eq!(WIRE_BYTES, 460_816);
        assert_eq!(FRAME_HEADER, [0xFF, 0x00, 0x00, 0x00, 0x00, 0x1E, 0x01, 0xE0]);
        assert_eq!(FRAME_FOOTER, [0xFF, 0xC0, 0, 0, 0, 0, 0, 0]);
    }
}
