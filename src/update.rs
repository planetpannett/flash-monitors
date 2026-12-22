//! Check for updates: asks GitHub for the latest Flash Monitors release, and if it's newer,
//! downloads its setup and runs it quietly. The setup closes Flash Monitors, installs the new
//! version over the old one (settings kept) and starts it again.
use crate::log::trace;
use sha2::Digest;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/planetpannett/flash-monitors/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/planetpannett/flash-monitors/releases";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub page: String,
    pub setup_url: String,
    pub setup_name: String,
    pub size: u64,
    /// SHA-256 GitHub lists for the setup (lower-case hex)
    pub sha256: String,
}

#[derive(Clone, Debug)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    /// bytes downloaded, total (0 if unknown)
    Downloading(u64, u64),
    Installing,
    Failed(String),
}

/// "v1.2.3" / "1.2" -> [1, 2, 3]
fn parts(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches(['v', 'V'])
        .split(['.', '-', '+'])
        .take(3)
        .map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0))
        .collect()
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    let (mut a, mut b) = (parts(candidate), parts(current));
    a.resize(3, 0);
    b.resize(3, 0);
    a > b
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .user_agent(&format!("FlashMonitors/{VERSION}"))
        .build()
}

/// Ask GitHub for the latest release. Ok(None) = already up to date.
pub fn check() -> Result<Option<Release>, String> {
    let resp = agent().get(LATEST).set("Accept", "application/vnd.github+json").call().map_err(|e| match e {
        ureq::Error::Status(404, _) => "no releases found on GitHub yet".to_string(),
        ureq::Error::Status(403, _) => "GitHub is busy right now – try again in a few minutes".to_string(),
        ureq::Error::Status(code, _) => format!("GitHub answered {code}"),
        ureq::Error::Transport(_) => "couldn't reach GitHub – are you online?".to_string(),
    })?;
    let body = resp.into_string().map_err(|e| format!("unexpected answer from GitHub ({e})"))?;
    let v: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("unexpected answer from GitHub ({e})"))?;
    let tag = v.get("tag_name").and_then(|t| t.as_str()).unwrap_or("").to_string();
    if tag.is_empty() {
        return Err("the latest release has no version".into());
    }
    if !is_newer(&tag, VERSION) {
        return Ok(None);
    }
    let page = v.get("html_url").and_then(|t| t.as_str()).unwrap_or(RELEASES_PAGE).to_string();
    let asset = v.get("assets").and_then(|a| a.as_array()).and_then(|list| {
        list.iter().find(|a| {
            let n = a.get("name").and_then(|n| n.as_str()).unwrap_or("").to_lowercase();
            n.starts_with("flashmonitors-setup") && n.ends_with(".exe")
        })
    });
    let Some(asset) = asset else {
        return Err(format!("version {} is out, but its setup isn't attached yet", tag.trim_start_matches('v')));
    };
    Ok(Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        page,
        setup_url: asset.get("browser_download_url").and_then(|u| u.as_str()).unwrap_or("").to_string(),
        setup_name: asset.get("name").and_then(|n| n.as_str()).unwrap_or("FlashMonitors-Setup.exe").to_string(),
        size: asset.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
        sha256: checksum(asset.get("digest").and_then(|d| d.as_str()).unwrap_or("")),
    }))
}

