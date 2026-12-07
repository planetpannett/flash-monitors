//! Steam icons for Steam games, from two optional sources (Settings → Steam):
//!
//! * Your own Steam artwork: custom art saved in Steam's grid folder
//!   (Steam\userdata\<id>\config\grid, where Steam Art Manager puts it) is turned into a
//!   square icon – the custom icon if there is one, else the logo on a dark tile, else a square
//!   from the top of the cover. Saved as icon-cache\grid-<appid>.png. No key needed.
//! * A Steam Web API key: Steam's own (official) icon for each game.
//!
//! Both are refreshed every time you scan for games.
//!
//! Uses IStoreBrowseService/GetItems (assets → community_icon) and Steam's image CDN; icons are
//! kept in icon-cache as steam-<appid>.png, with the icon's hash in steam-<appid>.txt so an
//! icon is only downloaded again when Steam changes it.
use crate::log::trace;
use crate::paths;
use crate::settings;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const CACHE_DIR: &str = "icon-cache";
const API: &str = "https://api.steampowered.com/IStoreBrowseService/GetItems/v1/";
const ICON_URL: &str = "https://cdn.cloudflare.steamstatic.com/steamcommunity/public/images/apps";
const BATCH: usize = 50;

static ICONS_CHANGED: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);

/// True once after new Steam icons were saved (the window then reloads its icons).
pub fn take_icons_changed() -> bool {
    ICONS_CHANGED.swap(false, Ordering::SeqCst)
}

pub fn icon_file(appid: u32) -> PathBuf {
    PathBuf::from(CACHE_DIR).join(format!("steam-{appid}.png"))
}

fn hash_file(appid: u32) -> PathBuf {
    PathBuf::from(CACHE_DIR).join(format!("steam-{appid}.txt"))
}

pub fn has_icon(appid: u32) -> bool {
    icon_file(appid).is_file()
}

// ------------------------------------------------------------------ your own Steam artwork

pub fn grid_icon_file(appid: u32) -> PathBuf {
    PathBuf::from(CACHE_DIR).join(format!("grid-{appid}.png"))
}

fn grid_stamp_file(appid: u32) -> PathBuf {
    PathBuf::from(CACHE_DIR).join(format!("grid-{appid}.txt"))
}

pub fn has_grid_icon(appid: u32) -> bool {
    grid_icon_file(appid).is_file()
}

const IMAGE_EXTS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];
const GRID_ICON: u32 = 256; // big enough to stay sharp at 200 % display scaling

/// Steam's install folder.
fn steam_root() -> Option<PathBuf> {
    use winreg::enums::*;
    let from = |hive, path: &str, value: &str| -> Option<PathBuf> {
        let v: String =
            winreg::RegKey::predef(hive).open_subkey_with_flags(path, KEY_READ).ok()?.get_value(value).ok()?;
        let p = PathBuf::from(v.replace('/', "\\"));
        p.is_dir().then_some(p)
    };
    from(HKEY_CURRENT_USER, "Software\\Valve\\Steam", "SteamPath")
        .or_else(|| from(HKEY_LOCAL_MACHINE, "SOFTWARE\\WOW6432Node\\Valve\\Steam", "InstallPath"))
        .or_else(|| from(HKEY_LOCAL_MACHINE, "SOFTWARE\\Valve\\Steam", "InstallPath"))
        .or_else(|| {
            let p = PathBuf::from("C:\\Program Files (x86)\\Steam");
            p.is_dir().then_some(p)
        })
}

/// Every Steam user's grid folder on this PC, most recently changed first (that's normally
/// the account you use).
fn grid_dirs() -> Vec<PathBuf> {
    let Some(root) = steam_root() else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(root.join("userdata")) else { return Vec::new() };
    let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .map(|e| e.path().join("config").join("grid"))
        .filter(|p| p.is_dir())
        .map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p))
        .collect();
    dirs.sort_by(|a, b| b.0.cmp(&a.0));
    dirs.into_iter().map(|(_, p)| p).collect()
}

