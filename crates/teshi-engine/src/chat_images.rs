//! Durable storage for images that arrive in an agent chat turn.
//!
//! ACP image chunks are written under the app data directory so a restored
//! transcript can still open them after a reboot. Files are named by a content
//! hash, so the same payload is stored once.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};

use crate::app_data::app_data_dir;

/// Directory name under app data for agent-returned chat images.
pub const CHAT_IMAGES_DIR: &str = "chat-images";
/// Hex length of the SHA-256 prefix used in file names.
const HASH_PREFIX_LEN: usize = 32;

/// A chat attachment is identified by the existing content hash, never a client path.
pub fn chat_image_mime(id: &str) -> Option<&'static str> {
    let (hash, ext) = id.split_once('.')?;
    if hash.len() != HASH_PREFIX_LEN || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match ext {
        "png" => Some("image/png"),
        "jpg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

/// Correlate a stored image with its preview without recording its file name.
pub fn chat_image_diagnostic_id(id: &str) -> Option<teshi_core::diagnostics::Id> {
    chat_image_mime(id)?;
    teshi_core::diagnostics::Id::try_from(id.get(..16)?.to_owned()).ok()
}

/// Resolve an existing image, disallowing symlinks and directory junction escapes.
pub fn chat_image_path(id: &str) -> Option<PathBuf> {
    chat_image_mime(id)?;
    let app = app_data_dir().ok()?.canonicalize().ok()?;
    let root = app.join(CHAT_IMAGES_DIR);
    let path = root.join(id);
    (path.is_file() && !path.is_symlink() && path.canonicalize().ok()? == path).then_some(path)
}

/// Normalize only old references to files in the managed store.
pub fn normalize_chat_images(text: &str) -> String {
    if !text.contains(CHAT_IMAGES_DIR) {
        return text.into();
    }
    let Ok(app) = app_data_dir() else {
        return text.into();
    };
    let root = app.join(CHAT_IMAGES_DIR);
    let mut result = String::new();
    let mut parts = text.split("![image](");
    result.push_str(parts.next().unwrap_or_default());
    for part in parts {
        if let Some((path, tail)) = part
            .split_once(">)")
            .filter(|_| part.starts_with('<'))
            .or_else(|| part.split_once(')'))
        {
            let path = path.trim_start_matches('<').replace('\\', "/");
            if let Some(id) = path
                .strip_prefix(&format!(
                    "{}/",
                    root.display().to_string().replace('\\', "/")
                ))
                .filter(|id| chat_image_mime(id).is_some())
            {
                result.push_str(&format!("![image](teshi-image://{id}){tail}"));
                continue;
            }
        }
        result.push_str("![image](");
        result.push_str(part);
    }
    result
}

/// Writes `bytes` into the durable chat-image store and returns the absolute path.
///
/// The extension is taken from the payload signature when that is a known
/// image format, otherwise from `media_type`. Identical bytes reuse the same
/// file. The path is under [`CHAT_IMAGES_DIR`], never `/tmp`.
///
/// # Errors
///
/// Returns an error when `bytes` is empty, the type is not a supported image,
/// or the file cannot be created.
pub fn persist_chat_image(media_type: &str, bytes: &[u8]) -> Result<PathBuf> {
    ensure!(!bytes.is_empty(), "image payload is empty");
    let ext = image_extension(media_type, bytes)
        .with_context(|| format!("unsupported chat image type {media_type}"))?;
    let digest = Sha256::digest(bytes);
    let key: String = digest
        .iter()
        .take(HASH_PREFIX_LEN / 2)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let dir = app_data_dir()?.join(CHAT_IMAGES_DIR);
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let path = dir.join(format!("{key}.{ext}"));
    if path.is_file() {
        return Ok(path);
    }
    let partial = path.with_extension(format!("{ext}.partial"));
    {
        let mut file =
            fs::File::create(&partial).with_context(|| format!("write {}", partial.display()))?;
        file.write_all(bytes)?;
        file.flush()?;
    }
    fs::rename(&partial, &path).with_context(|| format!("write {}", path.display()))?;
    Ok(path)
}

/// Markdown image markup for a stored chat image, isolated on its own lines.
///
/// Paths with whitespace or `)` use angle brackets so CommonMark still parses.
pub fn isolated_markdown_image(path: &Path) -> String {
    if let Some(id) = path.file_name().and_then(|n| n.to_str()).filter(|id| {
        chat_image_mime(id).is_some()
            && path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|v| v == CHAT_IMAGES_DIR)
    }) {
        return format!("\n![image](teshi-image://{id})\n");
    }
    let display = path.display().to_string().replace('\\', "/");
    let target = if display.chars().any(|ch| ch.is_whitespace() || ch == ')') {
        format!("<{display}>")
    } else {
        display
    };
    format!("\n![image]({target})\n")
}

fn image_extension(media_type: &str, bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("png");
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return Some("jpg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("gif");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    match media_type {
        "image/png" | "image/x-png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_data::test_env_lock;
    use tempfile::TempDir;

    fn with_app_data<T>(f: impl FnOnce(&Path) -> T) -> T {
        let _guard = test_env_lock();
        let prev = std::env::var("TESHI_APP_DATA_DIR").ok();
        let tmp = TempDir::new().unwrap();
        let app = tmp.path().join("app");
        unsafe { std::env::set_var("TESHI_APP_DATA_DIR", &app) };
        let result = f(&app);
        match prev {
            Some(value) => unsafe { std::env::set_var("TESHI_APP_DATA_DIR", value) },
            None => unsafe { std::env::remove_var("TESHI_APP_DATA_DIR") },
        }
        result
    }

    #[test]
    fn persist_chat_image_reuses_the_hash_path_under_app_data() {
        with_app_data(|app| {
            let png = b"\x89PNG\r\n\x1a\nrest-of-file";
            let first = persist_chat_image("image/png", png).unwrap();
            let second = persist_chat_image("image/png", png).unwrap();
            assert_eq!(first, second);
            assert!(first.starts_with(app.join(CHAT_IMAGES_DIR)));
            assert_eq!(first.extension().and_then(|ext| ext.to_str()), Some("png"));
            assert_eq!(fs::read(&first).unwrap(), png);
            let id = first.file_name().unwrap().to_str().unwrap();
            assert_eq!(fs::read(chat_image_path(id).unwrap()).unwrap(), png);
            assert_eq!(
                normalize_chat_images(&format!("\n![image](<{}>)\n", first.display())),
                isolated_markdown_image(&first)
            );
            for bad in [
                "..",
                "a.png",
                "/etc/passwd",
                "..\\token",
                "01234567890123456789012345678901.svg",
            ] {
                assert!(chat_image_path(bad).is_none());
            }
        });
    }

    #[test]
    fn isolated_markdown_image_wraps_awkward_paths() {
        let plain = isolated_markdown_image(Path::new("/data/a.png"));
        assert_eq!(plain, "\n![image](/data/a.png)\n");
        let spaced = isolated_markdown_image(Path::new("/data/a b.png"));
        assert_eq!(spaced, "\n![image](</data/a b.png>)\n");
    }

    #[test]
    fn persist_chat_image_rejects_empty_and_unknown_types() {
        with_app_data(|_| {
            assert!(persist_chat_image("image/png", b"").is_err());
            assert!(persist_chat_image("application/json", b"{}").is_err());
        });
    }
}
