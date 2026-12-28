//! Render visible lines of pretty-printed JSON without parsing the entire body per frame.
use crate::theme;
use ratatui::text::{Line, Span};

/// JSON strings cannot contain literal newlines. Token boundaries are local to each line.
pub(crate) fn line(text: &str, skip: usize, width: usize) -> Line<'static> {
    let mut chars = text.chars().take(skip.saturating_add(width + 1)).peekable();
    let mut remaining = skip;
    let mut spans = Vec::new();
    while let Some(first) = chars.next() {
        let mut token = String::from(first);
        let color = match first {
            '"' => {
                let mut escaped = false;
                for c in chars.by_ref() {
                    token.push(c);
                    if c == '"' && !escaped {
                        break;
                    }
                    escaped = !escaped && c == '\\';
                }
                if chars.peek() == Some(&':') {
                    theme::INFO
                } else {
                    theme::SUCCESS
                }
            }
            '-' | '0'..='9' => {
                while let Some(c) =
                    chars.next_if(|c| matches!(c, '0'..='9' | '-' | '+' | '.' | 'E' | 'e'))
                {
                    token.push(c);
                }
                theme::WARNING
            }
            'a'..='z' => {
                while let Some(c) = chars.next_if(char::is_ascii_lowercase) {
                    token.push(c);
                }
                if first == 'n' {
                    theme::MUTED
                } else {
                    theme::PRIMARY
                }
            }
            _ => theme::MUTED,
        };
        let len = token.chars().count();
        if remaining < len {
            if remaining > 0 {
                token = token.chars().skip(remaining).collect();
            }
            spans.push(Span::styled(token, color));
        }
        remaining = remaining.saturating_sub(len);
    }
    Line::from(spans)
}

#[test]
fn colors_escaped_strings_and_preserves_text_when_panned() {
    let text = r#"  "key": ["a\"b", -2.5e+3, true, null]"#;
    let rendered = line(text, 0, 80);
    assert_eq!(rendered.to_string(), text);
    for (token, color) in [
        (r#""key""#, theme::INFO),
        (r#""a\"b""#, theme::SUCCESS),
        ("-2.5e+3", theme::WARNING),
        ("true", theme::PRIMARY),
        ("null", theme::MUTED),
    ] {
        assert!(
            rendered
                .spans
                .iter()
                .any(|span| span.content == token && span.style.fg == Some(color))
        );
    }
    assert_eq!(line(text, 11, 80).to_string(), &text[11..]);
}
