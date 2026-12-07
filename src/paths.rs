//! Windows path comparisons that behave exactly like Python's os.path.normcase/normpath, so
//! values saved by the earlier GameMonitor (Python) (hidden games, icon cache names) still match.

/// ntpath.normpath: forward slashes to backslashes, collapse "\\", "." and "..".
pub fn normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let p = path.replace('/', "\\");
    // split off a drive ("C:") or UNC ("\\server\share") prefix
    let (prefix, rest) = if let Some(stripped) = p.strip_prefix("\\\\") {
        let mut parts = stripped.splitn(3, '\\');
        let server = parts.next().unwrap_or("");
        let share = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("");
        (format!("\\\\{server}\\{share}"), format!("\\{rest}"))
    } else if p.len() >= 2 && p.as_bytes()[1] == b':' {
        (p[..2].to_string(), p[2..].to_string())
    } else {
        (String::new(), p.clone())
    };
    let absolute = rest.starts_with('\\');
    let mut out: Vec<&str> = Vec::new();
    for comp in rest.split('\\') {
        match comp {
            "" | "." => {}
            ".." => {
                if matches!(out.last(), Some(&last) if last != "..") {
                    out.pop();
                } else if !absolute {
                    out.push("..");
                }
            }
            c => out.push(c),
        }
    }
    let mut s = prefix;
    if absolute {
        s.push('\\');
    }
    s.push_str(&out.join("\\"));
    if s.is_empty() {
        ".".into()
    } else {
        s
    }
}

/// ntpath.normcase: lower case, backslashes.
pub fn normcase(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

/// normcase(normpath(path)).
pub fn norm(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    normcase(&normpath(path))
}

/// Normalised folder path ending in a separator, for "is this exe inside the game folder".
pub fn folder_prefix(folder: &str) -> String {
    let mut n = norm(folder);
    if !n.ends_with('\\') {
        n.push('\\');
    }
    n
}

/// "C:\Games\x.exe" -> "x.exe"
pub fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

/// "C:\Games\x.exe" -> "x"
pub fn exe_stem(path: &str) -> String {
    let name = file_name(path);
    match name.rfind('.') {
        Some(i) if i > 0 => name[..i].to_string(),
        _ => name,
    }
}

/// "C:\Games\x.exe" -> "C:\Games"
pub fn parent(path: &str) -> String {
    std::path::Path::new(path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalises_like_python() {
        assert_eq!(normpath("C:/Games//Steam/./common/../common/X"), "C:\\Games\\Steam\\common\\X");
        assert_eq!(
            folder_prefix("D:\\SteamLibrary\\steamapps\\common\\Cyberpunk 2077"),
            "d:\\steamlibrary\\steamapps\\common\\cyberpunk 2077\\"
        );
        assert_eq!(folder_prefix("C:\\"), "c:\\");
        assert_eq!(normpath("\\\\nas\\games\\a\\..\\b"), "\\\\nas\\games\\b");
        assert_eq!(exe_stem("C:\\x\\Game.Win64.exe"), "Game.Win64");
    }
}
