//! Sound output: list the playback devices, read the default one, and make another one the
//! default (for games, apps and calls) – the same way Windows' own sound settings and tools
//! like SoundSwitch do it. Uses Windows' audio COM interfaces directly (no extra crates).
#![allow(non_snake_case, clippy::upper_case_acronyms)]

use crate::log::trace;
use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct GUID {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}

#[repr(C)]
struct PROPERTYKEY {
    fmtid: GUID,
    pid: u32,
}

#[repr(C)]
struct PROPVARIANT {
    vt: u16,
    r1: u16,
    r2: u16,
    r3: u16,
    data: [usize; 2],
}

const CLSID_MMDEVICE_ENUMERATOR: GUID =
    GUID { d1: 0xBCDE0395, d2: 0xE52F, d3: 0x467C, d4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E] };
const IID_IMMDEVICE_ENUMERATOR: GUID =
    GUID { d1: 0xA95664D2, d2: 0x9614, d3: 0x4F35, d4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6] };
const CLSID_POLICY_CONFIG_CLIENT: GUID =
    GUID { d1: 0x870AF99C, d2: 0x171D, d3: 0x4F9E, d4: [0xAF, 0x0D, 0xE6, 0x3D, 0xF4, 0x0C, 0x2B, 0xC9] };
const IID_IPOLICY_CONFIG: GUID =
    GUID { d1: 0xF8679F50, d2: 0x850A, d3: 0x41CF, d4: [0x9C, 0x72, 0x43, 0x0F, 0x29, 0x02, 0x90, 0xC8] };
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID { d1: 0xA45C254E, d2: 0xDF1C, d3: 0x4EFD, d4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0] },
    pid: 14,
};

const CLSCTX_ALL: u32 = 0x17;
/// Multithreaded COM: the sound APIs need no message loop this way (an apartment-threaded
/// thread without one can stall).
const COINIT_MULTITHREADED: u32 = 0x0;
const E_RENDER: i32 = 0; // playback devices
const E_CONSOLE: i32 = 0;
const E_MULTIMEDIA: i32 = 1;
const E_COMMUNICATIONS: i32 = 2;
const DEVICE_STATE_ACTIVE: u32 = 0x1;
const STGM_READ: u32 = 0;
const VT_LPWSTR: u16 = 31;

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        clsid: *const GUID,
        outer: *mut c_void,
        ctx: u32,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> i32;
    fn CoTaskMemFree(p: *mut c_void);
    fn PropVariantClear(p: *mut PROPVARIANT) -> i32;
}

/// COM for the current thread, for as long as this lives.
struct Com(bool);

impl Com {
    fn init() -> Com {
        // S_OK (0) or S_FALSE (1, already initialised the same way) must be balanced; a
        // thread already set up differently (RPC_E_CHANGED_MODE, e.g. the settings window's
        // thread) can still use COM as it is.
        let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED) };
        Com(hr == 0 || hr == 1)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// A COM object pointer, released when dropped.
struct Obj(*mut c_void);

impl Obj {
    /// The function at `index` in the object's method table.
    unsafe fn method<F: Copy>(&self, index: usize) -> F {
        let vtbl = *(self.0 as *const *const usize);
        let f = *vtbl.add(index);
        std::mem::transmute_copy::<usize, F>(&f)
    }
}

impl Drop for Obj {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let release: unsafe extern "system" fn(*mut c_void) -> u32 = self.method(2);
                release(self.0);
            }
        }
    }
}

