//! FlashMonitors-crash.log next to the exe: a timestamped trail of events (games starting and
//! closing, monitor and iCUE switches) plus any panic, with where it happened.
//! Can be switched off in Settings → Troubleshooting ("crash_log" in settings.json).
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::{Mutex, OnceLock};

static LOG: Mutex<Option<File>> = Mutex::new(None);
static ROLE: OnceLock<&'static str> = OnceLock::new();
pub const PATH: &str = "FlashMonitors-crash.log";
const MAX_BYTES: u64 = 512 * 1024;
const KEEP_BYTES: u64 = 200 * 1024;

/// Called once at start-up. `enabled` comes from settings.json.
pub fn setup(role: &'static str, enabled: bool) {
    let _ = ROLE.set(role);
    std::panic::set_hook(Box::new(|info| {
        let bt = std::backtrace::Backtrace::force_capture();
        trace(&format!("PANIC: {info}\n{bt}"));
    }));
    // crashes in Windows code (access violations etc.) skip the panic hook: log those too
    unsafe {
        SetUnhandledExceptionFilter(Some(on_crash));
    }
    if enabled {
        open(true);
    }
}

/// Switch logging on or off while running (when the setting changes).
pub fn set_enabled(enabled: bool) {
    let is_open = LOG.lock().map(|l| l.is_some()).unwrap_or(false);
    if enabled && !is_open {
        open(false);
        trace("crash log switched on");
    } else if !enabled && is_open {
        if let Ok(mut l) = LOG.lock() {
            *l = None; // closes the file
        }
    }
}

/// Delete the log file (after switching logging off).
pub fn delete_file() {
    let _ = std::fs::remove_file(PATH);
}

fn open(starting: bool) {
    // keep the file small: drop old runs
    if let Ok(meta) = std::fs::metadata(PATH) {
        if meta.len() > MAX_BYTES {
            if let Ok(mut f) = File::open(PATH) {
                let mut tail = Vec::new();
                if f.seek(SeekFrom::End(-(KEEP_BYTES as i64))).is_ok() && f.read_to_end(&mut tail).is_ok() {
                    drop(f);
                    let _ = std::fs::write(PATH, &tail);
                }
            }
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(PATH) {
        if starting {
            let _ = writeln!(
                f,
                "\n===== Flash Monitors {} started {} (pid {}, {}) =====",
                env!("CARGO_PKG_VERSION"),
                now_string(true),
                std::process::id(),
                ROLE.get().copied().unwrap_or("main")
            );
        }
        if let Ok(mut l) = LOG.lock() {
            *l = Some(f);
        }
    }
}

/// Add a timestamped line to the log (safe from any thread; does nothing when logging is off).
pub fn trace(msg: &str) {
    let Ok(mut log) = LOG.lock() else { return };
    let Some(f) = log.as_mut() else { return };
    let thread = std::thread::current();
    let name = match thread.name() {
        Some("main") | None => ROLE.get().copied().unwrap_or("main"),
        Some(n) => n,
    };
    let line = format!("{} [{}] {}\n", now_string(false), name, msg);
    let _ = f.write_all(line.as_bytes());
}

#[repr(C)]
#[allow(dead_code)]
struct ExceptionRecord {
    code: u32,
    flags: u32,
    record: *mut ExceptionRecord,
    address: *mut std::ffi::c_void,
    nparams: u32,
    info: [usize; 15],
}

#[repr(C)]
#[allow(dead_code)]
struct ExceptionPointers {
    record: *mut ExceptionRecord,
    context: *mut std::ffi::c_void,
}

type CrashFilter = unsafe extern "system" fn(*mut ExceptionPointers) -> i32;

#[link(name = "kernel32")]
extern "system" {
    fn SetUnhandledExceptionFilter(filter: Option<CrashFilter>) -> Option<CrashFilter>;
    fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut *mut std::ffi::c_void) -> i32;
    fn GetModuleFileNameW(module: *mut std::ffi::c_void, buf: *mut u16, size: u32) -> u32;
}

/// Last words before Windows ends the program: the error code and where it happened
/// (FlashMonitors.exe+offset, or which Windows/driver DLL).
unsafe extern "system" fn on_crash(info: *mut ExceptionPointers) -> i32 {
    const FROM_ADDRESS: u32 = 0x4;
    const UNCHANGED_REFCOUNT: u32 = 0x2;
    let (code, addr) = if !info.is_null() && !(*info).record.is_null() {
        ((*(*info).record).code, (*(*info).record).address as usize)
    } else {
        (0, 0)
    };
    let mut module: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut where_ = format!("{addr:#x}");
    if addr != 0 && GetModuleHandleExW(FROM_ADDRESS | UNCHANGED_REFCOUNT, addr as *const u16, &mut module) != 0 {
        let mut buf = [0u16; 260];
        let n = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) as usize;
        let path = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
        let name = path.rsplit('\\').next().unwrap_or(&path).to_string();
        where_ = format!("{name}+{:#x}", addr - module as usize);
    }
    let thread = std::thread::current();
    let line = format!(
        "{} [{}] CRASH: Windows error {code:#010X} at {where_}\n",
        now_string(false),
        thread.name().unwrap_or("main")
    );
    // try_lock: the crash may have happened while the log was being written
    if let Ok(mut log) = LOG.try_lock() {
        if let Some(f) = log.as_mut() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
    }
    0 // EXCEPTION_CONTINUE_SEARCH: let Windows end the program as usual
}

/// Today's date as "YYYY-MM-DD" (for file names).
pub fn today() -> String {
    now_string(true).chars().take(10).collect()
}

/// Full path of the log file (it lives in the data folder, the current directory).
pub fn full_path() -> std::path::PathBuf {
    std::env::current_dir().map(|d| d.join(PATH)).unwrap_or_else(|_| PATH.into())
}

/// Local time as "YYYY-MM-DD HH:MM:SS" (with_date) or "HH:MM:SS".
fn now_string(with_date: bool) -> String {
    #[repr(C)]
    struct SYSTEMTIME {
        y: u16,
        mo: u16,
        dow: u16,
        d: u16,
        h: u16,
        mi: u16,
        s: u16,
        ms: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(t: *mut SYSTEMTIME);
    }
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    if with_date {
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.y, t.mo, t.d, t.h, t.mi, t.s)
    } else {
        format!("{:02}:{:02}:{:02}", t.h, t.mi, t.s)
    }
}
