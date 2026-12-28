//! Native desktop notifications emitted by the persistent user-level daemon.
//!
//! When no terminal client capable of emitting OSC 777 is attached, the daemon
//! falls back to OS notifications via `notify-rust` (FreeDesktop D-Bus on
//! Linux/BSD, WinRT toast notifications on Windows, Notification Center on
//! macOS). Delivery runs on a dedicated background thread so a slow or absent
//! notification server never stalls the daemon's 25 ms session tick loop.

use std::ffi::OsString;
#[cfg(test)]
use std::sync::Arc;
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::thread;
use std::time::Duration;

use teshi_engine::EffectiveUiLocale;

/// Default minimum turn duration required before `TurnCompleted` triggers a
/// daemon-side desktop notification. Short replies avoid popup noise; errors
/// and approval requests notify immediately regardless of duration.
pub(crate) const DEFAULT_COMPLETED_MIN_DURATION: Duration = Duration::from_secs(15);

/// Maximum queued notifications awaiting OS delivery before new bursts drop.
const MAX_PENDING_NOTIFICATIONS: usize = 64;

/// Maximum character length of a notification title.
const MAX_TITLE_CHARS: usize = 80;

/// Maximum character length of a notification body.
const MAX_BODY_CHARS: usize = 240;

/// Visual urgency requested for a desktop notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotificationUrgency {
    /// Standard informational notification (e.g. long-running turn completed).
    Normal,
    /// High-priority notification requiring user attention (approval or failure).
    Critical,
}

/// Sanitized desktop notification payload ready for delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesktopNotification {
    /// Notification title/summary line.
    pub title: String,
    /// Notification detail body.
    pub body: String,
    /// Priority hint (applied as XDG urgency on Linux/BSD).
    pub urgency: NotificationUrgency,
}

enum NotifierBackend {
    Disabled,
    OsChannel(SyncSender<DesktopNotification>),
    #[cfg(test)]
    TestSink(Arc<dyn Fn(DesktopNotification) + Send + Sync>),
}

/// Non-blocking dispatcher for daemon desktop notifications.
pub(crate) struct DesktopNotifier {
    backend: NotifierBackend,
    completed_min_duration: Duration,
    #[cfg(test)]
    locale_override: Option<EffectiveUiLocale>,
}

impl DesktopNotifier {
    /// Create a disabled notifier that drops all notifications (default for in-process tests).
    pub(crate) fn disabled() -> Self {
        Self {
            backend: NotifierBackend::Disabled,
            completed_min_duration: DEFAULT_COMPLETED_MIN_DURATION,
            #[cfg(test)]
            locale_override: None,
        }
    }

    /// Create an OS desktop notifier honoring environment opt-outs and threshold overrides.
    ///
    /// Suppressed when `TESHI_NO_NOTIFY` or `TESHI_TUI_RUNNER` is set.
    /// `TESHI_NOTIFY_MIN_SECS` overrides the minimum duration for `TurnCompleted`.
    pub(crate) fn system() -> Self {
        Self::system_with_env(|name| std::env::var_os(name))
    }

    fn system_with_env(env: impl Fn(&str) -> Option<OsString>) -> Self {
        let completed_min_duration = completed_min_duration_from_env(&env);
        if !desktop_notifications_enabled_in(&env) {
            return Self {
                backend: NotifierBackend::Disabled,
                completed_min_duration,
                #[cfg(test)]
                locale_override: None,
            };
        }
        let (tx, rx) = mpsc::sync_channel::<DesktopNotification>(MAX_PENDING_NOTIFICATIONS);
        match thread::Builder::new()
            .name("teshi-daemon-notify".into())
            .spawn(move || {
                while let Ok(notification) = rx.recv() {
                    deliver_os_notification(&notification);
                }
            }) {
            Ok(_) => Self {
                backend: NotifierBackend::OsChannel(tx),
                completed_min_duration,
                #[cfg(test)]
                locale_override: None,
            },
            Err(err) => {
                tracing::warn!(error = %err, "failed to spawn daemon desktop notification thread");
                Self {
                    backend: NotifierBackend::Disabled,
                    completed_min_duration,
                    #[cfg(test)]
                    locale_override: None,
                }
            }
        }
    }

    /// Create a notifier backed by an in-memory callback for deterministic unit tests.
    #[cfg(test)]
    pub(crate) fn with_sink(
        completed_min_duration: Duration,
        sink: Arc<dyn Fn(DesktopNotification) + Send + Sync>,
    ) -> Self {
        Self::with_sink_locale(completed_min_duration, EffectiveUiLocale::En, sink)
    }

    /// Create a test notifier pinned to a specific effective UI locale.
    #[cfg(test)]
    pub(crate) fn with_sink_locale(
        completed_min_duration: Duration,
        locale: EffectiveUiLocale,
        sink: Arc<dyn Fn(DesktopNotification) + Send + Sync>,
    ) -> Self {
        Self {
            backend: NotifierBackend::TestSink(sink),
            completed_min_duration,
            locale_override: Some(locale),
        }
    }

