//! OSC 777 terminal desktop notifications for the TUI.
//!
//! Terminals such as Foot, Ghostty, Kitty, and WezTerm forward OSC 777
//! notifications to the local desktop notification center, even across an SSH
//! session. Foot also suppresses notifications while its window is focused
//! (`inhibit-when-focused`) and can refocus the terminal when clicked.
//!
//! Inside tmux, OSC 777 is wrapped in a DCS passthrough sequence so the outer
//! terminal receives it whenever `allow-passthrough` is enabled.

use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};

use teshi_agent::backend::PermissionChoice;

use crate::osc52;

/// Upper bound on notification titles after sanitization.
const MAX_TITLE_CHARS: usize = 80;
/// Upper bound on notification bodies after sanitization.
const MAX_BODY_CHARS: usize = 200;

/// Terminals known to support OSC 777 on native Windows without SSH.
const WINDOWS_OSC777_TERMINALS: [&str; 6] =
    ["wezterm", "ghostty", "kitty", "foot", "iterm.app", "rxvt"];

#[cfg(test)]
std::thread_local! {
    static CAPTURED_NOTIFICATIONS: std::cell::RefCell<Option<Vec<(String, String)>>> =
        const { std::cell::RefCell::new(None) };
}

/// Whether this TUI process should emit OSC 777 terminal notifications.
///
/// Suppressed when stdout is not a TTY, when the BDD TUI runner harness is
/// active, when `TERM=dumb`, or when the user sets `TESHI_NO_NOTIFY`.
/// On native Windows outside SSH, OSC 777 is only enabled for terminals known
/// to handle it (or when `TESHI_OSC777` is explicitly set) so native Windows
/// Terminal delegates desktop alerts to the daemon instead.
pub(crate) fn notifications_enabled() -> bool {
    notifications_enabled_in(io::stdout().is_terminal(), cfg!(windows), |name| {
        std::env::var_os(name)
    })
}

fn notifications_enabled_in(
    is_tty: bool,
    is_windows: bool,
    env: impl Fn(&str) -> Option<OsString>,
) -> bool {
    if env("TESHI_NO_NOTIFY").is_some() || env("TESHI_TUI_RUNNER").is_some() {
        return false;
    }
    if !is_tty {
        return false;
    }
    if env("TERM").is_some_and(|term| term == "dumb") {
        return false;
    }
    if is_windows {
        let in_ssh = ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"]
            .iter()
            .any(|name| env(name).is_some_and(|value| !value.is_empty()));
        if !in_ssh && env("TESHI_OSC777").is_none() {
            let supported_term = env("TERM_PROGRAM")
                .and_then(|value| value.into_string().ok())
                .is_some_and(|program| {
                    let lower = program.to_ascii_lowercase();
                    WINDOWS_OSC777_TERMINALS.iter().any(|known| lower == *known)
                });
            if !supported_term {
                return false;
            }
        }
    }
    true
}

