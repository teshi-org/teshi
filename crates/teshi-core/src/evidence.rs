//! Borrowed views of runner v1 events shared by native and browser inspectors.
//! Payloads stay in their original records until a section is explicitly opened.

use crate::{AssertOutcome, HttpExchange};
use serde::Serialize;
use serde_json::Value;

/// A runner-reported attachment. Resolve the path against the evidence root before opening.
#[derive(Debug, Clone, Serialize)]
pub struct RunAttachment {
    pub kind: String,
    pub path: String,
    /// Gherkin step correlation id when the runner attributed the artifact.
    ///
    /// Missing means case-level evidence, which Run Details shows for every
    /// step of that case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
}

/// Structured measurement or threshold assertion emitted by a runner (`metric` event).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunMetric {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    pub name: String,
    pub value: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passed: Option<bool>,
}

impl RunMetric {
    /// Formats `value` (and optional `unit`) for human-readable displays.
    #[must_use]
    pub fn formatted_value(&self) -> String {
        let raw = match &self.value {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Null => "null".to_string(),
            other => other.to_string(),
        };
        match self.unit.as_deref().filter(|unit| !unit.is_empty()) {
            Some(unit) => format!("{raw} {unit}"),
            None => raw,
        }
    }

    /// Formats a compact one-line summary for `--progress` and clipboard copy.
    #[must_use]
    pub fn format_summary(&self) -> String {
        let mut out = format!("{} = {}", self.name, self.formatted_value());
        if let Some(expected) = self.expected.as_deref().filter(|s| !s.is_empty()) {
            out.push_str(&format!(" (expected {expected})"));
        }
        out
    }

    /// Parses a `metric` protocol event payload.
    pub fn from_event(value: &serde_json::Value) -> Option<Self> {
        let name = value
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())?
            .to_string();
        let metric_value = value.get("value")?.clone();
        let step_id = value
            .get("step_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let unit = value
            .get("unit")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let expected = value
            .get("expected")
            .or_else(|| value.get("threshold"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let passed = value.get("passed").and_then(|v| v.as_bool());
        Some(Self {
            step_id,
            name,
            value: metric_value,
            unit,
            expected,
            passed,
        })
    }
}

/// A log retains its scope across streaming, batching and replay.
#[derive(Debug, Clone, PartialEq)]
pub struct RunLog {
    pub step_id: Option<String>,
    pub message: String,
}

impl From<&str> for RunLog {
    fn from(message: &str) -> Self {
        Self {
            step_id: None,
            message: message.into(),
        }
    }
}

/// Case evidence stays visible on each step. Without a resolved step, show all evidence.
#[must_use]
pub fn visible_on_step(scope: Option<&str>, selected: Option<&str>) -> bool {
    scope.zip(selected).is_none_or(|(a, b)| a == b)
}

/// A public, runner-defined operation. Only accepted after an explicit redaction declaration.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RunnerEvidence {
    pub id: String,
    pub case_id: String,
    /// Optional id of the owning operation in the same case and run.
    pub parent_id: Option<String>,
    pub step_id: Option<String>,
    pub kind: String,
    pub title: String,
    pub summary: Option<String>,
    pub status: Option<String>,
    pub duration_ms: Option<u64>,
    pub redacted: bool,
    pub sections: Vec<RunnerSection>,
}

/// A section has exactly one inline value or run-relative file reference.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RunnerSection {
    pub title: String,
    pub format: String,
    #[serde(default)]
    pub data: Value,
    pub source: Option<FileSource>,
}

/// A reference is inert until the local inspector resolves it against the host run ID.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct FileSource {
    #[serde(rename = "type")]
    pub kind: String,
    pub path: String,
    pub size_bytes: Option<u64>,
}

/// Use the same portable relative path syntax on all hosts.
#[must_use]
pub fn valid_source_path(path: &str) -> bool {
    let Some((dir, rest)) = path.split_once('/') else {
        return false;
    };
    matches!(dir, "payloads" | "images" | "files" | "logs")
        && path.len() <= 1024
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && rest
            .split('/')
            .all(|part| !part.is_empty() && !part.ends_with(['.', ' ']))
}