fn is_image(p: &std::path::Path) -> bool {
    p.extension().and_then(|e| e.to_str()).map(|e| IMAGE_EXTS.contains(&e.to_lowercase().as_str())).unwrap_or(false)
}

/// Is there any custom Steam artwork on this PC?
pub fn has_grid_art() -> bool {
    library_cache().is_some()
        || grid_dirs()
            .iter()
            .any(|d| std::fs::read_dir(d).map(|rd| rd.flatten().any(|e| is_image(&e.path()))).unwrap_or(false))
}

#[derive(Clone, Copy, PartialEq)]
enum ArtKind {
    Icon,
    Logo,
    Cover,
}

/// Steam's library folder (appcache\librarycache).
fn library_cache() -> Option<PathBuf> {
    let p = steam_root()?.join("appcache").join("librarycache");
    p.is_dir().then_some(p)
}

/// The icon Steam shows for a game in its library. Steam Art Manager saves a custom icon for
/// a Steam game by replacing this file, so it's the custom icon when you've set one.
/// Newer Steam: librarycache\<appid>\<40-character hash>.jpg; older: librarycache\<appid>_icon.jpg.
fn library_icon(appid: u32) -> Option<PathBuf> {
    let lc = library_cache()?;
    let is_hash = |stem: &str| stem.len() == 40 && stem.chars().all(|c| c.is_ascii_hexdigit());
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(lc.join(appid.to_string()))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && is_image(p))
                .filter(|p| p.file_stem().and_then(|s| s.to_str()).map(is_hash).unwrap_or(false))
                .map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p))
                .collect()
        })
        .unwrap_or_default();
    found.sort_by(|a, b| b.0.cmp(&a.0)); // newest first
    if let Some((_, p)) = found.into_iter().next() {
        return Some(p);
    }
    IMAGE_EXTS.iter().map(|ext| lc.join(format!("{appid}_icon.{ext}"))).find(|p| p.is_file())
}

/// Art that could make a game's icon, best first: a custom icon in the grid folder, the
/// non-Steam shortcut's own icon (`shortcut_icon`), Steam's library icon (your custom icon if
/// you set one with Steam Art Manager), the logo, the cover. Later ones are only used if the
/// earlier ones can't be read.
fn art_candidates(dirs: &[PathBuf], appid: u32, shortcut_icon: Option<&PathBuf>) -> Vec<(ArtKind, PathBuf)> {
    let mut out = Vec::new();
    let in_grid = |suffix: &str| -> Option<PathBuf> {
        dirs.iter()
            .flat_map(|d| IMAGE_EXTS.iter().map(move |e| d.join(format!("{appid}{suffix}.{e}"))))
            .find(|p| p.is_file())
    };
    if let Some(p) = in_grid("_icon") {
        out.push((ArtKind::Icon, p));
    }
    if let Some(p) = shortcut_icon.filter(|p| p.is_file()) {
        out.push((ArtKind::Icon, p.clone()));
    }
    if let Some(p) = library_icon(appid) {
        out.push((ArtKind::Icon, p));
    }
    if let Some(p) = in_grid("_logo") {
        out.push((ArtKind::Logo, p));
    }
    if let Some(p) = in_grid("p") {
        out.push((ArtKind::Cover, p));
    }
    out
}

// ------------------------------------------------------------------ non-Steam games in Steam

/// A non-Steam game added to Steam (from shortcuts.vdf).
pub struct Shortcut {
    pub appid: u32,
    pub name: String,
    pub exe: String,
    pub start_dir: String,
    pub icon: String,
}

