//! Path helpers that behave the same on every OS: component-wise compares
//! (case-insensitive where the file system usually is), short display paths
//! and stable ids.

use std::path::{Component, Path, PathBuf, Prefix};

/// True where file names are usually case-insensitive (Windows, macOS).
const FOLD_CASE: bool = cfg!(any(windows, target_os = "macos"));

fn fold(s: &str) -> String {
    if FOLD_CASE { s.to_lowercase() } else { s.to_string() }
}

/// Normalized components of an absolute, plain path, folded for comparing.
/// On Windows the first part is the drive (`"c:"`). Returns `None` for
/// relative paths, paths with `..`, network shares and device paths.
pub fn key_parts(p: &Path) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut has_root = false;
    let mut has_drive = false;
    for c in p.components() {
        match c {
            Component::Prefix(pre) => match pre.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
                    has_drive = true;
                    out.push(format!("{}:", (d as char).to_ascii_lowercase()));
                }
                _ => return None,
            },
            Component::RootDir => has_root = true,
            Component::Normal(s) => out.push(fold(&s.to_string_lossy())),
            Component::CurDir => {}
            Component::ParentDir => return None,
        }
    }
    if !has_root || (cfg!(windows) && !has_drive) {
        return None;
    }
    Some(out)
}

/// Components below the drive or root: `C:\a\b` and `/a/b` both give `[a, b]`.
pub fn body_parts(p: &Path) -> Option<Vec<String>> {
    let mut parts = key_parts(p)?;
    if cfg!(windows) {
        parts.remove(0);
    }
    Some(parts)
}

/// Is `child` equal to `ancestor` or somewhere below it? Component-wise.
pub fn same_or_inside(child: &Path, ancestor: &Path) -> bool {
    match (key_parts(child), key_parts(ancestor)) {
        (Some(c), Some(a)) => a.len() <= c.len() && a.iter().zip(&c).all(|(x, y)| x == y),
        _ => false,
    }
}

/// Is `a` the same path as `b`? Component-wise.
pub fn same_path(a: &Path, b: &Path) -> bool {
    match (key_parts(a), key_parts(b)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// Removes the `\\?\` prefix Windows APIs sometimes return.
pub fn plain(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// Short path for people: the home folder becomes `~`.
pub fn display_path(p: &Path, home: &Path) -> String {
    let p = plain(p);
    if let Ok(rest) = p.strip_prefix(home) {
        if rest.as_os_str().is_empty() {
            return "~".into();
        }
        return format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display());
    }
    // Case-insensitive fallback for Windows and macOS.
    if let (Some(pp), Some(hp)) = (key_parts(&p), key_parts(home)) {
        if hp.len() <= pp.len() && hp.iter().zip(&pp).all(|(a, b)| a == b) {
            let rest: PathBuf = p.components().skip(home.components().count()).collect();
            if rest.as_os_str().is_empty() {
                return "~".into();
            }
            return format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display());
        }
    }
    p.display().to_string()
}

/// Last component as a string ("" if none).
pub fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// FNV-1a, 64 bit. Stable across runs and platforms.
pub fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Stable id: a category prefix plus 12 hex digits of a hash of `key`.
pub fn make_id(prefix: &str, key: &str) -> String {
    format!("{prefix}-{:012x}", fnv1a(key) & 0xffff_ffff_ffff)
}

/// The current user's home folder.
pub fn real_home() -> Option<PathBuf> {
    #[allow(deprecated)]
    std::env::home_dir().filter(|h| h.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_parts() {
        assert_eq!(key_parts(Path::new(r"C:\Users\Test")), Some(vec!["c:".into(), "users".into(), "test".into()]));
        assert_eq!(key_parts(Path::new(r"\\?\D:\x")), Some(vec!["d:".into(), "x".into()]));
        assert_eq!(key_parts(Path::new(r"\server\share\x")), None);
        assert_eq!(key_parts(Path::new(r"C:\a\..\b")), None);
        assert_eq!(key_parts(Path::new(r"a\b")), None);
        assert_eq!(key_parts(Path::new(r"\a\b")), None);
        assert!(same_or_inside(Path::new(r"d:\proj\NODE_MODULES\x"), Path::new(r"D:\Proj\node_modules")));
        assert!(!same_or_inside(Path::new(r"D:\projx"), Path::new(r"D:\proj")));
        assert_eq!(display_path(Path::new(r"C:\Users\Test\p\node_modules"), Path::new(r"C:\Users\Test")), r"~\p\node_modules");
        assert_eq!(display_path(Path::new(r"c:\users\test\p"), Path::new(r"C:\Users\Test")), r"~\p");
    }

    #[cfg(unix)]
    #[test]
    fn unix_parts() {
        assert_eq!(key_parts(Path::new("/home/t")), Some(vec!["home".into(), "t".into()]));
        assert_eq!(key_parts(Path::new("/a/../b")), None);
        assert_eq!(key_parts(Path::new("a/b")), None);
        assert!(same_or_inside(Path::new("/p/node_modules/x"), Path::new("/p/node_modules")));
        assert!(!same_or_inside(Path::new("/projx"), Path::new("/proj")));
        assert_eq!(display_path(Path::new("/home/t/p/node_modules"), Path::new("/home/t")), "~/p/node_modules");
    }

    #[test]
    fn ids_are_stable() {
        assert_eq!(make_id("pkg", "a"), make_id("pkg", "a"));
        assert_ne!(make_id("pkg", "a"), make_id("pkg", "b"));
        assert_eq!(make_id("pkg", "a").len(), 16);
        assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325);
    }
}
