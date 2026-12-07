//! Durable storage for images that arrive in an agent chat turn.
//!
//! ACP image chunks are written under the app data directory so a restored
//! transcript can still open them after a reboot. Files are named by a content
//! hash, so the same payload is stored once.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};

use crate::app_data::app_data_dir;

/// Directory name under app data for agent-returned chat images.
pub const CHAT_IMAGES_DIR: &str = "chat-images";
/// Hex length of the SHA-256 prefix used in file names.
const HASH_PREFIX_LEN: usize = 32;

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
    let display = path.display().to_string();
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
