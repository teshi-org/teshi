//! OSC 52 terminal clipboard passthrough for remote TUI sessions.
//!
//! An SSH session has no route to the client's OS clipboard: `arboard` can
//! only reach the server's clipboard, and fails outright without a local
//! X11/Wayland display. OSC 52 carries the text through the terminal emulator,
//! which writes it into the clipboard of the machine running the client.

use std::io::{self, IsTerminal, Write};

use base64::Engine;

/// Cap on the original UTF-8 byte length. Base64 expands by roughly 4/3;
/// larger payloads are skipped so a truncated sequence cannot corrupt the
/// terminal stream.
pub(crate) const OSC52_COPY_MAX_BYTES: usize = 64 * 1024;

const SSH_ENV_VARS: [&str; 3] = ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Osc52Outcome {
    Sent,
    TooLarge,
    /// Passthrough was intentionally disabled for this session (no TTY,
    /// native Windows, BDD harness, or explicit opt-out).
    Disabled,
    /// Passthrough was attempted but the write failed.
    Unavailable,
}

fn ssh_session_in(lookup: impl Fn(&str) -> bool) -> bool {
    SSH_ENV_VARS.iter().any(|name| lookup(name))
}

/// Whether this process was started inside an SSH login session.
pub(crate) fn in_ssh_session() -> bool {
    ssh_session_in(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// Whether an OSC 52 sequence should be emitted for this copy.
///
/// Native Windows skips OSC 52 entirely: Windows Terminal owns the same
/// clipboard and a competing write can deadlock against `EmptyClipboard`.
/// The BDD harness and an explicit opt-out also suppress the sequence so it
/// cannot leak into captured terminal output.
fn passthrough_enabled() -> bool {
    if std::env::var_os("TESHI_NO_OSC52").is_some()
        || std::env::var_os("TESHI_TUI_RUNNER").is_some()
    {
        return false;
    }
    if !io::stdout().is_terminal() {
        return false;
    }
    if cfg!(windows) && !in_ssh_session() {
        return false;
    }
    true
}

fn payload_within_limit(text: &str) -> bool {
    // Rust strings are always valid UTF-8, so there are no surrogate code
    // points to sanitize before base64 encoding (unlike Python's `str`).
    text.len() <= OSC52_COPY_MAX_BYTES
}

/// Write `text` to the terminal clipboard and report what happened.
pub(crate) fn copy_to_terminal(text: &str) -> Osc52Outcome {
    if !passthrough_enabled() {
        return Osc52Outcome::Disabled;
    }
    if !payload_within_limit(text) {
        return Osc52Outcome::TooLarge;
    }
    let payload = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
    let tmux = std::env::var_os("TMUX").is_some();
    let result = {
        let mut stdout = io::stdout().lock();
        emit(&mut stdout, &payload, tmux)
    };
    match result {
        Ok(()) => Osc52Outcome::Sent,
        Err(_) => Osc52Outcome::Unavailable,
    }
}

/// tmux consumes OSC sequences for its own state, so repeat the payload in a
/// DCS passthrough wrapper for the outer terminal (same pattern as
/// `terminal_title::osc_sequence`). Without `allow-passthrough` tmux drops
/// the wrapped copy and still handles the plain sequence itself.
fn emit(writer: &mut dyn Write, payload: &str, tmux: bool) -> io::Result<()> {
    let direct = format!("\x1b]52;c;{payload}\x07");
    writer.write_all(direct.as_bytes())?;
    if tmux {
        let escaped = direct.replace('\x1b', "\x1b\x1b");
        write!(writer, "\x1bPtmux;\x1b{escaped}\x1b\\")?;
    }
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_is_base64_and_bel_terminated() {
        let mut written = Vec::new();
        emit(&mut written, "aGVsbG8=", false).unwrap();
        assert_eq!(written, b"\x1b]52;c;aGVsbG8=\x07");
    }

    #[test]
    fn tmux_wrapper_doubles_inner_escapes() {
        let mut written = Vec::new();
        emit(&mut written, "YQ==", true).unwrap();
        assert_eq!(
            written,
            b"\x1b]52;c;YQ==\x07\x1bPtmux;\x1b\x1b\x1b]52;c;YQ==\x07\x1b\\"
        );
    }

    #[test]
    fn payload_limit_counts_utf8_bytes() {
        assert!(payload_within_limit("hello"));
        let over_limit = "中".repeat(OSC52_COPY_MAX_BYTES / 3 + 1);
        assert!(!payload_within_limit(&over_limit));
    }

    #[test]
    fn ssh_detection_uses_standard_environment_variables() {
        assert!(!ssh_session_in(|_| false));
        assert!(ssh_session_in(|name| name == "SSH_TTY"));
        assert!(ssh_session_in(|name| name == "SSH_CONNECTION"));
        assert!(ssh_session_in(|name| name == "SSH_CLIENT"));
    }
}
