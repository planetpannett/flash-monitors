//! Connected monitors, with an identity that survives reboots, and primary-monitor switching.
//!
//! gdi      – Windows' current device name (e.g. "\\.\DISPLAY3"); can change after a reboot.
//! key      – stable hardware id (monitor model + the port it's plugged into); saved in settings.
//! position – "Left" / "Middle" / "Right" etc. Windows' own display numbers can't be read
//!            reliably, so screens are named by position instead.
//! model    – monitor name from its EDID (e.g. "LG ULTRAGEAR"), if Windows has it.
use crate::log::trace;
use crate::settings::{KnownDisplay, Settings};
use crate::win::*;
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    pub gdi: String,
    pub key: String,
    pub model: Option<String>,
    pub maker: Option<String>,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub is_primary: bool,
    /// current refresh rate in Hz (0 if Windows doesn't say)
    pub refresh: u32,
    pub number: usize,
    pub position: String,
}

impl Display {
    pub fn label(&self) -> String {
        match &self.maker {
            Some(m) => format!("{} · {} ({}×{})", self.position, m, self.width, self.height),
            None => format!("{} ({}×{})", self.position, self.width, self.height),
        }
    }
}

/// Three-letter manufacturer codes (PNP IDs) found at the start of a monitor's hardware id.
const MAKERS: &[(&str, &str)] = &[
    ("GSM", "LG"),
    ("LGD", "LG"),
    ("DEL", "Dell"),
    ("SAM", "Samsung"),
    ("SEC", "Samsung"),
    ("AUS", "ASUS"),
    ("ACI", "ASUS"),
    ("ACR", "Acer"),
    ("AOC", "AOC"),
    ("BNQ", "BenQ"),
    ("HWP", "HP"),
    ("HPN", "HP"),
    ("LEN", "Lenovo"),
    ("MSI", "MSI"),
    ("GBT", "Gigabyte"),
    ("VSC", "ViewSonic"),
    ("PHL", "Philips"),
    ("IVM", "iiyama"),
    ("SNY", "Sony"),
    ("ENC", "EIZO"),
    ("NEC", "NEC"),
    ("SHP", "Sharp"),
    ("APP", "Apple"),
    ("HKC", "HKC"),
    ("XMI", "Xiaomi"),
    ("HWV", "Huawei"),
    ("KTC", "KTC"),
    ("AOU", "AOC"),
    ("CMN", "Chimei Innolux"),
    ("BOE", "BOE"),
    ("AUO", "AU Optronics"),
    ("SDC", "Samsung"),
    ("MAX", "Belinea"),
    ("TCL", "TCL"),
    ("PNS", "Pixio"),
    ("INN", "Innocn"),
    ("MZI", "Mi"),
    ("RTK", "Realtek"),
    ("VIZ", "Vizio"),
    ("HIS", "Hisense"),
    ("TOS", "Toshiba"),
    ("PAN", "Panasonic"),
    ("FUS", "Fujitsu"),
    ("HSD", "HannStar"),
    ("HSL", "Hansol"),
    ("CRS", "Corsair"),
    ("AMR", "Alienware"),
    ("ZOW", "Zowie"),
    ("EIZ", "EIZO"),
    ("WAC", "Wacom"),
];

/// "\\?\display#gsm5b09#..." -> "LG". Unknown codes are shown as the code itself.
pub fn manufacturer(key: &str) -> Option<String> {
    let parts: Vec<&str> = key.split('#').collect();
    if parts.len() < 2 || parts[1].chars().count() < 3 {
        return None;
    }
    let code: String = parts[1].chars().take(3).collect::<String>().to_uppercase();
    Some(MAKERS.iter().find(|(c, _)| *c == code).map(|(_, m)| m.to_string()).unwrap_or(code))
}

/// The monitor's model name from its EDID in the registry (cached: it never changes).
fn edid_name(device_id: &str) -> Option<String> {
    static CACHE: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
    if let Ok(mut c) = CACHE.lock() {
        if let Some(hit) = c.get_or_insert_with(HashMap::new).get(device_id) {
            return hit.clone();
        }
    }
    let found = (|| {
        let parts: Vec<&str> = device_id.split('#').collect();
        if parts.len() < 3 {
            return None;
        }
        let path = format!("SYSTEM\\CurrentControlSet\\Enum\\DISPLAY\\{}\\{}\\Device Parameters", parts[1], parts[2]);
        let key = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(&path, winreg::enums::KEY_READ)
            .ok()?;
        let edid = key.get_raw_value("EDID").ok()?.bytes;
        for off in [54usize, 72, 90, 108] {
            if edid.len() < off + 18 {
                continue;
            }
            let block = &edid[off..off + 18];
            if block[..3] == [0, 0, 0] && block[3] == 0xFC {
                let raw = &block[5..];
                let end = raw.iter().position(|&b| b == b'\n').unwrap_or(raw.len());
                let name: String = raw[..end].iter().filter(|b| b.is_ascii()).map(|&b| b as char).collect();
                let name = name.trim().to_string();
                return if name.is_empty() { None } else { Some(name) };
            }
        }
        None
    })();
    if let Ok(mut c) = CACHE.lock() {
        c.get_or_insert_with(HashMap::new).insert(device_id.to_string(), found.clone());
    }
    found
}