/// Read Steam's binary shortcuts.vdf.
fn parse_shortcuts(data: &[u8]) -> Vec<Shortcut> {
    #[derive(Debug)]
    enum V {
        Obj(Vec<(String, V)>),
        Str(String),
        Int(u32),
        Other,
    }
    fn cstr(d: &[u8], i: &mut usize) -> Option<String> {
        let end = d[*i..].iter().position(|&b| b == 0)? + *i;
        let s = String::from_utf8_lossy(&d[*i..end]).into_owned();
        *i = end + 1;
        Some(s)
    }
    fn obj(d: &[u8], i: &mut usize, depth: u32) -> Option<Vec<(String, V)>> {
        if depth > 16 {
            return None;
        }
        let mut out = Vec::new();
        loop {
            let t = *d.get(*i)?;
            *i += 1;
            if t == 8 {
                return Some(out);
            }
            let key = cstr(d, i)?;
            let v = match t {
                0 => V::Obj(obj(d, i, depth + 1)?),
                1 => V::Str(cstr(d, i)?),
                2 => {
                    let b = d.get(*i..*i + 4)?;
                    *i += 4;
                    V::Int(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                }
                3 => {
                    *i += 4;
                    V::Other
                }
                7 => {
                    *i += 8;
                    V::Other
                }
                _ => return None,
            };
            out.push((key, v));
        }
    }
    let mut i = 0;
    let Some(root) = obj(data, &mut i, 0) else { return Vec::new() };
    let mut out = Vec::new();
    for (k, v) in root {
        if !k.eq_ignore_ascii_case("shortcuts") {
            continue;
        }
        let V::Obj(entries) = v else { continue };
        for (_, entry) in entries {
            let V::Obj(fields) = entry else { continue };
            let get = |name: &str| {
                fields.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).and_then(|(_, v)| match v {
                    V::Str(s) => Some(s.clone()),
                    _ => None,
                })
            };
            let appid = fields.iter().find(|(k, _)| k.eq_ignore_ascii_case("appid")).and_then(|(_, v)| match v {
                V::Int(n) => Some(*n),
                _ => None,
            });
            let Some(appid) = appid else { continue };
            out.push(Shortcut {
                appid,
                name: get("AppName").unwrap_or_default(),
                exe: get("Exe").unwrap_or_default().trim().trim_matches('"').to_string(),
                start_dir: get("StartDir").unwrap_or_default().trim().trim_matches('"').to_string(),
                icon: get("icon").unwrap_or_default().trim().trim_matches('"').to_string(),
            });
        }
    }
    out
}

/// Every non-Steam game added to Steam on this PC (all Steam users).
pub fn shortcuts() -> Vec<Shortcut> {
    let Some(root) = steam_root() else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(root.join("userdata")) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        if let Ok(data) = std::fs::read(e.path().join("config").join("shortcuts.vdf")) {
            out.extend(parse_shortcuts(&data));
        }
    }
    out
}

