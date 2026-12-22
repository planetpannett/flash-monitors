//! Back up and restore: settings.json and the icon cache in one .zip file.
//!
//! Both live in the data folder (the current directory), so the zip holds "settings.json"
//! and "icon-cache/<file>". A restore checks the whole zip first and only then replaces
//! anything; the other Flash Monitors process picks up the new settings.json by itself.
use crate::log::trace;
use crate::settings::{self, Settings};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const ICON_DIR: &str = "icon-cache";
/// Anything bigger than this in a backup is not ours.
const MAX_FILE: u64 = 64 * 1024 * 1024;

/// What a backup holds (checked, ready to restore).
pub struct Contents {
    pub settings: Settings,
    pub icons: Vec<(String, Vec<u8>)>,
}

/// File name offered in the Save dialog.
pub fn default_name() -> String {
    format!("FlashMonitors-backup-{}.zip", crate::log::today())
}

/// Write settings.json and every icon into `dest`. Returns the number of games saved.
pub fn create(dest: &Path) -> Result<usize, String> {
    let settings_bytes = std::fs::read(settings::FILE).map_err(|e| format!("couldn't read settings.json ({e})"))?;
    let s = settings::load();

    let tmp = dest.with_extension("zip.part");
    let result = (|| -> Result<(), String> {
        let file = File::create(&tmp).map_err(|e| format!("couldn't create the file ({e})"))?;
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let err = |e: zip::result::ZipError| e.to_string();

        zip.start_file("settings.json", opts).map_err(err)?;
        zip.write_all(&settings_bytes).map_err(|e| e.to_string())?;

        if let Ok(rd) = std::fs::read_dir(ICON_DIR) {
            let mut names: Vec<String> = rd
                .flatten()
                .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| safe_name(n))
                .collect();
            names.sort();
            for name in names {
                let Ok(bytes) = std::fs::read(Path::new(ICON_DIR).join(&name)) else { continue };
                zip.start_file(format!("{ICON_DIR}/{name}"), opts).map_err(err)?;
                zip.write_all(&bytes).map_err(|e| e.to_string())?;
            }
        }
        zip.finish().map_err(err)?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    let _ = std::fs::remove_file(dest);
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("couldn't save the file ({e})")
    })?;
    trace(&format!("backup saved: {}", dest.display()));
    Ok(s.games.len())
}

/// Read and check a backup without changing anything.
pub fn read(src: &Path) -> Result<Contents, String> {
    let file = File::open(src).map_err(|e| format!("couldn't open the file ({e})"))?;
    let mut zip =
        ZipArchive::new(file).map_err(|_| "this isn't a Flash Monitors backup (not a .zip file)".to_string())?;
    let mut settings_json: Option<Vec<u8>> = None;
    let mut icons = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() {
            continue;
        }
        if f.size() > MAX_FILE {
            return Err("the backup contains a file that is far too big".into());
        }
        let name = f.name().map_err(|e| format!("the backup is damaged ({e})"))?.replace('\\', "/");
        let mut bytes = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut bytes).map_err(|e| format!("the backup is damaged ({e})"))?;
        if name == "settings.json" {
            settings_json = Some(bytes);
        } else if let Some(icon) = name.strip_prefix("icon-cache/") {
            if safe_name(icon) {
                icons.push((icon.to_string(), bytes));
            }
        }
    }
    let bytes = settings_json.ok_or("this isn't a Flash Monitors backup (no settings.json inside)")?;
    let text = String::from_utf8_lossy(&bytes);
    let settings: Settings = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("the settings in the backup can't be read ({e})"))?;
    Ok(Contents { settings, icons })
}

/// Replace the current settings and icons with a checked backup.
pub fn restore(c: &Contents) -> Result<(), String> {
    std::fs::create_dir_all(ICON_DIR).map_err(|e| format!("couldn't create the icon folder ({e})"))?;
    for (name, bytes) in &c.icons {
        let path = Path::new(ICON_DIR).join(name);
        if let Err(e) = std::fs::write(&path, bytes) {
            trace(&format!("restore: couldn't write {} ({e})", path.display()));
        }
    }
    settings::save(&c.settings);
    trace(&format!("backup restored: {} game(s), {} icon(s)", c.settings.games.len(), c.icons.len()));
    Ok(())
}

/// A plain file name: no folders, no "..", nothing Windows won't allow.
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 200
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(|c| c.is_control())
}

#[cfg(test)]
mod tests {
    use super::safe_name;
    #[test]
    fn only_plain_names() {
        assert!(safe_name("steam-1091500.png"));
        assert!(!safe_name("../settings.json"));
        assert!(!safe_name("a\\b.png"));
        assert!(!safe_name(".."));
    }
}