fn label(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
}

impl RunnerEvidence {
    /// Validate wire records on both live and replay paths, including old or edited manifests.
    #[must_use]
    pub fn from_event(event: &Value) -> Option<Self> {
        if event["type"] != "evidence" || event["redacted"] != true {
            return None;
        }
        let sections = event["sections"].as_array()?;
        if !(1..=64).contains(&sections.len()) {
            return None;
        }
        let item: Self = serde::Deserialize::deserialize(event).ok()?;
        ([&item.id, &item.case_id, &item.kind, &item.title]
            .into_iter()
            .all(|s| label(s))
            && item.kind.len() <= 64
            && item.parent_id.as_deref().is_none_or(label)
            && item.step_id.as_deref().is_none_or(label)
            && item.status.as_deref().is_none_or(label)
            && item.summary.as_deref().is_none_or(label)
            && item.sections.iter().zip(sections).all(|(s, raw)| {
                label(&s.title)
                    && label(&s.format)
                    && match &s.source {
                        Some(src) => {
                            raw.get("data").is_none()
                                && src.kind == "file"
                                && valid_source_path(&src.path)
                        }
                        None => {
                            raw.get("data").is_some()
                                && raw.get("source").is_none()
                                && s.valid_data(&s.data)
                        }
                    }
            }))
        .then_some(item)
    }

    /// Inline checks can signal failure even when the runner omitted the overall status.
    #[must_use]
    pub fn failed(&self) -> bool {
        matches!(self.status.as_deref(), Some("failed" | "error"))
            || self.sections.iter().any(|s| match s.format.as_str() {
                "metric" => s.data["passed"] == false,
                "assertions" => s
                    .data
                    .as_array()
                    .is_some_and(|a| a.iter().any(|i| i["passed"] == false)),
                _ => false,
            })
    }
}

impl RunnerSection {
    fn valid_data(&self, data: &Value) -> bool {
        match self.format.as_str() {
            "image" | "file" => false,
            "text" | "code" => data.is_string(),
            "key_value" => data.is_object(),
            "metric" => RunMetric::from_event(data).is_some(),
            "assertions" => data.as_array().is_some_and(|a| {
                a.iter()
                    .all(|i| i["passed"].is_boolean() && i["name"].as_str().is_some_and(label))
            }),
            _ => true,
        }
    }

    /// Format a UTF-8 file after a bounded local read. Binary references remain metadata.
    #[must_use]
    pub fn file_text(&self, text: String) -> Option<String> {
        match self.format.as_str() {
            "json" | "key_value" | "metric" | "assertions" => {
                let data = serde_json::from_str(&text).ok()?;
                self.valid_data(&data).then(|| self.render(&data))
            }
            "image" | "file" => None,
            _ => Some(text),
        }
    }