fn simple_name(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// Give games in settings.json that are also non-Steam games in Steam their shortcut id (by
/// exe, then install folder, then name). Returns (shortcut id, the shortcut's icon file) for
/// every linked game.
fn link_shortcuts(list: &[Shortcut]) -> Vec<(u32, Option<PathBuf>)> {
    if list.is_empty() {
        return Vec::new();
    }
    let mut s = settings::load();
    let mut changed = false;
    for g in s.games.iter_mut().filter(|g| g.steam_appid.is_none()) {
        let exe = paths::norm(&g.path);
        let folder = g.folder.as_deref().filter(|f| !f.is_empty()).map(paths::folder_prefix);
        let name = simple_name(&g.name);
        let hit = list
            .iter()
            .find(|sc| !sc.exe.is_empty() && paths::norm(&sc.exe) == exe)
            .or_else(|| {
                folder.as_ref().and_then(|f| {
                    list.iter().find(|sc| !sc.exe.is_empty() && paths::norm(&sc.exe).starts_with(f.as_str()))
                })
            })
            .or_else(|| list.iter().find(|sc| !name.is_empty() && simple_name(&sc.name) == name));
        let id = hit.map(|sc| sc.appid);
        if g.steam_shortcut != id {
            g.steam_shortcut = id;
            changed = true;
        }
    }
    if changed {
        settings::save(&s);
    }
    s.games
        .iter()
        .filter_map(|g| g.steam_shortcut)
        .map(|id| {
            let icon = list.iter().find(|sc| sc.appid == id).map(|sc| PathBuf::from(&sc.icon)).filter(|p| p.is_file());
            (id, icon)
        })
        .collect()
}

/// Every game in the list that has Steam artwork: Steam games (linked by install folder) and
/// non-Steam games added to Steam. Returns (Steam id, shortcut icon file if any).
pub fn art_targets(installed: &[(String, u32)]) -> Vec<(u32, Option<PathBuf>)> {
    let mut out: Vec<(u32, Option<PathBuf>)> = link_games(installed).into_iter().map(|id| (id, None)).collect();
    out.extend(link_shortcuts(&shortcuts()));
    out.sort_by_key(|(id, _)| *id);
    out.dedup_by_key(|(id, _)| *id);
    out
}

/// Round the corners of a square icon (soft edge).
fn round_corners(img: &mut image::RgbaImage, radius: f32) {
    let (w, h) = (img.width() as f32, img.height() as f32);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let cx = if fx < radius {
            radius
        } else if fx > w - radius {
            w - radius
        } else {
            fx
        };
        let cy = if fy < radius {
            radius
        } else if fy > h - radius {
            h - radius
        } else {
            fy
        };
        let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
        let cover = (radius - d + 0.5).clamp(0.0, 1.0);
        px[3] = (px[3] as f32 * cover) as u8;
    }
}

/// Read an image by its contents, not its name: Steam Art Manager saves custom icons as .ico
/// (or .png) files named .jpg, which Steam doesn't mind.
fn decode_art(path: &std::path::Path) -> Result<image::RgbaImage, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.starts_with(&[0, 0, 1, 0]) {
        if let Some(img) = decode_ico(&bytes) {
            return Ok(img);
        }
    }
    image::load_from_memory(&bytes).map(|i| i.to_rgba8()).map_err(|e| e.to_string())
}

/// The largest picture in an .ico file. Done by hand because many icons from icon sites list a
/// 256×256 entry that really holds a 512 or 1024 px PNG, which the image library rejects.
fn decode_ico(bytes: &[u8]) -> Option<image::RgbaImage> {
    let u16_at = |o: usize| bytes.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |o: usize| bytes.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let count = u16_at(4)? as usize;
    // (pixels, is_png, entry index, data)
    let mut entries: Vec<(u64, bool, usize, &[u8])> = Vec::new();
    for i in 0..count.min(64) {
        let e = 6 + 16 * i;
        let (w, h) = (*bytes.get(e)? as u64, *bytes.get(e + 1)? as u64);
        let (w, h) = (if w == 0 { 256 } else { w }, if h == 0 { 256 } else { h });
        let size = u32_at(e + 8)? as usize;
        let off = u32_at(e + 12)? as usize;
        let Some(data) = bytes.get(off..off.saturating_add(size)) else { continue };
        let is_png = data.starts_with(b"\x89PNG");
        // a PNG's real size is in its header
        let pixels = if is_png && data.len() >= 24 {
            let pw = u32::from_be_bytes([data[16], data[17], data[18], data[19]]) as u64;
            let ph = u32::from_be_bytes([data[20], data[21], data[22], data[23]]) as u64;
            pw * ph
        } else {
            w * h
        };
        entries.push((pixels, is_png, i, data));
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1))); // biggest first, PNG before BMP
    for (_, is_png, i, data) in entries {
        if is_png {
            if let Ok(img) = image::load_from_memory_with_format(data, image::ImageFormat::Png) {
                return Some(img.to_rgba8());
            }
        } else {
            // a bitmap entry: wrap it in a one-picture .ico and let the image library read it
            let e = 6 + 16 * i;
            let mut one = vec![0u8, 0, 1, 0, 1, 0];
            one.extend_from_slice(bytes.get(e..e + 12)?);
            one.extend_from_slice(&22u32.to_le_bytes());
            one.extend_from_slice(data);
            if let Ok(img) = image::load_from_memory_with_format(&one, image::ImageFormat::Ico) {
                return Some(img.to_rgba8());
            }
        }
    }
    None
}

