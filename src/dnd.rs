//! Windows "Do Not Disturb" (Focus assist on Windows 10) while a game is running.
//!
//! Windows has no public API for this, so it is done the way the quick settings panel does it:
//! through the shell's quiet-hours state (a WNF state in ntdll). If that ever stops working on
//! a future Windows, the calls simply fail and nothing else is affected.
use crate::log::trace;
use crate::win::{wide, GetModuleHandleW, GetProcAddress};
use std::ffi::c_void;

/// WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED
const QUIET_HOURS: u64 = 0x0D83_063E_A3BF_1C75;

/// Notifications shown normally.
pub const OFF: u32 = 0;
/// Only alarms get through (what Do Not Disturb / "Alarms only" uses).
const ALARMS_ONLY: u32 = 2;

type QueryFn = unsafe extern "system" fn(
    state: *const u64,
    type_id: *const c_void,
    scope: *const c_void,
    change_stamp: *mut u32,
    buffer: *mut c_void,
    size: *mut u32,
) -> i32;

type UpdateFn = unsafe extern "system" fn(
    state: *const u64,
    buffer: *const c_void,
    length: u32,
    type_id: *const c_void,
    scope: *const c_void,
    matching_stamp: u32,
    check_stamp: u32,
) -> i32;

fn ntdll_fn(name: &str) -> *const c_void {
    unsafe {
        let ntdll = GetModuleHandleW(wide("ntdll.dll").as_ptr());
        if ntdll == 0 {
            return std::ptr::null();
        }
        let mut cname = name.as_bytes().to_vec();
        cname.push(0);
        GetProcAddress(ntdll, cname.as_ptr())
    }
}

/// The current quiet-hours profile (0 = off), if Windows will tell us.
pub fn current() -> Option<u32> {
    let f = ntdll_fn("NtQueryWnfStateData");
    if f.is_null() {
        return None;
    }
    let query: QueryFn = unsafe { std::mem::transmute(f) };
    let mut stamp = 0u32;
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        query(
            &QUIET_HOURS,
            std::ptr::null(),
            std::ptr::null(),
            &mut stamp,
            &mut value as *mut u32 as *mut c_void,
            &mut size,
        )
    };
    if status < 0 {
        return None;
    }
    // no data yet means "never changed" = off
    Some(if size >= 4 { value } else { OFF })
}

/// Set the quiet-hours profile. Returns false if Windows refused.
pub fn set(profile: u32) -> bool {
    let f = ntdll_fn("NtUpdateWnfStateData");
    if f.is_null() {
        return false;
    }
    let update: UpdateFn = unsafe { std::mem::transmute(f) };
    let status = unsafe {
        update(
            &QUIET_HOURS,
            &profile as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
            std::ptr::null(),
            std::ptr::null(),
            0,
            0,
        )
    };
    status >= 0
}

/// A game started: turn Do Not Disturb on. Returns what to put back afterwards
/// (None if it was already on, or couldn't be changed).
pub fn begin() -> Option<u32> {
    let before = current().unwrap_or(OFF);
    if before != OFF {
        trace("do not disturb: already on – leaving it");
        return None;
    }
    if set(ALARMS_ONLY) {
        trace("do not disturb: on");
        Some(before)
    } else {
        trace("do not disturb: Windows didn't allow it to be switched on");
        None
    }
}

/// The last game closed: put back what was there before.
pub fn end(before: u32) {
    if set(before) {
        trace("do not disturb: off");
    } else {
        trace("do not disturb: couldn't switch it back off");
    }
}
