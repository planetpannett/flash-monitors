//! Game icons: read out of the exe once and cached as small PNGs in icon-cache (same file
//! names as the earlier GameMonitor, so its cache is reused).
use crate::paths;
use crate::win::*;
use std::ffi::c_void;
use std::path::PathBuf;

/// Icons are read out of exes at 256 px (Windows' largest icon size) and shrunk for the
/// screen when drawn, so they stay sharp at any display scaling.
pub const SIZE: u32 = 256;
const CACHE_DIR: &str = "icon-cache";

pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub enum Lookup {
    Hit(Rgba),
    NoIcon,
    Miss,
}

fn cache_files(exe: &str) -> (PathBuf, PathBuf) {
    let stamp = std::fs::metadata(exe)
        .ok()
        .and_then(|m| {
            let secs = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
            Some(format!("{}-{}", m.len(), secs))
        })
        .unwrap_or_else(|| "missing".into());
    // "|256": 256 px icons get their own cache files (the earlier 64 px ones are ignored)
    let key = sha1_smol::Sha1::from(format!("{}|{}|256", paths::normcase(exe), stamp)).hexdigest();
    let dir = PathBuf::from(CACHE_DIR);
    (dir.join(format!("{key}.png")), dir.join(format!("{key}.none")))
}

fn load_png(path: &PathBuf) -> Option<Rgba> {
    let img = image::open(path).ok()?.to_rgba8();
    Some(Rgba { width: img.width(), height: img.height(), pixels: img.into_raw() })
}

pub fn lookup(exe: &str) -> Lookup {
    let (png, none) = cache_files(exe);
    if png.is_file() {
        return match load_png(&png) {
            Some(img) => Lookup::Hit(img),
            None => Lookup::Miss,
        };
    }
    if none.is_file() {
        return Lookup::NoIcon;
    }
    Lookup::Miss
}

/// Extract the icon from the exe and save it to the cache. Safe on any thread.
pub fn store(exe: &str) -> Option<Rgba> {
    let img = extract(exe);
    let (png, none) = cache_files(exe);
    let _ = std::fs::create_dir_all(CACHE_DIR);
    match &img {
        Some(i) => {
            if let Some(buf) = image::RgbaImage::from_raw(i.width, i.height, i.pixels.clone()) {
                let _ = buf.save(&png);
            }
        }
        None => {
            let _ = std::fs::write(&none, b"");
        }
    }
    img
}

/// Cached icon, extracting it first if needed.
pub fn get(exe: &str) -> Option<Rgba> {
    match lookup(exe) {
        Lookup::Hit(i) => Some(i),
        Lookup::NoIcon => None,
        Lookup::Miss => store(exe),
    }
}

/// The exe's main icon at 64×64, as RGBA.
fn extract(exe: &str) -> Option<Rgba> {
    if exe.is_empty() || !std::path::Path::new(exe).is_file() {
        return None;
    }
    unsafe {
        let path = wide(exe);
        let mut large: H = 0;
        let mut small: H = 0;
        let hr = SHDefExtractIconW(path.as_ptr(), 0, 0, &mut large, &mut small, SIZE | (16 << 16));
        if small != 0 {
            DestroyIcon(small);
        }
        if hr != 0 || large == 0 {
            if large != 0 {
                DestroyIcon(large);
            }
            return None;
        }
        let img = icon_to_rgba(large);
        DestroyIcon(large);
        img
    }
}

unsafe fn bitmap_pixels(hdc: H, hbm: H, w: i32, h: i32) -> Option<Vec<u8>> {
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h; // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let lines = GetDIBits(hdc, hbm, 0, h as u32, buf.as_mut_ptr() as *mut c_void, &mut bmi, DIB_RGB_COLORS);
    if lines == 0 {
        None
    } else {
        Some(buf)
    }
}

unsafe fn icon_to_rgba(icon: H) -> Option<Rgba> {
    let mut info: ICONINFO = std::mem::zeroed();
    if GetIconInfo(icon, &mut info) == 0 {
        return None;
    }
    let result = (|| {
        if info.hbmColor == 0 {
            return None; // monochrome icon: not worth showing
        }
        let mut bm: BITMAP = std::mem::zeroed();
        if GetObjectW(info.hbmColor, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut c_void) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 || w > 1024 || h > 1024 {
            return None;
        }
        let hdc = GetDC(0);
        let color = bitmap_pixels(hdc, info.hbmColor, w, h);
        let mask = if info.hbmMask != 0 { bitmap_pixels(hdc, info.hbmMask, w, h) } else { None };
        ReleaseDC(0, hdc);
        let mut px = color?;
        let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
        for (i, p) in px.chunks_exact_mut(4).enumerate() {
            p.swap(0, 2); // BGRA -> RGBA
            if !has_alpha {
                // old-style icon: transparency comes from the mask (white = transparent)
                let transparent = mask.as_ref().map(|m| m[i * 4] != 0).unwrap_or(false);
                p[3] = if transparent { 0 } else { 255 };
            }
        }
        let mut img = image::RgbaImage::from_raw(w as u32, h as u32, px)?;
        if img.width() > SIZE || img.height() > SIZE || img.width() != img.height() {
            img = image::imageops::resize(&img, SIZE, SIZE, image::imageops::FilterType::Lanczos3);
        }
        Some(Rgba { width: img.width(), height: img.height(), pixels: img.into_raw() })
    })();
    if info.hbmColor != 0 {
        DeleteObject(info.hbmColor);
    }
    if info.hbmMask != 0 {
        DeleteObject(info.hbmMask);
    }
    result
}

/// The product name from the exe's version info ("Cyberpunk 2077"), else the exe's name.
pub fn product_name(exe: &str) -> String {
    const GENERIC: &[&str] = &["BootstrapPackagedGame"];
    let fallback = paths::exe_stem(exe);
    unsafe {
        let path = wide(exe);
        let mut handle = 0u32;
        let size = GetFileVersionInfoSizeW(path.as_ptr(), &mut handle);
        if size == 0 {
            return fallback;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr() as *mut c_void) == 0 {
            return fallback;
        }
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let sub = wide("\\VarFileInfo\\Translation");
        if VerQueryValueW(data.as_ptr() as *const c_void, sub.as_ptr(), &mut ptr, &mut len) == 0
            || len < 4
            || ptr.is_null()
        {
            return fallback;
        }
        let pair = std::slice::from_raw_parts(ptr as *const u16, 2);
        let (lang, codepage) = (pair[0], pair[1]);
        let sub = wide(&format!("\\StringFileInfo\\{lang:04X}{codepage:04X}\\ProductName"));
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if VerQueryValueW(data.as_ptr() as *const c_void, sub.as_ptr(), &mut ptr, &mut len) == 0
            || ptr.is_null()
            || len == 0
        {
            return fallback;
        }
        let name = from_wide(std::slice::from_raw_parts(ptr as *const u16, len as usize));
        let name = name.trim();
        if name.is_empty() || GENERIC.contains(&name) {
            fallback
        } else {
            name.to_string()
        }
    }
}
