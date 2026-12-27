//! Read-only Nuvoton NCT6799D tachometer reader through PawnIO's signed LpcIO module.
//!
//! Verified board: ASUS ROG CROSSHAIR X670E GENE (NCT6799D, chip ID 0xD802).
//! Channel mapping follows the board's FanControl configuration:
//!   fan/0 = chassis fan (0x4B0), fan/1 = CPU fan (0x4B2).
//! Only fan-count registers are read. No fan control, PWM, temperature or configuration
//! register is written. Configuration-mode selectors are restored and the ISA bus mutex
//! shared with other monitoring utilities is respected.

use std::ffi::c_void;
use std::ptr;
use std::time::{Duration, Instant};

const MODULE: &[u8] = include_bytes!("../resources/LpcIO.bin");
const DEVICE_TYPE: u32 = 41394u32 << 16;
const IOCTL_PIO_LOAD_BINARY: u32 = DEVICE_TYPE | (0x821u32 << 2);
const IOCTL_PIO_EXECUTE_FN: u32 = DEVICE_TYPE | (0x841u32 << 2);
const FN_NAME_LENGTH: usize = 32;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;

const NCT6799D_ID: u16 = 0xD802;
/// 13-bit fan tachometer count registers for CPU fan = channel 1.
const CPU_FAN_COUNT: u16 = 0x04B2;
const FAN_COUNT_MAX: u32 = 0x1FFF;
const FAN_COUNT_MIN: u32 = 0x15;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_ABANDONED: u32 = 0x80;

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        lp_file_name: *const u16,
        dw_desired_access: u32,
        dw_share_mode: u32,
        lp_security_attributes: *mut c_void,
        dw_creation_disposition: u32,
        dw_flags_and_attributes: u32,
        h_template_file: *mut c_void,
    ) -> *mut c_void;
    fn DeviceIoControl(
        h_device: *mut c_void,
        dw_io_control_code: u32,
        lp_in_buffer: *const u8,
        n_in_buffer_size: u32,
        lp_out_buffer: *mut u8,
        n_out_buffer_size: u32,
        lp_bytes_returned: *mut u32,
        lp_overlapped: *mut c_void,
    ) -> i32;
    fn CloseHandle(h_object: *mut c_void) -> i32;
    fn CreateMutexW(
        lp_mutex_attributes: *mut c_void,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> *mut c_void;
    fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
    fn ReleaseMutex(h_mutex: *mut c_void) -> i32;
}

struct PawnModule {
    handle: *mut c_void,
}

impl Drop for PawnModule {
    fn drop(&mut self) {
        if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

impl PawnModule {
    fn open(module: &[u8]) -> Option<Self> {
        let path: Vec<u16> = "\\\\?\\GLOBALROOT\\Device\\PawnIO\0".encode_utf16().collect();
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null_mut(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return None;
        }
        let mut returned = 0u32;
        let loaded = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_PIO_LOAD_BINARY,
                module.as_ptr(),
                module.len() as u32,
                ptr::null_mut(),
                0,
                &mut returned,
                ptr::null_mut(),
            )
        };
        if loaded == 0 {
            unsafe {
                CloseHandle(handle);
            }
            None
        } else {
            Some(Self { handle })
        }
    }
}

/// Cross-process ISA-bus lock used by LibreHardwareMonitor/FanControl/HWiNFO.
struct IsaGuard {
    handle: *mut c_void,
}

impl IsaGuard {
    fn acquire() -> Option<Self> {
        let name: Vec<u16> = "Global\\Access_ISABUS.HTP.Method\0".encode_utf16().collect();
        let handle = unsafe { CreateMutexW(ptr::null_mut(), 0, name.as_ptr()) };
        if handle.is_null() {
            return None;
        }
        match unsafe { WaitForSingleObject(handle, 900) } {
            WAIT_OBJECT_0 => Some(Self { handle }),
            WAIT_ABANDONED => {
                unsafe {
                    CloseHandle(handle);
                }
                None
            }
            _ => {
                unsafe {
                    CloseHandle(handle);
                }
                None
            }
        }
    }
}

impl Drop for IsaGuard {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.handle);
            CloseHandle(self.handle);
        }
    }
}

struct LpcFan {
    _module: PawnModule,
    base: u16,
}