/// Stable hardware id for a gdi name, plus the EDID model name.
fn hardware_identity(gdi: &str) -> (String, Option<String>) {
    let mut dev = DISPLAY_DEVICEW::new();
    let name = wide(gdi);
    let ok = unsafe { EnumDisplayDevicesW(name.as_ptr(), 0, &mut dev, EDD_GET_DEVICE_INTERFACE_NAME) } != 0;
    if ok {
        let id = from_wide(&dev.DeviceID).trim().to_string();
        if !id.is_empty() {
            let model = edid_name(&id);
            return (id.to_lowercase(), model);
        }
    }
    (gdi.to_string(), None)
}

/// Displays in the order Windows enumerates them (the order the very old list-position
/// settings referred to).
fn raw_displays() -> Vec<Display> {
    let mut out = Vec::new();
    for i in 0..32u32 {
        let mut dd = DISPLAY_DEVICEW::new();
        if unsafe { EnumDisplayDevicesW(std::ptr::null(), i, &mut dd, 0) } == 0 {
            break;
        }
        if dd.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP == 0
            || dd.StateFlags & DISPLAY_DEVICE_MIRRORING_DRIVER != 0
        {
            continue;
        }
        let gdi = from_wide(&dd.DeviceName);
        let mut dm = DEVMODEW::new();
        let name = wide(&gdi);
        if unsafe { EnumDisplaySettingsW(name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) } == 0 {
            continue;
        }
        if dm.dmPelsWidth == 0 || dm.dmPelsHeight == 0 {
            continue;
        }
        let (key, model) = hardware_identity(&gdi);
        let maker = manufacturer(&key);
        out.push(Display {
            gdi,
            key,
            model,
            maker,
            x: dm.dmPositionX,
            y: dm.dmPositionY,
            width: dm.dmPelsWidth as i32,
            height: dm.dmPelsHeight as i32,
            is_primary: dd.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE != 0,
            refresh: if dm.dmDisplayFrequency > 1 { dm.dmDisplayFrequency } else { 0 },
            number: 0,
            position: "Display".into(),
        });
    }
    // the primary display is the one at (0, 0) if Windows didn't flag one
    if !out.iter().any(|d| d.is_primary) {
        for d in out.iter_mut() {
            d.is_primary = d.x == 0 && d.y == 0;
        }
    }
    out
}

/// Refresh rates (Hz) a display supports at its current resolution and colour depth,
/// lowest first.
pub fn refresh_rates(gdi: &str) -> Vec<u32> {
    let name = wide(gdi);
    let mut cur = DEVMODEW::new();
    if unsafe { EnumDisplaySettingsW(name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut cur) } == 0 {
        return Vec::new();
    }
    let mut rates = Vec::new();
    for i in 0..4096u32 {
        let mut dm = DEVMODEW::new();
        if unsafe { EnumDisplaySettingsW(name.as_ptr(), i, &mut dm) } == 0 {
            break;
        }
        if dm.dmPelsWidth == cur.dmPelsWidth
            && dm.dmPelsHeight == cur.dmPelsHeight
            && dm.dmBitsPerPel == cur.dmBitsPerPel
            && dm.dmDisplayFrequency > 1
        {
            rates.push(dm.dmDisplayFrequency);
        }
    }
    if cur.dmDisplayFrequency > 1 {
        rates.push(cur.dmDisplayFrequency);
    }
    rates.sort_unstable();
    rates.dedup();
    rates
}