/// Make the square icon for one piece of art.
fn make_icon(kind: ArtKind, path: &std::path::Path) -> Result<image::RgbaImage, String> {
    use image::imageops::{self, FilterType};
    let src = decode_art(path)?;
    let (w, h) = (src.width(), src.height());
    if w == 0 || h == 0 {
        return Err("empty image".into());
    }
    let mut out = match kind {
        ArtKind::Icon | ArtKind::Cover => {
            // a square from the middle (icon) or the top-centre (cover)
            let side = w.min(h);
            let x = (w - side) / 2;
            let y = if kind == ArtKind::Icon { (h - side) / 2 } else { 0 };
            let square = imageops::crop_imm(&src, x, y, side, side).to_image();
            if kind == ArtKind::Icon && side <= GRID_ICON {
                square // small icons stay as they are (no blurry upscaling)
            } else {
                imageops::resize(&square, GRID_ICON, GRID_ICON, FilterType::Lanczos3)
            }
        }
        ArtKind::Logo => {
            // the see-through logo fitted onto a dark tile
            let mut tile = image::RgbaImage::from_pixel(GRID_ICON, GRID_ICON, image::Rgba([0x22, 0x27, 0x31, 255]));
            let room = GRID_ICON as f32 * 0.84;
            let scale = (room / w as f32).min(room / h as f32);
            let (nw, nh) = (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1));
            let logo = imageops::resize(&src, nw, nh, FilterType::Lanczos3);
            let x = (GRID_ICON - nw) as i64 / 2;
            let y = (GRID_ICON - nh) as i64 / 2;
            imageops::overlay(&mut tile, &logo, x, y);
            tile
        }
    };
    if kind != ArtKind::Icon {
        round_corners(&mut out, GRID_ICON as f32 * 0.2);
    }
    Ok(out)
}

/// Turn your custom Steam artwork into icons for these Steam games. Only art that has changed
/// since last time is redone, unless `force` (Refresh). Returns a short message for the window.
pub fn update_grid_icons(targets: &[(u32, Option<PathBuf>)], force: bool) -> String {
    let dirs = grid_dirs();
    if dirs.is_empty() && library_cache().is_none() {
        return "Steam artwork: no Steam artwork found on this PC".into();
    }
    let _ = std::fs::create_dir_all(CACHE_DIR);
    let (mut made, mut with_art) = (0, 0);
    for (id, shortcut_icon) in targets {
        let id = *id;
        let candidates = art_candidates(&dirs, id, shortcut_icon.as_ref());
        if candidates.is_empty() {
            // art removed since last time: back to the normal icon
            if has_grid_icon(id) {
                let _ = std::fs::remove_file(grid_icon_file(id));
                let _ = std::fs::remove_file(grid_stamp_file(id));
                made += 1;
            }
            continue;
        }
        with_art += 1;
        for (kind, path) in candidates {
            let stamp = std::fs::metadata(&path)
                .map(|m| {
                    let secs = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    format!("{}|{}|{}", path.display(), m.len(), secs)
                })
                .unwrap_or_default();
            let same = std::fs::read_to_string(grid_stamp_file(id)).map(|s| s == stamp).unwrap_or(false);
            if same && has_grid_icon(id) && !force {
                break; // up to date
            }
            match make_icon(kind, &path) {
                Ok(img) => {
                    if img.save(grid_icon_file(id)).is_ok() {
                        let _ = std::fs::write(grid_stamp_file(id), stamp);
                        made += 1;
                    }
                    break;
                }
                // e.g. a broken file: try the next best art
                Err(e) => trace(&format!("Steam artwork {} couldn't be used: {e}", path.display())),
            }
        }
    }
    trace(&format!("Steam artwork: {with_art} of {} games have Steam artwork, {made} icons updated", targets.len()));
    if made > 0 {
        ICONS_CHANGED.store(true, Ordering::SeqCst);
    }
    match (with_art, made) {
        (0, _) => "Steam artwork: none found for your Steam games".into(),
        (n, 0) => format!("Steam artwork up to date ({n} game{})", if n == 1 { "" } else { "s" }),
        (n, m) => format!(
            "Steam artwork: {m} icon{} updated ({n} Steam game{})",
            if m == 1 { "" } else { "s" },
            if n == 1 { "" } else { "s" }
        ),
    }
}