impl LpcFan {
    fn open() -> Result<Self, &'static str> {
        let module = PawnModule::open(MODULE).ok_or("无法加载 PawnIO 主板监控模块")?;
        let mut fan = Self { _module: module, base: 0 };
        for (slot, port) in [(0u64, 0x2Eu64), (1, 0x4E)] {
            fan.call(b"ioctl_select_slot", &[slot], false)?;
            fan.call(b"ioctl_pio_outb", &[port, 0x87], false)?;
            fan.call(b"ioctl_pio_outb", &[port, 0x87], false)?;
            let found = fan.identify_at(port);
            fan.call(b"ioctl_pio_outb", &[port, 0xAA], false)?;
            match found? {
                Some(base) => {
                    fan.base = base;
                    return Ok(fan);
                }
                None => continue,
            }
        }
        Err("未识别到 Nuvoton NCT6799D")
    }

    /// Called in Super I/O configuration mode. Returns Ok(None) for a different chip.
    fn identify_at(&self, port: u64) -> Result<Option<u16>, &'static str> {
        if self.call(b"ioctl_superio_inw", &[0x20], true)? != u64::from(NCT6799D_ID) {
            return Ok(None);
        }
        if self.call(b"ioctl_superio_inw", &[0x20], true)? != u64::from(NCT6799D_ID) {
            return Err("NCT6799D 芯片 ID 校验失败");
        }
        let prior = self.call(b"ioctl_superio_inb", &[7], true)?;
        if prior > 255 {
            return Err("无法读取 NCT6799D 逻辑设备选择");
        }
        // Hardware-monitor logical device (LDN 0x0B).
        self.call(b"ioctl_superio_outb", &[7, 0x0B], false)?;
        if self.call(b"ioctl_superio_inb", &[7], true)? != 0x0B {
            self.call(b"ioctl_superio_outb", &[7, prior], false)?;
            return Err("NCT6799D 逻辑设备选择失败");
        }
        let active = self.call(b"ioctl_superio_inb", &[0x30], true)?;
        if active == 255 || active & 1 == 0 {
            self.call(b"ioctl_superio_outb", &[7, prior], false)?;
            return Err("NCT6799D 硬件监控未启用");
        }
        // Discover I/O BARs, then re-select the monitor LDN and validate its base twice.
        self.call(b"ioctl_find_bars", &[], false)?;
        self.call(b"ioctl_superio_outb", &[7, 0x0B], false)?;
        let base = self.call(b"ioctl_superio_inw", &[0x60], true)?;
        let verify = self.call(b"ioctl_superio_inw", &[0x60], true)?;
        self.call(b"ioctl_superio_outb", &[7, prior], false)?;
        let _ = port;
        if base != verify || !(0x100..=0xFFFF).contains(&base) || (base & 0xF007) != 0 {
            return Err("NCT6799D 监控基址校验失败");
        }
        Ok(Some(base as u16))
    }

    fn call(&self, name: &'static [u8], args: &[u64], read: bool) -> Result<u64, &'static str> {
        if name.len() >= FN_NAME_LENGTH || args.len() > 2 {
            return Err("无效的 LpcIO 调用");
        }
        let mut input = [0u8; FN_NAME_LENGTH + 16];
        input[..name.len()].copy_from_slice(name);
        for (chunk, value) in input[FN_NAME_LENGTH..].chunks_exact_mut(8).zip(args) {
            chunk.copy_from_slice(&value.to_le_bytes());
        }
        let mut count = 0u32;
        let mut output = 0u64;
        let ok = unsafe {
            DeviceIoControl(
                self._module.handle,
                IOCTL_PIO_EXECUTE_FN,
                input.as_ptr(),
                (FN_NAME_LENGTH + args.len() * 8) as u32,
                if read {
                    std::ptr::addr_of_mut!(output).cast()
                } else {
                    ptr::null_mut()
                },
                if read { 8 } else { 0 },
                &mut count,
                ptr::null_mut(),
            )
        };
        if ok == 0 || (read && count != 8) {
            return Err("PawnIO LpcIO 执行失败");
        }
        Ok(output)
    }

    /// NCT679X banked indexed I/O: bank register 0x4E through index port base+5,
    /// then low-byte register through base+5 and data through base+6.
    fn read_byte(&self, address: u16) -> Result<u8, &'static str> {
        let index = u64::from(self.base + 5);
        let data = u64::from(self.base + 6);
        let bank = u64::from((address >> 8) as u8);
        let register = u64::from((address & 0xFF) as u8);
        self.call(b"ioctl_pio_outb", &[index, 0x4E], false)?;
        self.call(b"ioctl_pio_outb", &[data, bank], false)?;
        self.call(b"ioctl_pio_outb", &[index, register], false)?;
        let value = self.call(b"ioctl_pio_inb", &[data], true)?;
        u8::try_from(value).map_err(|_| "无效的风扇寄存器读数")
    }

    fn cpu_fan_rpm(&self) -> Result<Option<u32>, &'static str> {
        // Retry once if the low byte rolls over / counter changes between the two reads.
        for _ in 0..2 {
            let high = self.read_byte(CPU_FAN_COUNT)?;
            let low = self.read_byte(CPU_FAN_COUNT + 1)?;
            if high == self.read_byte(CPU_FAN_COUNT)? {
                return Ok(rpm_from_count(high, low));
            }
        }
        Err("风扇计数在读取期间变化")
    }
}

