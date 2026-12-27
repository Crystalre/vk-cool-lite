//! Minimal Win32 FFI for HID feature reports and libusb-win32 bulk transfers.
//!
//! Only raw platform APIs are used here; there are no external crate dependencies.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;

type Handle = *mut c_void;
type Bool = i32;

const INVALID_HANDLE_VALUE: Handle = !0usize as Handle;

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const GUID_DEVINTERFACE_HID: Guid = Guid {
    data1: 0x4D1E55B2,
    data2: 0xF16F,
    data3: 0x11CF,
    data4: [0x88, 0xCB, 0x00, 0x11, 0x11, 0x00, 0x00, 0x30],
};

#[repr(C)]
struct SpDeviceInterfaceData {
    cb_size: u32,
    interface_class_guid: Guid,
    flags: u32,
    reserved: *mut c_void,
}

#[repr(C)]
struct HidAttributes {
    size: u32,
    vendor_id: u16,
    product_id: u16,
    version_number: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(lp_file_name: *const u16) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
    fn GetLastError() -> u32;
    fn CreateFileW(
        lp_file_name: *const u16,
        dw_desired_access: u32,
        dw_share_mode: u32,
        lp_security_attributes: *mut c_void,
        dw_creation_disposition: u32,
        dw_flags_and_attributes: u32,
        h_template_file: *mut c_void,
    ) -> *mut c_void;
    fn CloseHandle(h_object: *mut c_void) -> Bool;
}

#[link(name = "setupapi")]
extern "system" {
    fn SetupDiGetClassDevsW(
        class_guid: *const Guid,
        enumerator: *const u16,
        hwnd_parent: *mut c_void,
        flags: u32,
    ) -> *mut c_void;
    fn SetupDiEnumDeviceInterfaces(
        device_info_set: *mut c_void,
        device_info_data: *mut c_void,
        interface_class_guid: *const Guid,
        member_index: u32,
        device_interface_data: *mut SpDeviceInterfaceData,
    ) -> Bool;
    fn SetupDiGetDeviceInterfaceDetailW(
        device_info_set: *mut c_void,
        device_interface_data: *mut SpDeviceInterfaceData,
        device_interface_detail_data: *mut c_void,
        device_interface_detail_data_size: u32,
        required_size: *mut u32,
        device_info_data: *mut c_void,
    ) -> Bool;
    fn SetupDiDestroyDeviceInfoList(device_info_set: *mut c_void) -> Bool;
}

#[link(name = "hid")]
extern "system" {
    fn HidD_GetAttributes(usage: *mut c_void, attributes: *mut HidAttributes) -> Bool;
    fn HidD_SetFeature(usage: *mut c_void, report_buffer: *const c_void, report_length: u32) -> Bool;
    fn HidD_GetFeature(usage: *mut c_void, report_buffer: *mut c_void, report_length: u32) -> Bool;
}

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 0x1;
const FILE_SHARE_WRITE: u32 = 0x2;
const OPEN_EXISTING: u32 = 3;
const DIGCF_PRESENT: u32 = 0x2;
const DIGCF_DEVICEINTERFACE: u32 = 0x10;
const FEATURE_REPORT_LEN: usize = 9; // report id 0 + 8-byte payload

/// HID control channel on interface MI_00 (system hidusb driver).
pub struct HidControl {
    handle: Handle,
}

impl HidControl {
    pub fn open() -> Result<Self, String> {
        let paths = enumerate_hid_paths()?;
        for path in paths {
            // Only touch the Valkyrie / MacroSilicon HID interface.
            let lower: String = path.to_string_lossy().to_ascii_lowercase();
            if !lower.contains("vid_345f") || !lower.contains("pid_9132") {
                continue;
            }
            let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
            wide.push(0);
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null_mut(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                continue;
            }
            let mut attrs = HidAttributes {
                size: size_of::<HidAttributes>() as u32,
                vendor_id: 0,
                product_id: 0,
                version_number: 0,
            };
            let ok = unsafe { HidD_GetAttributes(handle, &mut attrs) };
            if ok != 0 && attrs.vendor_id == crate::MS_VID && attrs.product_id == crate::MS_PID {
                return Ok(Self { handle });
            }
            unsafe {
                CloseHandle(handle);
            }
        }
        Err("未找到 VID_345F&PID_9132 的 HID 接口（请确认设备已插入，且官方 Myth.Cool 未占用）".to_string())
    }