fn create(clsid: &GUID, iid: &GUID) -> Option<Obj> {
    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { CoCreateInstance(clsid, std::ptr::null_mut(), CLSCTX_ALL, iid, &mut out) };
    (hr >= 0 && !out.is_null()).then_some(Obj(out))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn from_pwstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

// IMMDeviceEnumerator: 3 EnumAudioEndpoints, 4 GetDefaultAudioEndpoint
// IMMDeviceCollection: 3 GetCount, 4 Item
// IMMDevice: 4 OpenPropertyStore, 5 GetId
// IPropertyStore: 5 GetValue
// IPolicyConfig: 13 SetDefaultEndpoint
type EnumEndpointsFn = unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> i32;
type DefaultEndpointFn = unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32;
type GetCountFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
type ItemFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type OpenStoreFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type GetIdFn = unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32;
type GetValueFn = unsafe extern "system" fn(*mut c_void, *const PROPERTYKEY, *mut PROPVARIANT) -> i32;
type SetDefaultFn = unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32;

unsafe fn device_id(dev: &Obj) -> Option<String> {
    let get_id: GetIdFn = dev.method(5);
    let mut p: *mut u16 = std::ptr::null_mut();
    if get_id(dev.0, &mut p) < 0 || p.is_null() {
        return None;
    }
    let id = from_pwstr(p);
    CoTaskMemFree(p as *mut c_void);
    Some(id)
}

unsafe fn device_name(dev: &Obj) -> Option<String> {
    let open: OpenStoreFn = dev.method(4);
    let mut store: *mut c_void = std::ptr::null_mut();
    if open(dev.0, STGM_READ, &mut store) < 0 || store.is_null() {
        return None;
    }
    let store = Obj(store);
    let get_value: GetValueFn = store.method(5);
    let mut pv: PROPVARIANT = std::mem::zeroed();
    if get_value(store.0, &PKEY_DEVICE_FRIENDLY_NAME, &mut pv) < 0 {
        return None;
    }
    let name = if pv.vt == VT_LPWSTR { Some(from_pwstr(pv.data[0] as *const u16)) } else { None };
    PropVariantClear(&mut pv);
    name
}

/// A playback device.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

/// The playback devices that are plugged in and enabled.
pub fn devices() -> Vec<Device> {
    let _com = Com::init();
    let mut out = Vec::new();
    unsafe {
        let Some(en) = create(&CLSID_MMDEVICE_ENUMERATOR, &IID_IMMDEVICE_ENUMERATOR) else { return out };
        let enum_endpoints: EnumEndpointsFn = en.method(3);
        let mut coll: *mut c_void = std::ptr::null_mut();
        if enum_endpoints(en.0, E_RENDER, DEVICE_STATE_ACTIVE, &mut coll) < 0 || coll.is_null() {
            return out;
        }
        let coll = Obj(coll);
        let get_count: GetCountFn = coll.method(3);
        let item: ItemFn = coll.method(4);
        let mut n = 0u32;
        if get_count(coll.0, &mut n) < 0 {
            return out;
        }
        for i in 0..n {
            let mut dev: *mut c_void = std::ptr::null_mut();
            if item(coll.0, i, &mut dev) < 0 || dev.is_null() {
                continue;
            }
            let dev = Obj(dev);
            if let Some(id) = device_id(&dev) {
                let name = device_name(&dev).unwrap_or_else(|| "Sound device".into());
                out.push(Device { id, name });
            }
        }
    }
    out.sort_by_key(|d| d.name.to_lowercase());
    out
}

/// The id of the current default playback device.
pub fn default_id() -> Option<String> {
    let _com = Com::init();
    unsafe {
        let en = create(&CLSID_MMDEVICE_ENUMERATOR, &IID_IMMDEVICE_ENUMERATOR)?;
        let get_default: DefaultEndpointFn = en.method(4);
        let mut dev: *mut c_void = std::ptr::null_mut();
        if get_default(en.0, E_RENDER, E_CONSOLE, &mut dev) < 0 || dev.is_null() {
            return None;
        }
        device_id(&Obj(dev))
    }
}

/// Make a device the default for everything (games and apps, multimedia, and calls).
/// Returns false if it couldn't (e.g. the device is unplugged).
pub fn set_default(id: &str) -> bool {
    if !devices().iter().any(|d| d.id == id) {
        return false; // not plugged in right now
    }
    let _com = Com::init();
    unsafe {
        let Some(pc) = create(&CLSID_POLICY_CONFIG_CLIENT, &IID_IPOLICY_CONFIG) else {
            trace("sound: couldn't reach Windows' sound settings");
            return false;
        };
        let set: SetDefaultFn = pc.method(13);
        let w = wide(id);
        let mut ok = true;
        for role in [E_CONSOLE, E_MULTIMEDIA, E_COMMUNICATIONS] {
            ok &= set(pc.0, w.as_ptr(), role) >= 0;
        }
        ok
    }
}

/// Switch to a device (by id), logging what happened. Does nothing if it's already the default.
pub fn switch_to(id: &str, name: &str) -> bool {
    if default_id().as_deref() == Some(id) {
        return true;
    }
    let ok = set_default(id);
    trace(&if ok { format!("sound output -> {name}") } else { format!("sound output: couldn't switch to {name}") });
    ok
}

/// The name of a device by id, if it's plugged in.
pub fn name_of(id: &str) -> Option<String> {
    devices().into_iter().find(|d| d.id == id).map(|d| d.name)
}