/// Change a display's refresh rate (kept by Windows after a restart).
pub fn set_refresh(gdi: &str, hz: u32) -> Result<(), String> {
    let name = wide(gdi);
    let mut dm = DEVMODEW::new();
    if unsafe { EnumDisplaySettingsW(name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) } == 0 {
        return Err("couldn't read the display's settings".into());
    }
    if dm.dmDisplayFrequency == hz {
        return Ok(());
    }
    dm.dmDisplayFrequency = hz;
    dm.dmFields = DM_DISPLAYFREQUENCY;
    let test = unsafe { ChangeDisplaySettingsExW(name.as_ptr(), &dm, 0, CDS_TEST, std::ptr::null()) };
    if test != DISP_CHANGE_SUCCESSFUL {
        return Err(format!("the display doesn't accept {hz} Hz (code {test})"));
    }
    let result = unsafe { ChangeDisplaySettingsExW(name.as_ptr(), &dm, 0, CDS_UPDATEREGISTRY, std::ptr::null()) };
    if result != DISP_CHANGE_SUCCESSFUL {
        return Err(format!("Windows didn't allow the change (code {result})"));
    }
    trace(&format!("refresh rate of {gdi} set to {hz} Hz"));
    Ok(())
}

/// Connected displays, ordered and named left to right.
pub fn current() -> Vec<Display> {
    let mut displays = raw_displays();
    displays.sort_by(|a, b| {
        let ca = a.x as f64 + a.width as f64 / 2.0;
        let cb = b.x as f64 + b.width as f64 / 2.0;
        ca.partial_cmp(&cb).unwrap_or(std::cmp::Ordering::Equal).then(a.y.cmp(&b.y))
    });
    let names: Option<&[&str]> = match displays.len() {
        1 => Some(&["Display"]),
        2 => Some(&["Left", "Right"]),
        3 => Some(&["Left", "Middle", "Right"]),
        4 => Some(&["Far left", "Centre-left", "Centre-right", "Far right"]),
        _ => None,
    };
    for (i, d) in displays.iter_mut().enumerate() {
        d.number = i + 1;
        d.position = match names {
            Some(n) => n[i].to_string(),
            None => format!("Screen {} from left", i + 1),
        };
    }
    // All screens stacked in one column (rare): name them top to bottom instead
    let overlap_x = |a: &Display, b: &Display| {
        ((a.x + a.width).min(b.x + b.width) - a.x.max(b.x)) as f64 > a.width.min(b.width) as f64 / 2.0
    };
    if matches!(displays.len(), 2 | 3) && displays.iter().all(|a| displays.iter().all(|b| overlap_x(a, b))) {
        let mut order: Vec<usize> = (0..displays.len()).collect();
        order.sort_by_key(|&i| displays[i].y);
        let names: &[&str] = if displays.len() == 2 { &["Top", "Bottom"] } else { &["Top", "Middle", "Bottom"] };
        for (rank, i) in order.into_iter().enumerate() {
            displays[i].position = names[rank].to_string();
        }
    }
    displays
}

/// Find a connected display by saved key (hardware id, or an older-style DISPLAYn name).
pub fn find<'a>(displays: &'a [Display], key: Option<&str>) -> Option<&'a Display> {
    let k = key?.to_lowercase();
    if k.is_empty() {
        return None;
    }
    displays.iter().find(|d| d.key == k).or_else(|| displays.iter().find(|d| d.gdi.to_lowercase() == k))
}

/// Label for a saved display. If it's not connected right now, describe it from what was
/// remembered the last time it was (the saved choice itself is never thrown away).
pub fn label_for_key(displays: &[Display], settings: &Settings, key: Option<&str>) -> Option<String> {
    if let Some(d) = find(displays, key) {
        return Some(d.label());
    }
    let key = key?.to_lowercase();
    let info = settings.known_displays.get(&key)?;
    let name = info.maker.clone().or_else(|| info.model.clone()).unwrap_or_else(|| "Monitor".into());
    Some(format!("{} ({}×{}) – not connected", name, info.width, info.height))
}

/// Record name/resolution of connected displays so offline ones can still be described.
pub fn remember(settings: &mut Settings, displays: &[Display]) -> bool {
    let mut changed = false;
    for d in displays {
        let info = KnownDisplay {
            model: d.model.clone(),
            maker: d.maker.clone(),
            width: d.width as i64,
            height: d.height as i64,
        };
        if settings.known_displays.get(&d.key) != Some(&info) {
            settings.known_displays.insert(d.key.clone(), info);
            changed = true;
        }
    }
    changed
}