/// "sha256:AB12…" as GitHub lists it -> "ab12…"; empty if it isn't one.
fn checksum(digest: &str) -> String {
    digest
        .strip_prefix("sha256:")
        .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Download the setup to %TEMP%, reporting progress.
fn download(rel: &Release, state: &Arc<Mutex<State>>, repaint: &dyn Fn()) -> Result<PathBuf, String> {
    if rel.setup_url.is_empty() {
        return Err("the release has no download link".into());
    }
    if rel.sha256.is_empty() {
        return Err("GitHub hasn't listed a checksum for this download yet – try again later".into());
    }
    let resp = agent()
        .get(&rel.setup_url)
        .timeout(Duration::from_secs(600))
        .call()
        .map_err(|e| format!("download failed ({e})"))?;
    let total = resp.header("Content-Length").and_then(|l| l.parse().ok()).unwrap_or(rel.size);
    let path = std::env::temp_dir().join(&rel.setup_name);
    let mut file = std::fs::File::create(&path).map_err(|e| format!("couldn't save the download ({e})"))?;
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 64 * 1024];
    let mut got: u64 = 0;
    let mut hash = sha2::Sha256::new();
    let mut last_report = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("download interrupted ({e})"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| format!("couldn't save the download ({e})"))?;
        hash.update(&buf[..n]);
        got += n as u64;
        if got - last_report >= 256 * 1024 {
            last_report = got;
            if let Ok(mut s) = state.lock() {
                *s = State::Downloading(got, total);
            }
            repaint();
        }
    }
    file.flush().map_err(|e| e.to_string())?;
    drop(file);
    if total > 0 && got != total {
        let _ = std::fs::remove_file(&path);
        return Err("the download was incomplete – try again".into());
    }
    // exactly the file that was released, not a damaged or swapped one
    let sum: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if sum != rel.sha256 {
        let _ = std::fs::remove_file(&path);
        return Err("the download doesn't match the released file, so it was thrown away – try again".into());
    }
    // a real Windows program starts with "MZ"
    let mut head = [0u8; 2];
    let ok = std::fs::File::open(&path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == b"MZ";
    if !ok {
        let _ = std::fs::remove_file(&path);
        return Err("the download isn't a program – try again later".into());
    }
    Ok(path)
}

/// Check GitHub in the background.
pub fn check_in_background(state: Arc<Mutex<State>>, repaint: impl Fn() + Send + 'static) {
    if let Ok(mut s) = state.lock() {
        *s = State::Checking;
    }
    let _ = std::thread::Builder::new().name("Update".into()).spawn(move || {
        let result = check();
        let new = match result {
            Ok(None) => State::UpToDate,
            Ok(Some(rel)) => {
                trace(&format!("update: version {} is available", rel.version));
                State::Available(rel)
            }
            Err(e) => {
                trace(&format!("update check: {e}"));
                State::Failed(e)
            }
        };
        if let Ok(mut s) = state.lock() {
            *s = new;
        }
        repaint();
    });
}

/// Download the release's setup and run it quietly; it closes this app, installs the update and
/// starts Flash Monitors again.
pub fn install_in_background(rel: Release, state: Arc<Mutex<State>>, repaint: impl Fn() + Send + 'static) {
    if let Ok(mut s) = state.lock() {
        *s = State::Downloading(0, rel.size);
    }
    let _ = std::thread::Builder::new().name("Update".into()).spawn(move || {
        let result = download(&rel, &state, &repaint).and_then(|setup| {
            trace(&format!("update: installing {}", rel.version));
            if let Ok(mut s) = state.lock() {
                *s = State::Installing;
            }
            repaint();
            std::process::Command::new(&setup)
                .args(["--silent", "--launch"])
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("couldn't start the setup ({e})"))
        });
        if let Err(e) = result {
            trace(&format!("update: {e}"));
            if let Ok(mut s) = state.lock() {
                *s = State::Failed(e);
            }
            repaint();
        }
        // on success the setup closes this window itself
    });
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn checksums() {
        let h = "AB".repeat(32);
        assert_eq!(super::checksum(&format!("sha256:{h}")), h.to_lowercase());
        assert_eq!(super::checksum("sha256:12"), "");
        assert_eq!(super::checksum(&format!("md5:{h}")), "");
        assert_eq!(super::checksum(""), "");
    }

    #[test]
    fn versions() {
        assert!(is_newer("v1.0.1", "1.0.0"));
        assert!(is_newer("1.1", "1.0.9"));
        assert!(is_newer("v2.0.0", "1.9.9"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.0", "1.0.0"));
    }
}