/// Link Steam games to their app ids, then make icons from your Steam artwork (in the background).
pub fn grid_update_in_background(force: bool, done: impl FnOnce(String) + Send + 'static) {
    let _ = std::thread::Builder::new().name("SteamArt".into()).spawn(move || {
        let msg = std::panic::catch_unwind(|| {
            let installed = crate::scanner::steam_folders();
            let targets = art_targets(&installed);
            update_grid_icons(&targets, force)
        })
        .unwrap_or_default();
        done(msg);
    });
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).user_agent("FlashMonitors").build()
}

/// Give Steam games in settings.json their app id (matched by install folder), so their
/// Steam icon can be shown. Returns every Steam app id in the list.
pub fn link_games(installed: &[(String, u32)]) -> Vec<u32> {
    let by_folder: HashMap<String, u32> = installed.iter().map(|(f, id)| (paths::folder_prefix(f), *id)).collect();
    let mut s = settings::load();
    let mut changed = false;
    for g in s.games.iter_mut().filter(|g| g.steam_appid.is_none()) {
        let in_folder = |prefix: &String| -> bool {
            g.folder.as_deref().map(|f| paths::folder_prefix(f) == *prefix).unwrap_or(false)
                || paths::norm(&g.path).starts_with(prefix.as_str())
        };
        if let Some((_, id)) = by_folder.iter().find(|(prefix, _)| in_folder(prefix)) {
            g.steam_appid = Some(*id);
            changed = true;
        }
    }
    if changed {
        settings::save(&s);
    }
    s.games.iter().filter_map(|g| g.steam_appid).collect()
}

/// Ask Steam for the icon hashes of these apps.
fn icon_hashes(key: &str, appids: &[u32]) -> Result<HashMap<u32, String>, String> {
    let mut out = HashMap::new();
    for chunk in appids.chunks(BATCH) {
        let ids: Vec<Value> = chunk.iter().map(|id| json!({ "appid": id })).collect();
        let input = json!({
            "ids": ids,
            "context": { "language": "english", "country_code": "GB" },
            "data_request": { "include_assets": true }
        });
        let resp = agent().get(API).query("key", key).query("input_json", &input.to_string()).call();
        let body = match resp {
            Ok(r) => r.into_string().map_err(|e| e.to_string())?,
            Err(ureq::Error::Status(401 | 403, _)) => return Err("Steam rejected the API key".into()),
            Err(ureq::Error::Status(code, _)) => return Err(format!("Steam answered with error {code}")),
            Err(e) => return Err(format!("couldn't reach Steam ({e})")),
        };
        let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        for item in v["response"]["store_items"].as_array().into_iter().flatten() {
            let id = item["appid"].as_u64().map(|i| i as u32);
            let hash = item["assets"]["community_icon"].as_str();
            if let (Some(id), Some(hash)) = (id, hash) {
                if !hash.is_empty() {
                    out.insert(id, hash.to_string());
                }
            }
        }
    }
    Ok(out)
}

