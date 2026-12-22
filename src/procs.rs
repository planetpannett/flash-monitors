//! Running processes: a cheap snapshot (Toolhelp), full exe paths, and suspend/resume.
use crate::win::*;
use std::ffi::c_void;

pub struct Proc {
    pub pid: u32,
    pub name: String,
}

/// Every running process (pid + exe name).
pub fn snapshot() -> Vec<Proc> {
    let mut out = Vec::with_capacity(400);
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap == 0 {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                out.push(Proc { pid: e.th32ProcessID, name: from_wide(&e.szExeFile) });
                if Process32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

/// Full path of a process's exe (None for protected/system processes).
pub fn image_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size) != 0;
        CloseHandle(h);
        if ok {
            Some(String::from_utf16_lossy(&buf[..size as usize]))
        } else {
            None
        }
    }
}

/// When a process started, to tell it from a later one with the same number.
pub fn started_at(pid: u32) -> Option<u64> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return None;
        }
        let mut t = [0u64; 4]; // started, ended, kernel, user (each a FILETIME)
        let p = t.as_mut_ptr();
        let ok = GetProcessTimes(h, p, p.add(1), p.add(2), p.add(3)) != 0;
        CloseHandle(h);
        ok.then_some(t[0])
    }
}

type NtProcFn = unsafe extern "system" fn(H) -> i32;

fn nt_fn(name: &[u8]) -> Option<NtProcFn> {
    unsafe {
        let ntdll = GetModuleHandleW(wide("ntdll.dll").as_ptr());
        if ntdll == 0 {
            return None;
        }
        let p: *const c_void = GetProcAddress(ntdll, name.as_ptr());
        if p.is_null() {
            None
        } else {
            Some(std::mem::transmute::<*const c_void, NtProcFn>(p))
        }
    }
}

fn with_process(pid: u32, f: &[u8]) -> bool {
    let Some(func) = nt_fn(f) else { return false };
    unsafe {
        let h = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
        if h == 0 {
            return false;
        }
        let status = func(h);
        CloseHandle(h);
        status >= 0
    }
}

/// Pause a process (all its threads).
pub fn suspend(pid: u32) -> bool {
    with_process(pid, b"NtSuspendProcess\0")
}

pub fn resume(pid: u32) -> bool {
    with_process(pid, b"NtResumeProcess\0")
}