    pub fn set_feature(&self, payload: &[u8; 8]) -> Result<(), String> {
        let mut report = [0u8; FEATURE_REPORT_LEN];
        report[1..9].copy_from_slice(payload);
        let ok = unsafe {
            HidD_SetFeature(
                self.handle,
                report.as_ptr() as *const c_void,
                FEATURE_REPORT_LEN as u32,
            )
        };
        if ok == 0 {
            Err(format!(
                "HidD_SetFeature 失败 (Win32 错误 {}), 命令 {:02X} {:02X} {:02X}",
                unsafe { GetLastError() },
                payload[0],
                payload[1],
                payload[2]
            ))
        } else {
            Ok(())
        }
    }

    pub fn get_feature(&self) -> Result<[u8; FEATURE_REPORT_LEN], String> {
        let mut report = [0u8; FEATURE_REPORT_LEN];
        let ok = unsafe {
            HidD_GetFeature(
                self.handle,
                report.as_mut_ptr() as *mut c_void,
                FEATURE_REPORT_LEN as u32,
            )
        };
        if ok == 0 {
            Err(format!("HidD_GetFeature 失败 (Win32 错误 {})", unsafe {
                GetLastError()
            }))
        } else {
            Ok(report)
        }
    }
}

impl Drop for HidControl {
    fn drop(&mut self) {
        if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

fn enumerate_hid_paths() -> Result<Vec<std::path::PathBuf>, String> {
    let mut paths = Vec::new();
    unsafe {
        let info_set = SetupDiGetClassDevsW(
            &GUID_DEVINTERFACE_HID,
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if info_set == INVALID_HANDLE_VALUE || info_set.is_null() {
            return Err(format!("SetupDiGetClassDevsW 失败 (Win32 错误 {})", GetLastError()));
        }
        let mut index = 0u32;
        loop {
            let mut did = SpDeviceInterfaceData {
                cb_size: size_of::<SpDeviceInterfaceData>() as u32,
                interface_class_guid: GUID_DEVINTERFACE_HID,
                flags: 0,
                reserved: std::ptr::null_mut(),
            };
            let ok = SetupDiEnumDeviceInterfaces(
                info_set,
                std::ptr::null_mut(),
                &GUID_DEVINTERFACE_HID,
                index,
                &mut did,
            );
            if ok == 0 {
                break;
            }
            index += 1;
            let mut required = 0u32;
            // First call is expected to fail with ERROR_INSUFFICIENT_BUFFER and fill `required`.
            SetupDiGetDeviceInterfaceDetailW(
                info_set,
                &mut did,
                std::ptr::null_mut(),
                0,
                &mut required,
                std::ptr::null_mut(),
            );
            if required == 0 {
                continue;
            }
            // SP_DEVICE_INTERFACE_DETAIL_DATA_W must be 8-byte aligned; Vec<u64> guarantees that.
            let words = (required as usize + size_of::<u64>() - 1) / size_of::<u64>();
            let mut buffer = vec![0u64; words];
            let detail = buffer.as_mut_ptr() as *mut c_void;
            *(detail as *mut u32) = size_of::<usize>() as u32; // cbSize = 8 on x64
            let ok = SetupDiGetDeviceInterfaceDetailW(
                info_set,
                &mut did,
                detail,
                required,
                &mut required,
                std::ptr::null_mut(),
            );
            if ok == 0 {
                continue;
            }
            let path_ptr = (detail as *const u16).add(2); // skip cbSize (4 bytes)
            let mut len = 0usize;
            while *path_ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(path_ptr, len);
            paths.push(std::path::PathBuf::from(std::ffi::OsString::from_wide(slice)));
        }
        SetupDiDestroyDeviceInfoList(info_set);
    }
    Ok(paths)
}

use std::os::windows::ffi::{OsStrExt, OsStringExt};

// ---------------------------------------------------------------------------------------
// libusb-win32 (libusb0.dll) bindings, loaded dynamically so the crate links without a
// libusb0 import library and can report a clear error if the driver runtime is missing.
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub(crate) struct LibusbApi {
    init: unsafe extern "system" fn(),
    find_busses: unsafe extern "system" fn() -> i32,
    find_devices: unsafe extern "system" fn() -> i32,
    get_busses: unsafe extern "system" fn() -> *mut c_void,
    open_dev: unsafe extern "system" fn(*mut c_void) -> *mut c_void,
    close_dev: unsafe extern "system" fn(*mut c_void) -> i32,
    claim_interface: unsafe extern "system" fn(*mut c_void, i32) -> i32,
    release_interface: unsafe extern "system" fn(*mut c_void, i32) -> i32,
    bulk_write: unsafe extern "system" fn(*mut c_void, i32, *const u8, i32, i32) -> i32,
    clear_halt: unsafe extern "system" fn(*mut c_void, u32) -> i32,
}

static LIBUSB_API: OnceLock<Result<LibusbApi, String>> = OnceLock::new();

impl LibusbApi {
    pub(crate) fn get() -> Result<&'static LibusbApi, String> {
        match LIBUSB_API.get_or_init(Self::load) {
            Ok(api) => Ok(api),
            Err(e) => Err(e.clone()),
        }
    }

    fn load() -> Result<Self, String> {
        let mut modules: Vec<std::path::PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                modules.push(dir.join("libusb0.dll"));
            }
        }
        if let Ok(sys_root) = std::env::var("SystemRoot") {
            modules.push(std::path::PathBuf::from(sys_root).join("System32").join("libusb0.dll"));
        }
        modules.push(std::path::PathBuf::from("libusb0.dll"));

        let mut last_err = String::new();
        let mut module: *mut c_void = std::ptr::null_mut();
        for candidate in modules {
            let mut wide: Vec<u16> = candidate.as_os_str().encode_wide().collect();
            wide.push(0);
            let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
            if !handle.is_null() {
                module = handle;
                break;
            }
            last_err = format!(
                "{}: Win32 错误 {}",
                candidate.display(),
                unsafe { GetLastError() }
            );
        }
        if module.is_null() {
            return Err(format!("无法加载 libusb0.dll（{last_err}）"));
        }

        unsafe {
            Ok(Self {
                init: load_symbol(module, b"usb_init\0")?,
                find_busses: load_symbol(module, b"usb_find_busses\0")?,
                find_devices: load_symbol(module, b"usb_find_devices\0")?,
                get_busses: load_symbol(module, b"usb_get_busses\0")?,
                open_dev: load_symbol(module, b"usb_open\0")?,
                close_dev: load_symbol(module, b"usb_close\0")?,
                claim_interface: load_symbol(module, b"usb_claim_interface\0")?,
                release_interface: load_symbol(module, b"usb_release_interface\0")?,
                bulk_write: load_symbol(module, b"usb_bulk_write\0")?,
                clear_halt: load_symbol(module, b"usb_clear_halt\0")?,
            })
        }
    }
}