fn download_icon(appid: u32, hash: &str) -> Result<(), String> {
    let url = format!("{ICON_URL}/{appid}/{hash}.jpg");
    let resp = agent().get(&url).call().map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    resp.into_reader().take(5 * 1024 * 1024).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?.to_rgba8();
    let _ = std::fs::create_dir_all(CACHE_DIR);
    img.save(icon_file(appid)).map_err(|e| e.to_string())?;
    let _ = std::fs::write(hash_file(appid), hash);
    Ok(())
}

/// Link Steam games to their app ids and fetch any new or changed icons.
/// `installed` is (install folder, app id) for the Steam games on this PC.
/// Returns a short message for the window.
pub fn update(key: &str, installed: &[(String, u32)], extra_appids: &[u32], force: bool) -> String {
    if BUSY.swap(true, Ordering::SeqCst) {
        return String::new(); // already running
    }
    let result = (|| {
        let mut appids: BTreeSet<u32> = link_games(installed).into_iter().collect();
        appids.extend(extra_appids.iter().copied());
        if appids.is_empty() {
            return "Steam icons: no Steam games yet".to_string();
        }
        let list: Vec<u32> = appids.into_iter().collect();
        let hashes = match icon_hashes(key, &list) {
            Ok(h) => h,
            Err(e) => {
                trace(&format!("Steam icons: {e}"));
                return format!("Steam icons: {e}");
            }
        };
        let mut fetched = 0;
        let mut failed = 0;
        for (id, hash) in &hashes {
            let same = std::fs::read_to_string(hash_file(*id)).map(|h| h.trim() == hash).unwrap_or(false);
            if same && has_icon(*id) && !force {
                continue;
            }
            match download_icon(*id, hash) {
                Ok(()) => fetched += 1,
                Err(e) => {
                    failed += 1;
                    trace(&format!("Steam icon for app {id} failed: {e}"));
                }
            }
        }
        trace(&format!("Steam icons: {} games, {fetched} new, {failed} failed", hashes.len()));
        if fetched > 0 {
            ICONS_CHANGED.store(true, Ordering::SeqCst);
        }
        match (fetched, failed) {
            (0, 0) => format!("Steam icons up to date ({} games)", hashes.len()),
            (n, 0) => format!("Steam icons: {n} updated"),
            (n, f) => format!("Steam icons: {n} updated, {f} couldn't be downloaded"),
        }
    })();
    BUSY.store(false, Ordering::SeqCst);
    result
}

/// Fetch icons in the background (after the key is saved). `done` gets the message.
pub fn update_in_background(key: String, force: bool, done: impl FnOnce(String) + Send + 'static) {
    let _ = std::thread::Builder::new().name("SteamIcons".into()).spawn(move || {
        let installed = crate::scanner::steam_folders();
        let msg = std::panic::catch_unwind(|| update(&key, &installed, &[], force)).unwrap_or_default();
        done(msg);
    });
}

/// Refresh: redo every Steam game's icon now – from your Steam artwork (if switched on) and
/// from Steam (if there's a key) – even if nothing seems to have changed.
pub fn refresh_all_in_background(art: bool, key: Option<String>, done: impl FnOnce(String) + Send + 'static) {
    let _ = std::thread::Builder::new().name("SteamRefresh".into()).spawn(move || {
        let msg = std::panic::catch_unwind(|| {
            let installed = crate::scanner::steam_folders();
            let mut parts = Vec::new();
            if art {
                parts.push(update_grid_icons(&art_targets(&installed), true));
            } else {
                link_games(&installed);
            }
            if let Some(k) = &key {
                parts.push(update(k, &installed, &[], true));
            }
            ICONS_CHANGED.store(true, Ordering::SeqCst); // reload everything in the window
            if parts.is_empty() {
                "Turn on “Use my Steam artwork” or add an API key first".to_string()
            } else {
                parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
            }
        })
        .unwrap_or_default();
        done(msg);
    });
}