fn rpm_from_count(high: u8, low: u8) -> Option<u32> {
    let count = (u32::from(high) << 5) | u32::from(low & 0x1F);
    if count >= FAN_COUNT_MAX {
        Some(0)
    } else if count >= FAN_COUNT_MIN {
        Some((1_350_000.0 / count as f32).round() as u32)
    } else {
        None
    }
}

/// Lazily initialized CPU fan RPM sensor. Safe to call once per telemetry sample.
pub struct CpuFanSensor {
    reader: Option<LpcFan>,
    retry_at: Option<Instant>,
    last_good: Option<(Instant, u32)>,
}

impl CpuFanSensor {
    pub fn new() -> Self {
        Self { reader: None, retry_at: None, last_good: None }
    }

    pub fn sample(&mut self) -> Option<u32> {
        if self.retry_at.is_some_and(|t| Instant::now() < t) {
            return self.recent();
        }
        // Respect the same ISA bus mutex as FanControl/LibreHardwareMonitor.
        let Some(_guard) = IsaGuard::acquire() else {
            return self.recent();
        };
        if self.reader.is_none() {
            match LpcFan::open() {
                Ok(reader) => self.reader = Some(reader),
                Err(_) => {
                    self.retry_at = Some(Instant::now() + Duration::from_secs(30));
                    return self.recent();
                }
            }
        }
        match self.reader.as_ref().and_then(|r| r.cpu_fan_rpm().ok()) {
            Some(Some(rpm)) => {
                self.retry_at = None;
                self.last_good = Some((Instant::now(), rpm));
                Some(rpm)
            }
            Some(None) => {
                // Counter below minimum: fan not spinning / not connected.
                self.retry_at = None;
                self.last_good = None;
                Some(0)
            }
            None => {
                self.reader = None;
                self.retry_at = Some(Instant::now() + Duration::from_secs(5));
                self.recent()
            }
        }
    }

    fn recent(&self) -> Option<u32> {
        self.last_good
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(5))
            .map(|(_, rpm)| rpm)
    }
}

impl Drop for CpuFanSensor {
    fn drop(&mut self) {
        // Drop the module handle before PawnIO unloads anything.
        self.reader = None;
    }
}

impl Default for CpuFanSensor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nct6799d_13bit_count_to_rpm() {
        // count 900 -> 1500 RPM
        assert_eq!(rpm_from_count((900 >> 5) as u8, (900 & 0x1F) as u8), Some(1500));
        // Count 0x1FFF means no tachometer pulses (fan stopped / header not connected).
        assert_eq!(rpm_from_count(0xFF, 0xFF), Some(0));
        assert_eq!(rpm_from_count(0, 0x14), None);
        let min = rpm_from_count(0, FAN_COUNT_MIN as u8).unwrap();
        assert_eq!(min, 64286);
    }

    #[test]
    fn embedded_lpcio_module_size_is_expected() {
        assert_eq!(MODULE.len(), 18076);
        assert_eq!(&MODULE[..4], &[0x00, 0x02, 0x00, 0x00]);
    }
}