    /// Resolve the effective UI locale for notification copy.
    ///
    /// Reads `settings.json` on dispatch so changing `ui_locale` in Settings
    /// applies immediately without restarting the daemon.
    pub(crate) fn effective_locale(&self) -> EffectiveUiLocale {
        #[cfg(test)]
        if let Some(locale) = self.locale_override {
            return locale;
        }
        let preference = teshi_engine::load_settings()
            .map(|settings| settings.ui_locale)
            .unwrap_or_default();
        let system = sys_locale::get_locale();
        teshi_engine::resolve_effective_ui_locale(preference, system.as_deref())
    }

    /// Whether notifications will be dispatched by this notifier.
    pub(crate) fn is_enabled(&self) -> bool {
        !matches!(self.backend, NotifierBackend::Disabled)
    }

    /// Minimum elapsed turn duration required before notifying on normal `TurnCompleted`.
    pub(crate) fn completed_min_duration(&self) -> Duration {
        self.completed_min_duration
    }

    /// Queue a desktop notification without blocking the caller.
    pub(crate) fn send(&self, mut notification: DesktopNotification) {
        notification.title = sanitize_text(&notification.title, MAX_TITLE_CHARS);
        notification.body = sanitize_text(&notification.body, MAX_BODY_CHARS);
        match &self.backend {
            NotifierBackend::Disabled => {}
            NotifierBackend::OsChannel(tx) => {
                if let Err(TrySendError::Full(_)) = tx.try_send(notification) {
                    tracing::warn!("dropping daemon desktop notification because queue is full");
                }
            }
            #[cfg(test)]
            NotifierBackend::TestSink(sink) => sink(notification),
        }
    }
}

fn desktop_notifications_enabled_in(env: &impl Fn(&str) -> Option<OsString>) -> bool {
    env("TESHI_NO_NOTIFY").is_none() && env("TESHI_TUI_RUNNER").is_none()
}

fn completed_min_duration_from_env(env: &impl Fn(&str) -> Option<OsString>) -> Duration {
    env("TESHI_NOTIFY_MIN_SECS")
        .and_then(|value| value.into_string().ok())
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .map(Duration::from_secs)
        .unwrap_or(DEFAULT_COMPLETED_MIN_DURATION)
}

/// Normalize control characters and collapse whitespace for clean notification text.
pub(crate) fn sanitize_text(text: &str, max_chars: usize) -> String {
    let mut cleaned = String::new();
    let mut last_was_space = false;
    for ch in text.chars() {
        let mapped = if matches!(ch, '\n' | '\r' | '\t') {
            ' '
        } else if ch.is_control() {
            continue;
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
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let mut out: String = trimmed.chars().take(keep).collect();
    out.push_str("...");
    out
}

fn deliver_os_notification(notification: &DesktopNotification) {
    let mut builder = notify_rust::Notification::new();
    // On Windows, `notify-rust` ignores `appname` and falls back to
    // `Toast::POWERSHELL_APP_ID` when `app_id` is unset; setting an unregistered
    // custom `app_id` suppresses WinRT toasts for unpackaged CLI binaries.
    builder
        .appname("Teshi")
        .summary(&notification.title)
        .body(&notification.body);
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let urgency = match notification.urgency {
            NotificationUrgency::Normal => notify_rust::Urgency::Normal,
            NotificationUrgency::Critical => notify_rust::Urgency::Critical,
        };
        builder.urgency(urgency);
    }
    if let Err(err) = builder.show() {
        tracing::warn!(
            error = %err,
            title = %notification.title,
            "desktop notification delivery failed"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_env_opt_out_disables_desktop_notifications() {
        assert!(desktop_notifications_enabled_in(&|_| None));
        assert!(!desktop_notifications_enabled_in(&|k| {
            (k == "TESHI_NO_NOTIFY").then(|| OsString::from("1"))
        }));
        assert!(!desktop_notifications_enabled_in(&|k| {
            (k == "TESHI_TUI_RUNNER").then(|| OsString::from("1"))
        }));
    }

    #[test]
    fn test_completed_min_duration_parses_env_override() {
        assert_eq!(
            completed_min_duration_from_env(&|_| None),
            DEFAULT_COMPLETED_MIN_DURATION
        );
        assert_eq!(
            completed_min_duration_from_env(&|k| {
                (k == "TESHI_NOTIFY_MIN_SECS").then(|| OsString::from("0"))
            }),
            Duration::ZERO
        );
        assert_eq!(
            completed_min_duration_from_env(&|k| {
                (k == "TESHI_NOTIFY_MIN_SECS").then(|| OsString::from("30"))
            }),
            Duration::from_secs(30)
        );
        assert_eq!(
            completed_min_duration_from_env(&|k| {
                (k == "TESHI_NOTIFY_MIN_SECS").then(|| OsString::from("not-a-number"))
            }),
            DEFAULT_COMPLETED_MIN_DURATION
        );
    }

    #[test]
    fn test_sanitize_text_strips_controls_and_truncates() {
        assert_eq!(sanitize_text("hello\n\t\x1bworld", 50), "hello world");
        let long = "x".repeat(30);
        assert_eq!(sanitize_text(&long, 10), "xxxxxxx...");
    }
}
