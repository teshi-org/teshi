//! Path helpers that keep filesystem, display, and logical matching separate.
//!
//! Callers must pick the API that matches the job:
//!
//! - **Filesystem** — keep [`Path`] / [`PathBuf`] and native separators. Use
//!   [`simplify_fs_path`] and [`strip_under_root`] so Windows verbatim prefixes
//!   can be compared without rewriting `\\?\` into `//?/`, which Rust parses as
//!   UNC.
//! - **Display** — [`display_path`] and [`display_relative`] produce
//!   `/`-separated text from path *components* after simplifying prefixes.
//! - **Matching** — [`logical_relative`], [`recorded_relative`], [`paths_match`],
//!   and [`path_ends_with`] compare by components (ASCII-case-insensitive on
//!   Windows) and never feed a slash-swapped string back into [`Path`].

use std::path::{Component, Path, PathBuf};

#[cfg(windows)]
use std::ffi::OsStr;

/// Drops a Windows verbatim `\\?\` prefix for ordinary drive paths.
///
/// UNC verbatim paths are converted to a regular UNC path. Other paths are
/// returned unchanged. This does not rewrite separators and does not create
/// a `//?/` path.
#[must_use]
pub fn simplify_fs_path(path: &Path) -> PathBuf {
    dunce::simplified(path).to_path_buf()
}

/// Relative path of `path` under `root`, preserving native path semantics.
///
/// Tries a simplified [`Path::strip_prefix`], then a Windows ASCII-case-insensitive
/// component prefix, then canonicalization when both sides exist.
///
/// Returns `None` when `path` is not under `root`.
#[must_use]
pub fn strip_under_root(root: &Path, path: &Path) -> Option<PathBuf> {
    let root = simplify_fs_path(root);
    let simplified = simplify_fs_path(path);
    if let Some(relative) = strip_simplified(&root, &simplified) {
        return Some(relative);
    }
    // A project-relative input such as `features/a.feature` is joined onto root.
    // Do this after the direct strip so `proj` / `proj/features/a.feature` still
    // matches without becoming `proj/proj/features/a.feature`.
    if !path.is_absolute() {
        let joined = simplify_fs_path(&root.join(path));
        if let Some(relative) = strip_simplified(&root, &joined) {
            return Some(relative);
        }
        if let (Ok(root), Ok(joined)) = (dunce::canonicalize(&root), dunce::canonicalize(&joined)) {
            return joined.strip_prefix(root).ok().map(Path::to_path_buf);
        }
    }
    let root = dunce::canonicalize(&root).ok()?;
    let path = dunce::canonicalize(&simplified).ok()?;
    path.strip_prefix(root).ok().map(Path::to_path_buf)
}

fn strip_simplified(root: &Path, path: &Path) -> Option<PathBuf> {
    path.strip_prefix(root)
        .ok()
        .map(Path::to_path_buf)
        .or_else(|| strip_prefix_ignore_ascii_case(path, root))
}

/// `/`-separated display text for a filesystem path.
///
/// Verbatim prefixes are simplified first. Remaining backslashes (for example
/// a Windows path stored as a Unix `Path` component) are then shown as `/`.
/// The result is for UI only; do not parse it back as a filesystem path.
#[must_use]
pub fn display_path(path: &Path) -> String {
    join_display_components(&simplify_fs_path(path))
}

/// Project-relative display path, or [`display_path`] when `path` is outside `root`.
#[must_use]
pub fn display_relative(root: &Path, path: &Path) -> String {
    logical_relative(root, path).unwrap_or_else(|| display_path(path))
}

/// `/`-separated relative path used to match Features and run events.
///
/// Returns `None` when `path` is not under `root`.
#[must_use]
pub fn logical_relative(root: &Path, path: &Path) -> Option<String> {
    let relative = strip_under_root(root, path)?;
    Some(join_display_components(&relative))
}

/// Project-relative matching key for a path *string* recorded by a runner.
///
/// Run JSON may mix `/` and `\`, carry a `\\?\` prefix, or (from older Teshi)
/// a slash-swapped `//?/` prefix. Those are recovered as text. The result is a
/// matching key, not a filesystem path.
#[must_use]
pub fn recorded_relative(root: &Path, recorded: &str) -> String {
    let recorded = logical_key(recorded);
    let root = logical_key(&root.to_string_lossy());
    let root = root.trim_end_matches('/');
    if root.is_empty() {
        return recorded;
    }
    let same_prefix = recorded
        .get(..root.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(root));
    if same_prefix && recorded.len() == root.len() {
        return String::new();
    }
    if same_prefix && recorded.as_bytes().get(root.len()) == Some(&b'/') {
        return recorded[root.len() + 1..].to_string();
    }
    recorded
}