/// Sanitize and truncate text for an OSC 777 field.
///
/// Control characters are stripped (with whitespace control characters folded
/// into spaces) to prevent escape-sequence injection. Semicolons are replaced
/// in titles because OSC 777 uses `;` as the field delimiter.
fn sanitize_field(text: &str, max_chars: usize, replace_semicolon: bool) -> String {
    let mut cleaned = String::new();
    let mut last_was_space = false;
    for ch in text.chars() {
        let mapped = if matches!(ch, '\n' | '\r' | '\t') {
            ' '
        } else if ch.is_control() {
            continue;
        } else if replace_semicolon && ch == ';' {
            ','
        } else {
            ch
        };
        if mapped.is_whitespace() {
            if !cleaned.is_empty() && !last_was_space {
                cleaned.push(' ');
                last_was_space = true;
            }
        } else {
            cleaned.push(mapped);
            last_was_space = false;
        }
    }
    let trimmed = cleaned.trim();
    let char_count = trimmed.chars().count();
    if char_count <= max_chars {
        return trimmed.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let mut truncated: String = trimmed.chars().take(keep).collect();
    truncated.push_str("...");
    truncated
}

/// Build the raw OSC 777 sequence (with tmux DCS passthrough when `tmux` is `true`).
pub(crate) fn format_osc777(title: &str, body: &str, tmux: bool) -> String {
    let title = sanitize_field(title, MAX_TITLE_CHARS, true);
    let body = sanitize_field(body, MAX_BODY_CHARS, false);
    let direct = format!("\x1b]777;notify;{title};{body}\x1b\\");
    if tmux {
        let escaped = direct.replace('\x1b', "\x1b\x1b");
        format!("\x1bPtmux;{escaped}\x1b\\")
    } else {
        direct
    }
}

/// Write an OSC 777 notification sequence to `writer` and flush.
fn emit_osc777(writer: &mut dyn Write, title: &str, body: &str, tmux: bool) -> io::Result<()> {
    let payload = format_osc777(title, body, tmux);
    writer.write_all(payload.as_bytes())?;
    writer.flush()
}

/// Emit a terminal desktop notification if enabled for this TUI session.
///
/// Write errors are ignored so an unsupported or closed terminal cannot
/// disrupt the TUI event loop.
pub(crate) fn notify(title: &str, body: &str) -> bool {
    #[cfg(test)]
    {
        let captured = CAPTURED_NOTIFICATIONS.with(|slot| {
            let mut slot = slot.borrow_mut();
            if let Some(events) = slot.as_mut() {
                events.push((
                    sanitize_field(title, MAX_TITLE_CHARS, true),
                    sanitize_field(body, MAX_BODY_CHARS, false),
                ));
                true
            } else {
                false
            }
        });
        if captured {
            return true;
        }
    }

    if !notifications_enabled() {
        return false;
    }
    let tmux = std::env::var_os("TMUX").is_some();
    let result = {
        let mut stdout = io::stdout().lock();
        emit_osc777(&mut stdout, title, body, tmux)
    };
    result.is_ok()
}

fn session_prefix(session_title: &str, fallback: &str) -> String {
    let trimmed = session_title.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Notify that an agent turn completed normally.
pub(crate) fn notify_turn_completed(session_title: &str, model: &str) {
    let session = session_prefix(session_title, "Task completed");
    let body = if model.trim().is_empty() {
        session
    } else {
        format!("{session} ({})", model.trim())
    };
    let _ = notify("Teshi - Task completed", &body);
}

/// Notify that an agent turn stopped abnormally (e.g., max tokens or refusal).
pub(crate) fn notify_turn_interrupted(session_title: &str, reason: &str) {
    let session = session_prefix(session_title, "Agent turn");
    let body = if reason.trim().is_empty() {
        session
    } else {
        format!("{session} ({})", reason.trim())
    };
    let _ = notify("Teshi - Task interrupted", &body);
}

/// Notify that an agent turn failed.
pub(crate) fn notify_turn_failed(session_title: &str, error: &str) {
    let session = session_prefix(session_title, "Agent turn");
    let body = if error.trim().is_empty() {
        session
    } else {
        format!("{session}: {}", error.trim())
    };
    let _ = notify("Teshi - Task failed", &body);
}

/// Notify that an ACP agent is waiting on manual permission approval.
pub(crate) fn notify_permission_requested(session_title: &str, options: &[PermissionChoice]) {
    let session = session_prefix(session_title, "Agent");
    let labels: Vec<&str> = options
        .iter()
        .map(PermissionChoice::display_label)
        .filter(|label| !label.is_empty())
        .collect();
    let body = if labels.is_empty() {
        format!("{session}: permission requested")
    } else {
        format!("{session}: {}", labels.join(" / "))
    };
    let _ = notify("Teshi - Approval required", &body);
}

/// Notify that an agent proposed a file change awaiting manual approval.
pub(crate) fn notify_file_change_requested(
    session_title: &str,
    file_path: &str,
    description: &str,
) {
    let session = session_prefix(session_title, "Agent");
    let detail = match (file_path.trim(), description.trim()) {
        ("", "") => "file change awaiting approval".to_string(),
        (path, "") => path.to_string(),
        ("", desc) => desc.to_string(),
        (path, desc) => format!("{path} - {desc}"),
    };
    let body = format!("{session}: {detail}");
    let _ = notify("Teshi - Approval required", &body);
}

/// Expose SSH session helper check for tests and diagnostics.
#[allow(dead_code)]
pub(crate) fn in_ssh_session() -> bool {
    osc52::in_ssh_session()
}

/// Capture OSC 777 notifications emitted on the current thread during a test.
#[cfg(test)]
pub(crate) fn with_captured_notifications<R>(f: impl FnOnce() -> R) -> (R, Vec<(String, String)>) {
    CAPTURED_NOTIFICATIONS.with(|slot| {
        *slot.borrow_mut() = Some(Vec::new());
    });
    let result = f();
    let captured = CAPTURED_NOTIFICATIONS.with(|slot| slot.borrow_mut().take().unwrap_or_default());
    (result, captured)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_osc777_standard_sequence_uses_st_terminator() {
        let mut out = Vec::new();
        emit_osc777(&mut out, "Teshi", "Task completed", false).unwrap();
        assert_eq!(out, b"\x1b]777;notify;Teshi;Task completed\x1b\\");
    }

    #[test]
    fn test_osc777_tmux_passthrough_doubles_inner_escapes() {
        let mut out = Vec::new();
        emit_osc777(&mut out, "Teshi", "Task completed", true).unwrap();
        assert_eq!(
            out,
            b"\x1bPtmux;\x1b\x1b]777;notify;Teshi;Task completed\x1b\x1b\\\x1b\\"
        );
    }

    #[test]
    fn test_osc777_sanitizes_control_chars_and_title_semicolons() {
        let seq = format_osc777("Teshi;alert\x1b[31m", "line1\n\tline2\x07", false);
        assert_eq!(seq, "\x1b]777;notify;Teshi,alert[31m;line1 line2\x1b\\");
    }

    #[test]
    fn test_osc777_truncates_long_fields() {
        let long_body = "a".repeat(MAX_BODY_CHARS + 50);
        let sanitized = sanitize_field(&long_body, MAX_BODY_CHARS, false);
        assert_eq!(sanitized.chars().count(), MAX_BODY_CHARS);
        assert!(sanitized.ends_with("..."));
    }

    #[test]
    fn test_notifications_enabled_respects_tty_and_opt_out_env() {
        assert!(notifications_enabled_in(true, false, |_| None));
        assert!(!notifications_enabled_in(false, false, |_| None));
        assert!(!notifications_enabled_in(true, false, |k| {
            (k == "TESHI_NO_NOTIFY").then(|| OsString::from("1"))
        }));
        assert!(!notifications_enabled_in(true, false, |k| {
            (k == "TESHI_TUI_RUNNER").then(|| OsString::from("1"))
        }));
        assert!(!notifications_enabled_in(true, false, |k| {
            (k == "TERM").then(|| OsString::from("dumb"))
        }));
    }

    #[test]
    fn test_notifications_enabled_windows_requires_ssh_or_supported_terminal() {
        assert!(!notifications_enabled_in(true, true, |_| None));
        assert!(notifications_enabled_in(true, true, |k| {
            (k == "SSH_TTY").then(|| OsString::from("/dev/pts/1"))
        }));
        assert!(notifications_enabled_in(true, true, |k| {
            (k == "TERM_PROGRAM").then(|| OsString::from("WezTerm"))
        }));
        assert!(notifications_enabled_in(true, true, |k| {
            (k == "TESHI_OSC777").then(|| OsString::from("1"))
        }));
    }
}
