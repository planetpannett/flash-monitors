//! The handful of Win32 functions Flash Monitors needs, declared by hand (no extra crates), plus
//! small helpers for wide strings.
#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms, dead_code)]

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;

pub type BOOL = i32;
/// Handles (HWND, HANDLE, HICON, HBITMAP, HDC...) as plain integers so they are Send.
pub type H = isize;

// ---------------------------------------------------------------------------- structures

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DISPLAY_DEVICEW {
    pub cb: u32,
    pub DeviceName: [u16; 32],
    pub DeviceString: [u16; 128],
    pub StateFlags: u32,
    pub DeviceID: [u16; 128],
    pub DeviceKey: [u16; 128],
}

impl DISPLAY_DEVICEW {
    pub fn new() -> Self {
        let mut d: Self = unsafe { std::mem::zeroed() };
        d.cb = std::mem::size_of::<Self>() as u32;
        d
    }
}

/// DEVMODEW, display-device variant of the unions (220 bytes).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DEVMODEW {
    pub dmDeviceName: [u16; 32],
    pub dmSpecVersion: u16,
    pub dmDriverVersion: u16,
    pub dmSize: u16,
    pub dmDriverExtra: u16,
    pub dmFields: u32,
    pub dmPositionX: i32,
    pub dmPositionY: i32,
    pub dmDisplayOrientation: u32,
    pub dmDisplayFixedOutput: u32,
    pub dmColor: i16,
    pub dmDuplex: i16,
    pub dmYResolution: i16,
    pub dmTTOption: i16,
    pub dmCollate: i16,
    pub dmFormName: [u16; 32],
    pub dmLogPixels: u16,
    pub dmBitsPerPel: u32,
    pub dmPelsWidth: u32,
    pub dmPelsHeight: u32,
    pub dmDisplayFlags: u32,
    pub dmDisplayFrequency: u32,
    pub dmICMMethod: u32,
    pub dmICMIntent: u32,
    pub dmMediaType: u32,
    pub dmDitherType: u32,
    pub dmReserved1: u32,
    pub dmReserved2: u32,
    pub dmPanningWidth: u32,
    pub dmPanningHeight: u32,
}

const _: () = assert!(std::mem::size_of::<DEVMODEW>() == 220);
const _: () = assert!(std::mem::size_of::<DISPLAY_DEVICEW>() == 840);