unsafe fn load_symbol<T: Copy>(module: *mut c_void, name: &'static [u8]) -> Result<T, String> {
    if size_of::<T>() != size_of::<*mut c_void>() {
        return Err("内部错误: 符号类型尺寸不匹配".to_string());
    }
    let proc = GetProcAddress(module, name.as_ptr());
    if proc.is_null() {
        return Err(format!(
            "libusb0.dll 缺少导出函数 {}",
            String::from_utf8_lossy(&name[..name.len() - 1])
        ));
    }
    Ok(std::mem::transmute_copy(&proc))
}

/// Pixel bulk-OUT channel on interface 3, owned by libusb-win32 (libusb0.sys).
pub struct BulkHandle {
    api: &'static LibusbApi,
    handle: *mut c_void,
}

impl BulkHandle {
    pub fn open() -> Result<Self, String> {
        let api = LibusbApi::get()?;
        let device = unsafe { find_libusb_device(api)? };
        unsafe {
            let handle = (api.open_dev)(device);
            if handle.is_null() {
                return Err(format!("usb_open 失败 (Win32 错误 {})", GetLastError()));
            }
            let rc = (api.claim_interface)(handle, crate::BULK_INTERFACE);
            if rc != 0 {
                (api.close_dev)(handle);
                return Err(format!(
                    "usb_claim_interface(3) 失败，libusb0 错误码 {rc}（请确认 MI_03 绑定的是 libusb-win32，且没有被其他程序占用）"
                ));
            }
            Ok(Self { api, handle })
        }
    }