    fn render(&self, data: &Value) -> String {
        match self.format.as_str() {
            "metric" => RunMetric::from_event(data)
                .map(|m| m.format_summary())
                .unwrap_or_default(),
            "assertions" => serde_json::from_value::<Vec<AssertOutcome>>(data.clone())
                .unwrap_or_default()
                .iter()
                .map(assertion_text)
                .collect::<Vec<_>>()
                .join("\n"),
            "json" | "key_value" => format!("{data:#}"),
            _ => data
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{data:#}")),
        }
    }
}

/// The set of content types a client can inspect without executing runner code.
#[derive(Clone, Copy)]
pub enum SectionContent<'a> {
    Text(&'a str),
    KeyValue(&'a Value),
    Json(&'a Value),
    Assertions(&'a [AssertOutcome]),
    Metric(&'a RunMetric),
    Attachment(&'a str),
    Custom(&'a RunnerSection),
}

/// One independently inspectable part of an operation.
pub struct Section<'a> {
    pub title: &'a str,
    pub content: SectionContent<'a>,
}

/// Human-readable comparison that preserves the distinction between operands and a result.
#[must_use]
pub fn assertion_text(item: &AssertOutcome) -> String {
    let mut text = format!("{} {}", if item.passed { "✓" } else { "✗" }, item.name);
    for (name, value) in [
        ("expected", item.expected.as_ref()),
        ("actual", item.actual.as_ref()),
        ("value", (!item.value.is_null()).then_some(&item.value)),
    ] {
        if let Some(value) = value {
            text.push_str(&format!(" · {name} {value}"));
        }
    }
    text
}

impl Section<'_> {
    /// Materialize only the requested section for full inspection or copying.
    #[must_use]
    pub fn text(&self) -> String {
        match self.content {
            SectionContent::Text(s) | SectionContent::Attachment(s) => s.to_owned(),
            SectionContent::KeyValue(data) | SectionContent::Json(data) => {
                serde_json::to_string_pretty(data).unwrap_or_default()
            }
            SectionContent::Assertions(items) => items
                .iter()
                .map(assertion_text)
                .collect::<Vec<_>>()
                .join("\n"),
            SectionContent::Metric(metric) => metric.format_summary(),
            SectionContent::Custom(s) => match &s.source {
                Some(src) => match src.size_bytes {
                    Some(n) => format!("{} · {n} bytes", src.path),
                    None => src.path.clone(),
                },
                None => s.render(&s.data),
            },
        }
    }
}

/// View of one v1 record. The enclosing case owns identity and ordering.
pub struct Evidence<'a> {
    pub title: String,
    pub step_id: Option<&'a str>,
    pub failed: bool,
    pub sections: Vec<Section<'a>>,
}

impl<'a> Evidence<'a> {
    /// Project a validated external record without resolving files or invoking plugins.
    #[must_use]
    pub fn custom(item: &'a RunnerEvidence) -> Self {
        let mut title = format!("{} · {}", item.kind, item.title);
        if let Some(status) = &item.status {
            title.push_str(&format!(" · {status}"));
        }
        if let Some(ms) = item.duration_ms {
            title.push_str(&format!(" · {ms} ms"));
        }
        Self {
            title,
            step_id: item.step_id.as_deref(),
            failed: item.failed(),
            sections: item
                .sections
                .iter()
                .map(|s| Section {
                    title: &s.title,
                    content: SectionContent::Custom(s),
                })
                .collect(),
        }
    }

    /// HTTP transport status is descriptive. Only an explicit assertion can judge a check.
    #[must_use]
    pub fn http(ex: &'a HttpExchange) -> Self {
        let mut title = format!("{} {}", ex.method, ex.url);
        if let Some(status) = ex.status {
            title.push_str(&format!(" · {status}"));
        }
        if let Some(ms) = ex.duration_ms {
            title.push_str(&format!(" · {ms} ms"));
        }
        let sections = Self::http_sections(ex).collect();
        Self {
            title,
            step_id: ex.step_id.as_deref(),
            failed: ex.asserts.iter().any(|item| !item.passed),
            sections,
        }
    }

    /// Stable order for numbered fold controls and full-screen navigation.
    /// Iterate without allocating titles for offscreen cards.
    pub fn http_sections(ex: &'a HttpExchange) -> impl Iterator<Item = Section<'a>> {
        use SectionContent::*;
        [
            Some(("Request headers", KeyValue(&ex.request_headers))),
            Some(("Request body", Json(&ex.request_body))),
            Some(("Response headers", KeyValue(&ex.response_headers))),
            Some(("Response body", Json(&ex.response_body))),
            (!ex.asserts.is_empty()).then_some(("Assertions", Assertions(&ex.asserts))),
            (!ex.extract.is_null() && !ex.extract.as_object().is_some_and(|obj| obj.is_empty()))
                .then_some(("Extract", Json(&ex.extract))),
            (!ex.template.is_empty()).then_some(("Template", Text(&ex.template))),
        ]
        .into_iter()
        .flatten()
        .map(|(title, content)| Section { title, content })
    }

    /// Project a numeric or structured measurement without losing the check outcome.
    #[must_use]
    pub fn metric(metric: &'a RunMetric) -> Self {
        Self {
            title: metric.format_summary(),
            step_id: metric.step_id.as_deref(),
            failed: metric.passed == Some(false),
            sections: vec![Section {
                title: "Metric",
                content: SectionContent::Metric(metric),
            }],
        }
    }

    /// Project a scoped log message.
    #[must_use]
    pub fn log(step_id: Option<&'a str>, message: &'a str) -> Self {
        Self {
            title: "Log".into(),
            step_id,
            failed: false,
            sections: vec![Section {
                title: "Log",
                content: SectionContent::Text(message),
            }],
        }
    }

    /// Project a screenshot or other attachment as a reference, without reading files.
    #[must_use]
    pub fn attachment(step_id: Option<&'a str>, kind: &str, path: &'a str) -> Self {
        Self {
            title: kind.to_string(),
            step_id,
            failed: false,
            sections: vec![Section {
                title: "File",
                content: SectionContent::Attachment(path),
            }],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn custom_sections_are_public_typed_and_inert() {
        let mut event = json!({"type":"evidence","redacted":true,"case_id":"c","id":"cmd","title":"Check","kind":"tool.cli","sections":[
            {"format":"assertions","title":"Checks","data":[{"name":"exit","passed":false,"expected":0,"actual":1}]},
            {"format":"vendor","title":"Unknown","data":{"safe":true}},
            {"format":"metric","title":"Time","data":{"name":"cost","value":3,"unit":"ms"}},
            {"format":"code","title":"Command","data":"echo test"},
            {"format":"json","title":"Payload","source":{"type":"file","path":"payloads/result.json"}}
        ]});
        let item = RunnerEvidence::from_event(&event).unwrap();
        let view = Evidence::custom(&item);
        assert!(view.failed);
        assert!(view.sections[0].text().contains("expected 0 · actual 1"));
        assert!(view.sections[1].text().contains("\"safe\": true"));
        assert_eq!(view.sections[2].text(), "cost = 3 ms");
        assert_eq!(view.sections[3].text(), "echo test");
        assert_eq!(view.sections[4].text(), "payloads/result.json");
        assert!(item.sections[4].file_text("invalid".into()).is_none());
        event["sections"][4]["data"] = json!("ambiguous");
        assert!(RunnerEvidence::from_event(&event).is_none());
        for path in [
            "../a",
            "payloads/../a",
            "/files/a",
            "C:/files/a",
            "files//x",
            "logs/a:b",
            "logs/.. /x",
            "images/a\\b",
            "run.json",
        ] {
            assert!(!valid_source_path(path), "{path}");
        }
    }

    #[test]
    fn transport_status_does_not_judge_the_test() {
        let ex = HttpExchange::from_value(&json!({"exchange_id":"x","status":401,
            "asserts":[{"name":"rejected","passed":true,"value":true}]}))
        .unwrap();
        let evidence = Evidence::http(&ex);
        assert!(!evidence.failed);
        assert_eq!(evidence.sections[4].text(), "✓ rejected · value true");
    }

    #[test]
    fn projects_structured_comparisons_and_non_http_records() {
        let ex = HttpExchange::from_value(&json!({"exchange_id":"x","status":200,
            "asserts":[{"name":"rows","passed":false,"expected":3,"actual":2}]}))
        .unwrap();
        let evidence = Evidence::http(&ex);
        assert!(evidence.failed);
        assert_eq!(
            evidence.sections[4].text(),
            "✗ rows · expected 3 · actual 2"
        );
        let metric = RunMetric::from_event(
            &json!({"name":"cards","value":51,"threshold":"<= 48","passed":false}),
        )
        .unwrap();
        assert!(Evidence::metric(&metric).failed);
        assert_eq!(
            Evidence::attachment(None, "nunit", "report.xml").sections[0].text(),
            "report.xml"
        );
    }
}
