use serde::{Deserialize, Serialize};

use crate::error::{AcpError, AcpResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionOption {
    #[serde(alias = "optionId")]
    pub id: String,
    #[serde(default, alias = "name")]
    pub label: Option<String>,
    /// Best-effort semantic classification derived from option id/label.
    #[serde(default)]
    pub kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionDecision {
    Selected { option_id: String },
    Rejected,
}

pub trait PermissionHost: Send + Sync {
    /// Pass the tool description with the decision, even if activity events
    /// arrive out of order. Hosts that only implement policy can ignore it.
    fn request_with_summary<'a>(
        &'a self,
        options: &'a [PermissionOption],
        _summary: String,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = AcpResult<PermissionDecision>> + Send + 'a>,
    > {
        self.request_permission(options)
    }

    fn request_permission<'a>(
        &'a self,
        options: &'a [PermissionOption],
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = AcpResult<PermissionDecision>> + Send + 'a>,
    >;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionPolicy {
    Manual,
    Auto,
    Bypass,
}

impl PermissionPolicy {
    pub fn choose(self, options: &[PermissionOption]) -> AcpResult<PermissionDecision> {
        match self {
            PermissionPolicy::Manual => Err(AcpError::PermissionFailed(
                "manual permission requires a host decision".into(),
            )),
            PermissionPolicy::Auto => choose_allow(options, false),
            PermissionPolicy::Bypass => choose_allow(options, true),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AllowKind {
    Once,
    Generic,
    Always,
}

fn tokenize_words(input: &str) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut current = String::new();

    for (idx, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_alphanumeric() {
            if !current.is_empty() && ch.is_ascii_uppercase() {
                let prev = chars[idx - 1];
                let next_is_lower = chars.get(idx + 1).is_some_and(char::is_ascii_lowercase);
                if prev.is_ascii_lowercase()
                    || prev.is_ascii_digit()
                    || (prev.is_ascii_uppercase() && next_is_lower)
                {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            current.push(ch.to_ascii_lowercase());
        } else if matches!(ch, '\'' | '\u{2019}')
            && !current.is_empty()
            && chars.get(idx + 1).is_some_and(char::is_ascii_alphanumeric)
        {
            // Keep contractions like "don't" / "can't" intact ("dont" / "cant").
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn classify_allow_option(option: &PermissionOption) -> Option<AllowKind> {
    if let Some(kind) = option
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let normalized = kind.to_ascii_lowercase().replace('-', "_");
        match normalized.as_str() {
            "allow_once" => return Some(AllowKind::Once),
            "allow_always" => return Some(AllowKind::Always),
            "reject_once" | "reject_always" | "reject" | "deny" | "cancel" | "refuse"
            | "disallow" => return None,
            _ => {}
        }
    }

    let mut tokens = tokenize_words(&option.id);
    if let Some(label) = option.label.as_deref() {
        tokens.extend(tokenize_words(label));
    }
    if let Some(kind) = option.kind.as_deref() {
        tokens.extend(tokenize_words(kind));
    }

    const NEGATIVE_WORDS: &[&str] = &[
        "reject",
        "rejected",
        "deny",
        "denied",
        "disallow",
        "disallowed",
        "disapprove",
        "disapproved",
        "unapproved",
        "unpermitted",
        "cancel",
        "cancelled",
        "canceled",
        "refuse",
        "refused",
        "decline",
        "declined",
        "block",
        "blocked",
        "forbid",
        "forbidden",
        "no",
        "not",
        "never",
        "abort",
        "aborted",
        "don",
        "dont",
        "doesn",
        "doesnt",
        "didn",
        "didnt",
        "won",
        "wont",
        "cannot",
        "cant",
        "shouldn",
        "shouldnt",
        "wouldn",
        "wouldnt",
        "mustn",
        "mustnt",
        "isn",
        "isnt",
        "aren",
        "arent",
    ];
    if tokens
        .iter()
        .any(|token| NEGATIVE_WORDS.contains(&token.as_str()))
    {
        return None;
    }

    const POSITIVE_WORDS: &[&str] = &["allow", "approve", "approved", "permit", "accept", "yes"];
    if !tokens
        .iter()
        .any(|token| POSITIVE_WORDS.contains(&token.as_str()))
    {
        return None;
    }

    // Prefer classifying mixed wording as `Always` rather than `Once` so
    // `PermissionPolicy::Auto` never upgrades into a broad/permanent grant.
    if tokens.iter().any(|token| token == "always") {
        Some(AllowKind::Always)
    } else if tokens.iter().any(|token| token == "once") {
        Some(AllowKind::Once)
    } else {
        Some(AllowKind::Generic)
    }
}

fn choose_allow(options: &[PermissionOption], broad: bool) -> AcpResult<PermissionDecision> {
    let mut once = None;
    let mut generic_allow = None;
    let mut always = None;
    for option in options {
        match classify_allow_option(option) {
            Some(AllowKind::Once) => {
                once.get_or_insert_with(|| option.id.clone());
            }
            Some(AllowKind::Generic) => {
                generic_allow.get_or_insert_with(|| option.id.clone());
            }
            Some(AllowKind::Always) => {
                always.get_or_insert_with(|| option.id.clone());
            }
            None => {}
        }
    }
    let selected = if broad {
        always.or(generic_allow).or(once)
    } else {
        once.or(generic_allow)
    };
    selected
        .map(|option_id| PermissionDecision::Selected { option_id })
        .ok_or_else(|| {
            AcpError::PermissionFailed("agent supplied no allowing permission option".into())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> Vec<PermissionOption> {
        vec![
            PermissionOption {
                id: "allow_once".into(),
                label: None,
                kind: None,
            },
            PermissionOption {
                id: "allow_always".into(),
                label: None,
                kind: None,
            },
            PermissionOption {
                id: "reject".into(),
                label: None,
                kind: None,
            },
        ]
    }

    #[test]
    fn auto_uses_least_permissive_allow_and_bypass_broad() {
        assert_eq!(
            PermissionPolicy::Auto.choose(&opts()).unwrap(),
            PermissionDecision::Selected {
                option_id: "allow_once".into()
            }
        );
        assert_eq!(
            PermissionPolicy::Bypass.choose(&opts()).unwrap(),
            PermissionDecision::Selected {
                option_id: "allow_always".into()
            }
        );
        let reversed: Vec<_> = opts().into_iter().rev().collect();
        assert_eq!(
            PermissionPolicy::Auto.choose(&reversed).unwrap(),
            PermissionDecision::Selected {
                option_id: "allow_once".into()
            }
        );
    }

    #[test]
    fn no_allow_is_safe_failure() {
        let reject = [PermissionOption {
            id: "reject".into(),
            label: Some("Deny".into()),
            kind: None,
        }];
        assert!(PermissionPolicy::Auto.choose(&reject).is_err());
    }

    #[test]
    fn kind_precedence_prevents_auto_from_picking_allow_always_with_once_in_label() {
        let options = [
            PermissionOption {
                id: "opt_always".into(),
                label: Some("Allow always (confirm once)".into()),
                kind: Some("allow_always".into()),
            },
            PermissionOption {
                id: "opt_once".into(),
                label: Some("Allow this time".into()),
                kind: Some("allow_once".into()),
            },
        ];
        assert_eq!(
            PermissionPolicy::Auto.choose(&options).unwrap(),
            PermissionDecision::Selected {
                option_id: "opt_once".into()
            }
        );
        assert_eq!(
            PermissionPolicy::Bypass.choose(&options).unwrap(),
            PermissionDecision::Selected {
                option_id: "opt_always".into()
            }
        );
    }

    #[test]
    fn negative_wording_is_rejected_and_always_is_first_match_wins() {
        let negative_only = [
            PermissionOption {
                id: "disallow".into(),
                label: Some("Disallow".into()),
                kind: None,
            },
            PermissionOption {
                id: "cancel_once".into(),
                label: Some("Cancel once".into()),
                kind: None,
            },
            PermissionOption {
                id: "refuse_always".into(),
                label: Some("Refuse always".into()),
                kind: None,
            },
        ];
        assert!(PermissionPolicy::Auto.choose(&negative_only).is_err());
        assert!(PermissionPolicy::Bypass.choose(&negative_only).is_err());

        let two_always = [
            PermissionOption {
                id: "first_always".into(),
                label: Some("Allow always (session)".into()),
                kind: Some("allow_always".into()),
            },
            PermissionOption {
                id: "second_always".into(),
                label: Some("Allow always (global)".into()),
                kind: Some("allow_always".into()),
            },
        ];
        assert_eq!(
            PermissionPolicy::Bypass.choose(&two_always).unwrap(),
            PermissionDecision::Selected {
                option_id: "first_always".into()
            }
        );
    }

    #[test]
    fn negated_allow_wording_and_camel_case_are_classified_safely() {
        let negated = [
            PermissionOption {
                id: "dont_allow".into(),
                label: Some("Don't allow".into()),
                kind: None,
            },
            PermissionOption {
                id: "do_not_allow_once".into(),
                label: Some("Do not allow once".into()),
                kind: None,
            },
            PermissionOption {
                id: "cannot_allow".into(),
                label: Some("Cannot allow".into()),
                kind: None,
            },
            PermissionOption {
                id: "wontAllow".into(),
                label: Some("Won't allow".into()),
                kind: None,
            },
            PermissionOption {
                id: "doNotAllow".into(),
                label: None,
                kind: None,
            },
            PermissionOption {
                id: "rejectOnce".into(),
                label: None,
                kind: None,
            },
        ];
        assert!(PermissionPolicy::Auto.choose(&negated).is_err());
        assert!(PermissionPolicy::Bypass.choose(&negated).is_err());

        let camel_case = [
            PermissionOption {
                id: "allowAlways".into(),
                label: None,
                kind: None,
            },
            PermissionOption {
                id: "allowOnce".into(),
                label: None,
                kind: None,
            },
        ];
        assert_eq!(
            PermissionPolicy::Auto.choose(&camel_case).unwrap(),
            PermissionDecision::Selected {
                option_id: "allowOnce".into()
            }
        );
        assert_eq!(
            PermissionPolicy::Bypass.choose(&camel_case).unwrap(),
            PermissionDecision::Selected {
                option_id: "allowAlways".into()
            }
        );
    }

    #[test]
    fn auto_never_upgrades_to_allow_always_when_no_narrow_option_exists() {
        let always_only = [
            PermissionOption {
                id: "opt_always".into(),
                label: Some("Allow always".into()),
                kind: Some("allow_always".into()),
            },
            PermissionOption {
                id: "opt_deny".into(),
                label: Some("Deny".into()),
                kind: Some("reject_once".into()),
            },
        ];
        assert!(PermissionPolicy::Auto.choose(&always_only).is_err());
        assert_eq!(
            PermissionPolicy::Bypass.choose(&always_only).unwrap(),
            PermissionDecision::Selected {
                option_id: "opt_always".into()
            }
        );
    }
}