    pub fn write_all(&self, data: &[u8]) -> Result<(), String> {
        let mut offset = 0usize;
        while offset < data.len() {
            let end = (offset + crate::BULK_CHUNK).min(data.len());
            let chunk = &data[offset..end];
            let rc = unsafe {
                (self.api.bulk_write)(
                    self.handle,
                    crate::EP_OUT as i32,
                    chunk.as_ptr(),
                    chunk.len() as i32,
                    crate::BULK_TIMEOUT_MS,
                )
            };
            if rc < 0 {
                return Err(format!("usb_bulk_write 失败，libusb0 错误码 {rc}"));
            }
            if rc == 0 {
                return Err("usb_bulk_write 超时 (0 字节写入)".to_string());
            }
            offset += rc as usize;
        }
        Ok(())
    }

    pub fn clear_halt(&self, endpoint: u8) -> Result<(), String> {
        let rc = unsafe { (self.api.clear_halt)(self.handle, endpoint as u32) };
        if rc < 0 {
            Err(format!("usb_clear_halt 失败，libusb0 错误码 {rc}"))
        } else {
            Ok(())
        }
    }
}

impl Drop for BulkHandle {
    fn drop(&mut self) {
        unsafe {
            (self.api.release_interface)(self.handle, crate::BULK_INTERFACE);
            (self.api.close_dev)(self.handle);
        }
    }
}

/// Enumerate libusb-win32 devices and return the `struct usb_device*` for 345F:9132.
///
/// Layout follows libusb-win32's packed `lusb0_usb.h` (64-bit):
///   usb_bus:    next@0, devices@528
///   usb_device: next@0, idVendor@544, idProduct@546
unsafe fn find_libusb_device(api: &'static LibusbApi) -> Result<*mut c_void, String> {
    (api.init)();
    (api.find_busses)();
    (api.find_devices)();

    let mut bus = (api.get_busses)();
    while !bus.is_null() {
        let mut dev = *(bus.cast::<u8>().add(528) as *const *mut c_void);
        while !dev.is_null() {
            let next = *(dev as *const *mut c_void);
            let vid = std::ptr::read_unaligned(dev.cast::<u8>().add(544) as *const u16);
            let pid = std::ptr::read_unaligned(dev.cast::<u8>().add(546) as *const u16);
            if vid == crate::MS_VID && pid == crate::MS_PID {
                return Ok(dev);
            }
            dev = next;
        }
        bus = *(bus as *const *mut c_void);
    }
    Err("libusb0 枚举不到 VID_345F&PID_9132 设备（请确认 MI_03 已绑定 libusb-win32 驱动）".to_string())
}