/// True when two filesystem paths name the same location for matching.
///
/// On Windows, comparison is ASCII-case-insensitive after simplifying
/// verbatim prefixes. `.` / `..` are not collapsed unless both paths exist
/// and can be canonicalized.
#[must_use]
pub fn paths_match(left: &Path, right: &Path) -> bool {
    let left = simplify_fs_path(left);
    let right = simplify_fs_path(right);
    if component_paths_equal(&left, &right) {
        return true;
    }
    match (dunce::canonicalize(&left), dunce::canonicalize(&right)) {
        (Ok(left), Ok(right)) => component_paths_equal(&left, &right),
        _ => false,
    }
}

/// True when `path` ends with `suffix` on a path-component boundary.
///
/// `admin-login.feature` does not end with `login.feature`. Empty suffixes
/// never match.
#[must_use]
pub fn path_ends_with(path: &Path, suffix: &Path) -> bool {
    logical_key_ends_with(
        &join_display_components(path),
        &join_display_components(suffix),
    )
}

/// Matching key for a recorded or display path string.
///
/// Verbatim prefixes are stripped as text *before* separators are unified, so
/// `\\?\C:\foo` does not become the UNC-shaped `//?/C:/foo`.
#[must_use]
pub fn logical_key(path: &str) -> String {
    simplify_recorded(path).replace('\\', "/")
}

/// True when two matching keys name the same relative path.
#[must_use]
pub fn logical_keys_match(left: &str, right: &str) -> bool {
    let left = logical_key(left);
    let right = logical_key(right);
    if cfg!(windows) {
        left.eq_ignore_ascii_case(&right)
    } else {
        left == right
    }
}

/// True when `path` ends with `suffix` on a `/`-separated component boundary.
#[must_use]
pub fn logical_key_ends_with(path: &str, suffix: &str) -> bool {
    let path = logical_key(path);
    let suffix = logical_key(suffix);
    if suffix.is_empty() {
        return false;
    }
    if cfg!(windows) {
        if path.eq_ignore_ascii_case(&suffix) {
            return true;
        }
        path.to_ascii_lowercase()
            .ends_with(&format!("/{}", suffix.to_ascii_lowercase()))
    } else {
        path == suffix || path.ends_with(&format!("/{suffix}"))
    }
}

/// Splits a display or stored path on `/` or `\`, dropping empty and `.` segments.
///
/// Use this for tree rows built from already-string paths. Do not use it to
/// construct filesystem paths.
#[must_use]
pub fn split_display_segments(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .collect()
}

/// Parses a `file:` URL into a filesystem path.
///
/// Percent-decoding runs before drive-letter and UNC detection so
/// `file:///C%3A/x.png` is a Windows drive path, not a rooted `/C:/x.png`.
/// `file://server/share/x.png` becomes a UNC path on Windows.
///
/// Returns `None` when `url` is not a `file:` URL or percent-decoding fails.
#[must_use]
pub fn parse_file_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file:")?;
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let decoded = percent_decode(rest)?;
    Some(file_url_path(&decoded))
}

/// True when a Markdown image target should be fetched as a remote resource.
///
/// Local `file:` URLs are not remote; they are parsed by [`parse_file_url`].
#[must_use]
pub fn is_remote_image_target(target: &str) -> bool {
    if target.starts_with("file:") {
        return false;
    }
    target.contains("://") || target.starts_with("data:")
}

fn simplify_recorded(recorded: &str) -> String {
    let recorded = recorded.trim();
    if let Some(rest) = recorded.strip_prefix(r"\\?\") {
        return simplify_verbatim_rest(rest, '\\');
    }
    // Older Teshi slash-swapped verbatim prefixes into `//?/C:/...`.
    if let Some(rest) = recorded.strip_prefix("//?/") {
        return simplify_verbatim_rest(rest, '/');
    }
    recorded.to_string()
}

fn simplify_verbatim_rest(rest: &str, sep: char) -> String {
    let unc = format!("UNC{sep}");
    if let Some(unc_path) = rest.strip_prefix(&unc) {
        return format!(r"\\{unc_path}");
    }
    rest.to_string()
}