/// Convert older saved values (list positions, DISPLAYn names) to hardware ids where possible.
fn normalise_key(displays: &[Display], value: Option<&str>) -> Option<String> {
    match value {
        Some(v) if v.starts_with("#idx:") => {
            let idx: usize = v[5..].parse().ok()?;
            let raw = raw_displays();
            let gdi = raw.get(idx)?.gdi.clone();
            find(displays, Some(&gdi)).map(|d| d.key.clone())
        }
        Some(v) if !v.is_empty() => {
            // keep unknown ids (the monitor may just be unplugged)
            Some(find(displays, Some(v)).map(|d| d.key.clone()).unwrap_or_else(|| v.to_string()))
        }
        _ => displays.iter().find(|d| d.is_primary).map(|d| d.key.clone()),
    }
}

/// Bring settings.json up to date (hardware ids, explicit Game monitor, remembered displays).
pub fn migrate() -> Settings {
    crate::settings::ensure_file();
    let mut s = crate::settings::load();
    let displays = current();
    let mut changed = remember(&mut s, &displays);
    if s.game_monitor.is_none() {
        // Save an explicit Game monitor so it never silently follows the Desktop monitor.
        // Start from the display most of your games already use, else the desktop one.
        let mut counts: HashMap<String, usize> = HashMap::new();
        for g in &s.games {
            if let Some(d) = find(&displays, g.monitor.as_deref()) {
                *counts.entry(d.key.clone()).or_default() += 1;
            }
        }
        s.game_monitor =
            counts.into_iter().max_by_key(|(_, n)| *n).map(|(k, _)| k).or_else(|| s.default_monitor.clone());
        changed = true;
    }
    for field in [&mut s.default_monitor, &mut s.game_monitor] {
        let new = normalise_key(&displays, field.as_deref());
        if *field != new {
            *field = new;
            changed = true;
        }
    }
    for g in &mut s.games {
        let new = normalise_key(&displays, g.monitor.as_deref());
        if g.monitor != new {
            g.monitor = new;
            changed = true;
        }
    }
    if changed {
        crate::settings::save(&s);
    }
    s
}

/// Make the given display primary using the Windows API.
///
/// Windows defines the primary display as the one at (0, 0), so every display is shifted
/// by the target's current offset, then all changes are applied at once.
fn set_primary_native(target_gdi: &str) -> Result<(), String> {
    let raw = raw_displays();
    let mut modes: Vec<(String, DEVMODEW)> = Vec::new();
    for d in &raw {
        let mut dm = DEVMODEW::new();
        let name = wide(&d.gdi);
        if unsafe { EnumDisplaySettingsW(name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) } == 0 {
            return Err(format!("couldn't read the settings of {}", d.gdi));
        }
        modes.push((d.gdi.clone(), dm));
    }
    let target = modes.iter().find(|(n, _)| n == target_gdi).ok_or("display not found")?.1;
    let (dx, dy) = (target.dmPositionX, target.dmPositionY);
    // target first, then the others
    modes.sort_by_key(|(n, _)| n != target_gdi);
    for (name, mut dm) in modes {
        dm.dmPositionX -= dx;
        dm.dmPositionY -= dy;
        dm.dmFields |= DM_POSITION;
        let mut flags = CDS_UPDATEREGISTRY | CDS_NORESET;
        if name == target_gdi {
            flags |= CDS_SET_PRIMARY;
        }
        let w = wide(&name);
        let result = unsafe { ChangeDisplaySettingsExW(w.as_ptr(), &dm, 0, flags, std::ptr::null()) };
        if result != DISP_CHANGE_SUCCESSFUL {
            return Err(format!("ChangeDisplaySettingsEx failed for {name} (code {result})"));
        }
    }
    // apply everything
    unsafe { ChangeDisplaySettingsExW(std::ptr::null(), std::ptr::null(), 0, 0, std::ptr::null()) };
    Ok(())
}

/// Make a display primary. Returns true if a switch happened.
pub fn set_monitor(key: Option<&str>) -> bool {
    let displays = current();
    let Some(target) = find(&displays, key) else {
        // that display isn't connected right now (or none is chosen)
        trace(&match key {
            Some(k) if !k.is_empty() => format!("monitor {k} isn't connected - not switching"),
            _ => "no monitor chosen - not switching".to_string(),
        });
        return false;
    };
    if target.is_primary {
        trace(&format!("{} is already the main display", target.label()));
        return false;
    }
    trace(&format!("switching primary display to {}", target.label()));
    match set_primary_native(&target.gdi) {
        Ok(()) => true,
        Err(e) => {
            trace(&format!("monitor switch failed: {e}"));
            false
        }
    }
}

/// Keys of the connected displays, for noticing connects/disconnects.
pub fn keys(displays: &[Display]) -> Vec<String> {
    displays.iter().map(|d| d.key.clone()).collect()
}
