//! Tauri-facing adapter around the standalone `ms9132-driver` crate.
//!
//! Adapted for the Valkyrie VK V36 AMG (MS9132 bridge, VID 345F / PID 9132, 480x480).
//! The original Vk-Copl-08 / MSDisplay v2 code path (374A:A005) is intentionally replaced:
//! the V36 AMG uses HID feature reports on MI_00 plus a libusb-win32 bulk endpoint on MI_03.

pub use ms9132_driver::{FRAME_BYTES, FRAME_HEIGHT, FRAME_WIDTH};
use ms9132_driver::Ms9132Display;

#[derive(Debug, Clone, serde::Serialize)]
pub struct DeviceStatus {
    pub connected: bool,
    pub device_name: String,
    pub resolution: String,
    pub error: Option<String>,
}

pub struct UsbDisplay {
    inner: Ms9132Display,
}

impl UsbDisplay {
    pub fn new() -> Self {
        Self {
            inner: Ms9132Display::new(),
        }
    }

    pub fn is_connected(&self) -> bool {
        self.inner.is_connected()
    }

    pub fn status(&self) -> DeviceStatus {
        DeviceStatus {
            connected: self.inner.is_connected(),
            device_name: "VK V36 AMG · MS USB Display".to_string(),
            resolution: format!("{}x{}", FRAME_WIDTH, FRAME_HEIGHT),
            error: self.inner.last_error(),
        }
    }

    /// Open HID MI_00, run the V36 AMG panel init, then claim bulk MI_03 through libusb0.
    pub fn connect(&mut self) -> Result<(), String> {
        self.inner.connect()
    }

    pub fn disconnect(&mut self) {
        self.inner.disconnect();
    }

    /// Push one 480x480 RGB565 frame. The driver converts it to BT.601 UYVY and wraps it in
    /// the MS9132 460,816-byte wire frame, then handles post-first-frame and keep-alive commands.
    pub fn push_frame(&mut self, frame_rgb565: &[u8]) -> Result<(), String> {
        self.inner.push_frame(frame_rgb565)
    }
}

impl Default for UsbDisplay {
    fn default() -> Self {
        Self::new()
    }
}