fn join_display_components(path: &Path) -> String {
    let mut out = String::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => {
                out.push_str(&prefix.as_os_str().to_string_lossy());
            }
            Component::RootDir => {
                if !out.ends_with('/') {
                    out.push('/');
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.is_empty() && !out.ends_with('/') {
                    out.push('/');
                }
                out.push_str("..");
            }
            Component::Normal(part) => {
                if !out.is_empty() && !out.ends_with('/') {
                    out.push('/');
                }
                out.push_str(&part.to_string_lossy());
            }
        }
    }
    out.replace('\\', "/")
}

fn strip_prefix_ignore_ascii_case(path: &Path, root: &Path) -> Option<PathBuf> {
    let mut path_components = path.components();
    for root_component in root.components() {
        let path_component = path_components.next()?;
        if !components_equal(path_component, root_component) {
            return None;
        }
    }
    Some(path_components.collect())
}

fn component_paths_equal(left: &Path, right: &Path) -> bool {
    let mut right_components = right.components();
    for left_component in left.components() {
        let Some(right_component) = right_components.next() else {
            return false;
        };
        if !components_equal(left_component, right_component) {
            return false;
        }
    }
    right_components.next().is_none()
}

fn components_equal(left: Component<'_>, right: Component<'_>) -> bool {
    #[cfg(windows)]
    {
        os_eq_ignore_ascii_case(
            component_os(left).as_os_str(),
            component_os(right).as_os_str(),
        )
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

#[cfg(windows)]
fn component_os(component: Component<'_>) -> std::ffi::OsString {
    match component {
        Component::Prefix(prefix) => prefix.as_os_str().to_os_string(),
        Component::RootDir => std::ffi::OsStr::new(r"\").to_os_string(),
        Component::CurDir => std::ffi::OsStr::new(".").to_os_string(),
        Component::ParentDir => std::ffi::OsStr::new("..").to_os_string(),
        Component::Normal(part) => part.to_os_string(),
    }
}

#[cfg(windows)]
fn os_eq_ignore_ascii_case(left: &OsStr, right: &OsStr) -> bool {
    left.to_string_lossy()
        .eq_ignore_ascii_case(&right.to_string_lossy())
}

fn file_url_path(decoded: &str) -> PathBuf {
    #[cfg(windows)]
    {
        windows_file_url_path(decoded)
    }
    #[cfg(not(windows))]
    {
        unix_file_url_path(decoded)
    }
}

#[cfg(windows)]
fn windows_file_url_path(decoded: &str) -> PathBuf {
    let decoded = decoded
        .strip_prefix("localhost/")
        .or_else(|| decoded.strip_prefix("localhost\\"))
        .or_else(|| decoded.strip_prefix("localhost"))
        .unwrap_or(decoded);
    let without_root = decoded
        .strip_prefix('/')
        .or_else(|| decoded.strip_prefix('\\'))
        .unwrap_or(decoded);
    if is_windows_drive(without_root) {
        return PathBuf::from(without_root);
    }
    if let Some(unc) = decoded
        .strip_prefix("//")
        .or_else(|| decoded.strip_prefix(r"\\"))
    {
        return PathBuf::from(format!(r"\\{}", unc.replace('/', "\\")));
    }
    if !decoded.starts_with('/') && !decoded.starts_with('\\') && decoded.contains(['/', '\\']) {
        return PathBuf::from(format!(r"\\{}", decoded.replace('/', "\\")));
    }
    PathBuf::from(decoded)
}

#[cfg(windows)]
fn is_windows_drive(path: &str) -> bool {
    let mut chars = path.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic()
    )
}

#[cfg(not(windows))]
fn unix_file_url_path(decoded: &str) -> PathBuf {
    let decoded = decoded.strip_prefix("localhost").unwrap_or(decoded);
    if decoded.starts_with('/') {
        PathBuf::from(decoded)
    } else {
        PathBuf::from(format!("/{decoded}"))
    }
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = std::str::from_utf8(bytes.get(index + 1..index + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_relative_keeps_mixed_separators_on_one_key() {
        let root = Path::new(r"D:\Dev\teshi\fixture");
        assert_eq!(
            recorded_relative(root, r"D:\Dev\teshi\fixture\demo.feature"),
            "demo.feature"
        );
        assert_eq!(
            recorded_relative(root, "D:/Dev/teshi/fixture/demo.feature"),
            "demo.feature"
        );
        assert_eq!(
            recorded_relative(root, r"\\?\D:\Dev\teshi\fixture\demo.feature"),
            "demo.feature"
        );
        assert_eq!(
            recorded_relative(root, "//?/D:/Dev/teshi/fixture/demo.feature"),
            "demo.feature"
        );
        assert_eq!(
            recorded_relative(root, r"D:\Dev\other\demo.feature"),
            "D:/Dev/other/demo.feature"
        );
    }

    #[test]
    fn logical_key_does_not_turn_verbatim_into_unc_shaped_text() {
        assert_eq!(logical_key(r"\\?\C:\repo\a.feature"), "C:/repo/a.feature");
        assert_eq!(logical_key("//?/C:/repo/a.feature"), "C:/repo/a.feature");
        assert_eq!(
            logical_key(r"\\?\UNC\server\share\a.feature"),
            "//server/share/a.feature"
        );
    }

    #[test]
    fn suffix_match_requires_a_component_boundary() {
        assert!(logical_key_ends_with(
            "features/login.feature",
            "login.feature"
        ));
        assert!(!logical_key_ends_with(
            "features/admin-login.feature",
            "login.feature"
        ));
        assert!(!logical_key_ends_with(
            "features/login.feature",
            "tures/login.feature"
        ));
        assert!(logical_key_ends_with(
            r"features\login.feature",
            "features/login.feature"
        ));
    }

    #[test]
    fn split_display_segments_accepts_both_separators() {
        assert_eq!(
            split_display_segments(r"auth\login.md"),
            vec!["auth", "login.md"]
        );
        assert_eq!(
            split_display_segments("auth/login.md"),
            vec!["auth", "login.md"]
        );
    }

    #[test]
    fn parse_file_url_decodes_drive_letters_before_path_shape() {
        let path = parse_file_url("file:///C%3A/Users/x.png").expect("file url");
        #[cfg(windows)]
        {
            assert_eq!(path, PathBuf::from(r"C:\Users\x.png"));
        }
        #[cfg(not(windows))]
        {
            assert_eq!(path, PathBuf::from("/C:/Users/x.png"));
        }
    }

    #[test]
    fn parse_file_url_preserves_unc_authority() {
        let path = parse_file_url("file://server/share/x.png").expect("unc");
        #[cfg(windows)]
        {
            assert_eq!(path, PathBuf::from(r"\\server\share\x.png"));
        }
        #[cfg(not(windows))]
        {
            assert_eq!(path, PathBuf::from("/server/share/x.png"));
        }
    }

    #[test]
    fn file_targets_are_not_remote() {
        assert!(!is_remote_image_target("file:///C:/x.png"));
        assert!(is_remote_image_target("https://example.test/x.png"));
        assert!(is_remote_image_target("data:image/png;base64,AA"));
    }

    #[cfg(windows)]
    #[test]
    fn strip_under_root_simplifies_verbatim_and_ignores_directory_case() {
        let root = Path::new(r"C:\repo");
        assert_eq!(
            strip_under_root(root, Path::new(r"C:\repo\a.feature"))
                .map(|path| join_display_components(&path)),
            Some("a.feature".into())
        );
        assert_eq!(
            strip_under_root(root, Path::new(r"\\?\C:\repo\a.feature"))
                .map(|path| join_display_components(&path)),
            Some("a.feature".into())
        );
        assert_eq!(
            strip_under_root(root, Path::new(r"C:\Repo\a.feature"))
                .map(|path| join_display_components(&path)),
            Some("a.feature".into())
        );
        assert!(strip_under_root(root, Path::new("//?/C:/repo/a.feature")).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn simplify_fs_path_does_not_emit_slash_swapped_verbatim() {
        let simplified = simplify_fs_path(Path::new(r"\\?\C:\repo\a"));
        assert_eq!(simplified, PathBuf::from(r"C:\repo\a"));
        assert!(!simplified.to_string_lossy().contains("//?"));
    }

    #[test]
    fn display_relative_falls_back_to_simplified_path() {
        let shown = display_relative(Path::new("proj"), Path::new("other/demo.feature"));
        assert_eq!(shown.replace('\\', "/"), "other/demo.feature");
    }

    #[test]
    fn strip_under_root_keeps_shared_relative_prefixes() {
        assert_eq!(
            strip_under_root(Path::new("proj"), Path::new("proj/features/demo.feature"))
                .map(|path| join_display_components(&path)),
            Some("features/demo.feature".into())
        );
        assert_eq!(
            strip_under_root(Path::new("proj"), Path::new("features/demo.feature"))
                .map(|path| join_display_components(&path)),
            Some("features/demo.feature".into())
        );
    }
}