impl DEVMODEW {
    pub fn new() -> Self {
        let mut d: Self = unsafe { std::mem::zeroed() };
        d.dmSize = std::mem::size_of::<Self>() as u16;
        d
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PROCESSENTRY32W {
    pub dwSize: u32,
    pub cntUsage: u32,
    pub th32ProcessID: u32,
    pub th32DefaultHeapID: usize,
    pub th32ModuleID: u32,
    pub cntThreads: u32,
    pub th32ParentProcessID: u32,
    pub pcPriClassBase: i32,
    pub dwFlags: u32,
    pub szExeFile: [u16; 260],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MSG {
    pub hwnd: H,
    pub message: u32,
    pub wParam: usize,
    pub lParam: isize,
    pub time: u32,
    pub pt: POINT,
    pub lPrivate: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ICONINFO {
    pub fIcon: BOOL,
    pub xHotspot: u32,
    pub yHotspot: u32,
    pub hbmMask: H,
    pub hbmColor: H,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BITMAP {
    pub bmType: i32,
    pub bmWidth: i32,
    pub bmHeight: i32,
    pub bmWidthBytes: i32,
    pub bmPlanes: u16,
    pub bmBitsPixel: u16,
    pub bmBits: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BITMAPINFOHEADER {
    pub biSize: u32,
    pub biWidth: i32,
    pub biHeight: i32,
    pub biPlanes: u16,
    pub biBitCount: u16,
    pub biCompression: u32,
    pub biSizeImage: u32,
    pub biXPelsPerMeter: i32,
    pub biYPelsPerMeter: i32,
    pub biClrUsed: u32,
    pub biClrImportant: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BITMAPINFO {
    pub bmiHeader: BITMAPINFOHEADER,
    pub bmiColors: [u32; 1],
}

// ---------------------------------------------------------------------------- constants

pub const ENUM_CURRENT_SETTINGS: u32 = 0xFFFF_FFFF;
pub const EDD_GET_DEVICE_INTERFACE_NAME: u32 = 0x1;
pub const DISPLAY_DEVICE_ATTACHED_TO_DESKTOP: u32 = 0x1;
pub const DISPLAY_DEVICE_PRIMARY_DEVICE: u32 = 0x4;
pub const DISPLAY_DEVICE_MIRRORING_DRIVER: u32 = 0x8;
pub const DM_POSITION: u32 = 0x20;
pub const DM_DISPLAYFREQUENCY: u32 = 0x40_0000;
pub const CDS_TEST: u32 = 0x2;
pub const CDS_UPDATEREGISTRY: u32 = 0x1;
pub const CDS_SET_PRIMARY: u32 = 0x10;
pub const CDS_NORESET: u32 = 0x1000_0000;
pub const DISP_CHANGE_SUCCESSFUL: i32 = 0;

pub const TH32CS_SNAPPROCESS: u32 = 0x2;
pub const INVALID_HANDLE_VALUE: H = -1;
pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
pub const PROCESS_SUSPEND_RESUME: u32 = 0x0800;
pub const ERROR_ALREADY_EXISTS: u32 = 183;

pub const MB_OK: u32 = 0;
pub const MB_ICONINFORMATION: u32 = 0x40;
pub const MB_ICONWARNING: u32 = 0x30;
pub const MB_SETFOREGROUND: u32 = 0x10000;
pub const SW_RESTORE: i32 = 9;
pub const SW_SHOW: i32 = 5;
pub const ASFW_ANY: u32 = 0xFFFF_FFFF;
pub const PM_REMOVE: u32 = 0x1;
pub const QS_ALLINPUT: u32 = 0x04FF;
pub const WM_QUIT: u32 = 0x0012;
pub const DIB_RGB_COLORS: u32 = 0;
pub const SYNCHRONIZE: u32 = 0x0010_0000;
pub const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
pub const DWMWCP_ROUND: u32 = 2;

// ---------------------------------------------------------------------------- functions

#[link(name = "user32")]
extern "system" {
    pub fn EnumDisplayDevicesW(
        lpDevice: *const u16,
        iDevNum: u32,
        lpDisplayDevice: *mut DISPLAY_DEVICEW,
        dwFlags: u32,
    ) -> BOOL;
    pub fn EnumDisplaySettingsW(lpszDeviceName: *const u16, iModeNum: u32, lpDevMode: *mut DEVMODEW) -> BOOL;
    pub fn ChangeDisplaySettingsExW(
        lpszDeviceName: *const u16,
        lpDevMode: *const DEVMODEW,
        hwnd: H,
        dwflags: u32,
        lParam: *const c_void,
    ) -> i32;
    pub fn MessageBoxW(hwnd: H, text: *const u16, caption: *const u16, utype: u32) -> i32;
    pub fn EnumWindows(cb: unsafe extern "system" fn(H, isize) -> BOOL, lparam: isize) -> BOOL;
    pub fn GetWindowTextW(hwnd: H, buf: *mut u16, n: i32) -> i32;
    pub fn GetWindowThreadProcessId(hwnd: H, pid: *mut u32) -> u32;
    pub fn IsWindowVisible(hwnd: H) -> BOOL;
    pub fn IsIconic(hwnd: H) -> BOOL;
    pub fn ShowWindow(hwnd: H, cmd: i32) -> BOOL;
    pub fn SetForegroundWindow(hwnd: H) -> BOOL;
    pub fn AllowSetForegroundWindow(pid: u32) -> BOOL;
    pub fn PeekMessageW(msg: *mut MSG, hwnd: H, min: u32, max: u32, remove: u32) -> BOOL;
    pub fn TranslateMessage(msg: *const MSG) -> BOOL;
    pub fn DispatchMessageW(msg: *const MSG) -> isize;
    pub fn MsgWaitForMultipleObjects(count: u32, handles: *const H, wait_all: BOOL, ms: u32, mask: u32) -> u32;
    pub fn GetDC(hwnd: H) -> H;
    pub fn ReleaseDC(hwnd: H, hdc: H) -> i32;
    pub fn GetIconInfo(icon: H, info: *mut ICONINFO) -> BOOL;
    pub fn DestroyIcon(icon: H) -> BOOL;
}

#[link(name = "kernel32")]
extern "system" {
    pub fn CreateMutexW(attrs: *const c_void, initial_owner: BOOL, name: *const u16) -> H;
    pub fn OpenMutexW(access: u32, inherit: BOOL, name: *const u16) -> H;
    pub fn GetLastError() -> u32;
    pub fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> H;
    pub fn CloseHandle(h: H) -> BOOL;
    pub fn GetProcessTimes(h: H, created: *mut u64, exited: *mut u64, kernel: *mut u64, user: *mut u64) -> BOOL;
    pub fn QueryFullProcessImageNameW(h: H, flags: u32, buf: *mut u16, size: *mut u32) -> BOOL;
    pub fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> H;
    pub fn Process32FirstW(snap: H, entry: *mut PROCESSENTRY32W) -> BOOL;
    pub fn Process32NextW(snap: H, entry: *mut PROCESSENTRY32W) -> BOOL;
    pub fn GetModuleHandleW(name: *const u16) -> H;
    pub fn LoadLibraryW(name: *const u16) -> H;
    pub fn GetProcAddress(module: H, name: *const u8) -> *const c_void;
    pub fn GetCurrentProcessId() -> u32;
}

#[link(name = "gdi32")]
extern "system" {
    pub fn GetDIBits(
        hdc: H,
        hbm: H,
        start: u32,
        lines: u32,
        bits: *mut c_void,
        bmi: *mut BITMAPINFO,
        usage: u32,
    ) -> i32;
    pub fn GetObjectW(h: H, size: i32, out: *mut c_void) -> i32;
    pub fn DeleteObject(h: H) -> BOOL;
}

#[link(name = "shell32")]
extern "system" {
    pub fn SHDefExtractIconW(path: *const u16, index: i32, flags: u32, large: *mut H, small: *mut H, size: u32) -> i32;
    pub fn SetCurrentProcessExplicitAppUserModelID(id: *const u16) -> i32;
}

#[link(name = "dwmapi")]
extern "system" {
    pub fn DwmSetWindowAttribute(hwnd: H, attr: u32, value: *const c_void, size: u32) -> i32;
}

#[link(name = "version")]
extern "system" {
    pub fn GetFileVersionInfoSizeW(path: *const u16, handle: *mut u32) -> u32;
    pub fn GetFileVersionInfoW(path: *const u16, handle: u32, len: u32, data: *mut c_void) -> BOOL;
    pub fn VerQueryValueW(block: *const c_void, sub_block: *const u16, buf: *mut *mut c_void, len: *mut u32) -> BOOL;
}

// ---------------------------------------------------------------------------- helpers

/// Null-terminated UTF-16 for passing to Windows.
pub fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// UTF-16 buffer (up to the first NUL) to String.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// A native message box (blocks until closed).
pub fn message_box(title: &str, text: &str) {
    let t = wide(title);
    let m = wide(text);
    unsafe {
        MessageBoxW(0, m.as_ptr(), t.as_ptr(), MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND);
    }
}
