//! Gherkin multi-language keyword support.
//!
//! Loads the Cucumber Gherkin languages JSON and provides
//! per-language keyword lookup and normalisation.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

/// Normalised step keyword type, independent of language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepKeywordType {
    Given,
    When,
    Then,
    And,
    But,
}

/// Structural Gherkin keyword type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructuralType {
    Feature,
    Background,
    Scenario,
    ScenarioOutline,
    Examples,
    Rule,
}

// ── Raw deserialisation ──────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct RawLanguage {
    name: String,
    native: String,
    feature: Vec<String>,
    background: Vec<String>,
    scenario: Vec<String>,
    #[serde(rename = "scenarioOutline")]
    scenario_outline: Vec<String>,
    examples: Vec<String>,
    given: Vec<String>,
    when: Vec<String>,
    then: Vec<String>,
    and: Vec<String>,
    but: Vec<String>,
    #[serde(default)]
    rule: Vec<String>,
}

// ── Compiled language ────────────────────────────────────────────────────────

/// A single Gherkin language with pre-built lookup maps.
#[derive(Debug, Clone)]
pub struct GherkinLanguage {
    /// Language code (e.g. "en", "zh-CN").
    #[allow(dead_code)]
    pub code: String,
    /// Language name in English.
    #[allow(dead_code)]
    pub name: String,
    /// Language name in its own script.
    #[allow(dead_code)]
    pub native: String,
    /// Maps any step keyword string → StepKeywordType.
    step_map: HashMap<String, StepKeywordType>,
    /// Maps any structural keyword (including the trailing colon, e.g. "功能:") → StructuralType.
    structural_map: HashMap<String, StructuralType>,
    /// All step keyword strings in insertion order (given, when, then, and, but).
    step_keywords: Vec<String>,
    /// Step keywords sorted longest-first with `(keyword, type, allows_no_space)`
    /// based on whether the upstream Cucumber dialect entry omits a trailing space.
    dialect_step_keywords: Vec<(String, StepKeywordType, bool)>,
    /// All structural keyword+":" strings.
    structural_keywords: Vec<String>,
    /// Primary keyword text for each step type (first entry).
    primary_step: [String; 5],
}

impl GherkinLanguage {
    fn from_raw(code: &str, raw: RawLanguage) -> Self {
        let mut step_map: HashMap<String, StepKeywordType> = HashMap::new();
        let mut step_keywords: Vec<String> = Vec::new();
        let mut no_space_map: HashMap<String, bool> = HashMap::new();

        fn push_keywords(
            map: &mut HashMap<String, StepKeywordType>,
            list: &mut Vec<String>,
            no_space: &mut HashMap<String, bool>,
            kw: &[String],
            ty: StepKeywordType,
        ) {
            for s in kw {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    let key = trimmed.to_string();
                    let allows_no_space = !s.ends_with(char::is_whitespace);
                    map.entry(key.clone()).or_insert(ty);
                    no_space
                        .entry(key.clone())
                        .and_modify(|flag| *flag |= allows_no_space)
                        .or_insert(allows_no_space);
                    if !list.contains(&key) {
                        list.push(key);
                    }
                }
            }
        }

        push_keywords(
            &mut step_map,
            &mut step_keywords,
            &mut no_space_map,
            &raw.given,
            StepKeywordType::Given,
        );
        push_keywords(
            &mut step_map,
            &mut step_keywords,
            &mut no_space_map,
            &raw.when,
            StepKeywordType::When,
        );
        push_keywords(
            &mut step_map,
            &mut step_keywords,
            &mut no_space_map,
            &raw.then,
            StepKeywordType::Then,
        );
        push_keywords(
            &mut step_map,
            &mut step_keywords,
            &mut no_space_map,
            &raw.and,
            StepKeywordType::And,
        );
        push_keywords(
            &mut step_map,
            &mut step_keywords,
            &mut no_space_map,
            &raw.but,
            StepKeywordType::But,
        );

        let mut dialect_step_keywords: Vec<(String, StepKeywordType, bool)> = step_keywords
            .iter()
            .map(|kw| {
                (
                    kw.clone(),
                    step_map[kw],
                    no_space_map.get(kw).copied().unwrap_or(false),
                )
            })
            .collect();
        dialect_step_keywords.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));

        let primary_step = [
            raw.given
                .iter()
                .find(|s| s.trim() != "*")
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
            raw.when
                .iter()
                .find(|s| s.trim() != "*")
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
            raw.then
                .iter()
                .find(|s| s.trim() != "*")
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
            raw.and
                .iter()
                .find(|s| s.trim() != "*")
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
            raw.but
                .iter()
                .find(|s| s.trim() != "*")
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
        ];

        let mut structural_map: HashMap<String, StructuralType> = HashMap::new();
        let mut structural_keywords: Vec<String> = Vec::new();

        fn push_structural(
            map: &mut HashMap<String, StructuralType>,
            list: &mut Vec<String>,
            kw: &[String],
            ty: StructuralType,
        ) {
            for s in kw {
                let with_colon = format!("{}:", s.trim());
                map.insert(with_colon.clone(), ty);
                if !list.contains(&with_colon) {
                    list.push(with_colon);
                }
            }
        }

        push_structural(
            &mut structural_map,
            &mut structural_keywords,
            &raw.feature,
            StructuralType::Feature,
        );
        push_structural(
            &mut structural_map,
            &mut structural_keywords,
            &raw.background,
            StructuralType::Background,
        );
        push_structural(
            &mut structural_map,
            &mut structural_keywords,
            &raw.scenario,
            StructuralType::Scenario,
        );
        push_structural(
            &mut structural_map,
            &mut structural_keywords,
            &raw.scenario_outline,
            StructuralType::ScenarioOutline,
        );
        push_structural(
            &mut structural_map,
            &mut structural_keywords,
            &raw.examples,
            StructuralType::Examples,
        );
        push_structural(
            &mut structural_map,
            &mut structural_keywords,
            &raw.rule,
            StructuralType::Rule,
        );

        Self {
            code: code.to_string(),
            name: raw.name,
            native: raw.native,
            step_map,
            structural_map,
            step_keywords,
            dialect_step_keywords,
            structural_keywords,
            primary_step,
        }
    }

    // ── Public API ─────────────────────────────────────────────────────────

    /// Look up a step keyword string → its normalised type.
    #[allow(dead_code)]
    pub fn classify_step(&self, word: &str) -> Option<StepKeywordType> {
        self.step_map.get(word).copied()
    }

    /// Check if `trimmed` starts with any step keyword; returns the keyword text
    /// and its type.  The returned keyword text is the exact prefix matched
    /// (preserving the trailing space in the JSON if any).
    pub fn match_step_prefix<'a>(&self, trimmed: &'a str) -> Option<(&'a str, StepKeywordType)> {
        for kw in &self.step_keywords {
            if let Some(rest) = trimmed.strip_prefix(kw.as_str())
                && (rest.is_empty() || rest.chars().next().is_some_and(Self::is_step_separator))
            {
                let matched_len = trimmed.len() - rest.len();
                return Some((&trimmed[..matched_len], self.step_map[kw]));
            }
        }
        None
    }

    /// Check if `trimmed` starts with any step keyword according to dialect
    /// spacing rules (keywords without a trailing space in `gherkin-languages.json`,
    /// such as Chinese `假如`, Japanese `前提`, and French `Lorsqu'`, match even
    /// without a following space).
    pub fn match_dialect_step_prefix<'a>(
        &self,
        trimmed: &'a str,
    ) -> Option<(&'a str, StepKeywordType)> {
        for (kw, ty, allows_no_space) in &self.dialect_step_keywords {
            if let Some(rest) = trimmed.strip_prefix(kw.as_str())
                && (*allows_no_space
                    || rest.is_empty()
                    || rest.chars().next().is_some_and(Self::is_step_separator))
            {
                let matched_len = trimmed.len() - rest.len();
                return Some((&trimmed[..matched_len], *ty));
            }
        }
        None
    }

    /// ASCII or ideographic space between a step keyword and the step body.
    fn is_step_separator(c: char) -> bool {
        matches!(c, ' ' | '\u{3000}')
    }

    /// Iterate all step keyword strings (useful for picker UI).
    pub fn all_step_keywords(&self) -> &[String] {
        &self.step_keywords
    }

    /// Primary display text for a step keyword type.
    pub fn primary_text(&self, ty: StepKeywordType) -> &str {
        // Prefer canonical English keyword if this language supports it
        let canonical = match ty {
            StepKeywordType::Given => "Given",
            StepKeywordType::When => "When",
            StepKeywordType::Then => "Then",
            StepKeywordType::And => "And",
            StepKeywordType::But => "But",
        };
        // Check if the canonical keyword exists in this language's step_map
        if self.step_map.contains_key(canonical) {
            return canonical;
        }
        let idx = ty as usize;
        if idx < 5 { &self.primary_step[idx] } else { "" }
    }

    /// Check if `trimmed` starts with a structural keyword + ":".
    ///
    /// Longer keywords are tried first so e.g. `Scenario Outline:` wins over `Scenario:`.
    pub fn match_structural_prefix<'a>(
        &self,
        trimmed: &'a str,
    ) -> Option<(&'a str, StructuralType)> {
        let mut keywords: Vec<&String> = self.structural_keywords.iter().collect();
        keywords.sort_by_key(|kw| std::cmp::Reverse(kw.len()));
        for kw in keywords {
            if let Some(rest) = trimmed.strip_prefix(kw.as_str())
                && (rest.is_empty() || rest.starts_with(' '))
            {
                let matched_len = trimmed.len() - rest.len();
                return Some((&trimmed[..matched_len], self.structural_map[kw]));
            }
        }
        None
    }

    /// All structural keyword + ":" strings.
    #[allow(dead_code)]
    pub fn all_structural_keywords(&self) -> &[String] {
        &self.structural_keywords
    }

    /// Returns the primary structural keyword + ":" for a type.
    pub fn primary_structural(&self, ty: StructuralType) -> &str {
        // Prefer canonical English keyword if this language supports it
        let canonical = match ty {
            StructuralType::Feature => "Feature:",
            StructuralType::Background => "Background:",
            StructuralType::Scenario => "Scenario:",
            StructuralType::ScenarioOutline => "Scenario Outline:",
            StructuralType::Examples => "Examples:",
            StructuralType::Rule => "Rule:",
        };
        if self.structural_map.contains_key(canonical) {
            return canonical;
        }
        // Fallback to first matching entry in structural_keywords
        self.structural_keywords
            .iter()
            .find(|k| self.structural_map.get(k.as_str()) == Some(&ty))
            .map(|s| s.as_str())
            .unwrap_or("")
    }

    /// Check whether `trimmed` is a step line (starts with any step keyword).
    pub fn is_step_line(&self, trimmed: &str) -> bool {
        self.match_step_prefix(trimmed).is_some()
    }

    /// Check whether `trimmed` is a structural header (starts with structural keyword+":").
    pub fn is_structural(&self, trimmed: &str) -> bool {
        self.match_structural_prefix(trimmed).is_some()
    }
}

// ── Language registry ────────────────────────────────────────────────────────

/// Holds all loaded Gherkin languages.
#[derive(Debug, Clone)]
pub struct GherkinLanguages {
    by_code: HashMap<String, GherkinLanguage>,
}

impl GherkinLanguages {
    /// Build from the embedded JSON data.
    pub fn from_embedded() -> Self {
        let json_str = include_str!("../../../data/gherkin-languages.json");
        let raw: HashMap<String, RawLanguage> = serde_json::from_str(json_str).unwrap_or_default();

        let mut by_code: HashMap<String, GherkinLanguage> = HashMap::new();
        for (code, raw_lang) in raw {
            let lang = GherkinLanguage::from_raw(&code, raw_lang);
            by_code.insert(code, lang);
        }

        // Ensure English always exists
        if !by_code.contains_key("en") {
            let eng = GherkinLanguage::from_raw(
                "en",
                RawLanguage {
                    name: "English".into(),
                    native: "English".into(),
                    feature: vec!["Feature".into()],
                    background: vec!["Background".into()],
                    scenario: vec!["Scenario".into()],
                    scenario_outline: vec!["Scenario Outline".into()],
                    examples: vec!["Examples".into()],
                    given: vec!["Given ".into()],
                    when: vec!["When ".into()],
                    then: vec!["Then ".into()],
                    and: vec!["And ".into()],
                    but: vec!["But ".into()],
                    rule: vec!["Rule".into()],
                },
            );
            by_code.insert("en".into(), eng);
        }

        Self { by_code }
    }

    /// Global singleton — initialised once from embedded JSON.
    pub fn global() -> &'static Self {
        static LANG: OnceLock<GherkinLanguages> = OnceLock::new();
        LANG.get_or_init(Self::from_embedded)
    }

    /// Look up a language by code (e.g. "zh-CN", "en"). Falls back to English.
    pub fn get(&self, code: &str) -> &GherkinLanguage {
        self.by_code.get(code).unwrap_or_else(|| {
            self.by_code
                .get("en")
                .expect("English language must always be present")
        })
    }

    /// Look up a language by exact or case/separator-insensitive code (e.g. `"zh_cn"` -> `"zh-CN"`).
    pub fn resolve(&self, code: &str) -> Option<&GherkinLanguage> {
        let trimmed = code.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(lang) = self.by_code.get(trimmed) {
            return Some(lang);
        }
        let normalized = trimmed.replace('_', "-");
        let mut codes: Vec<&String> = self.by_code.keys().collect();
        codes.sort();
        codes
            .into_iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(&normalized))
            .and_then(|key| self.by_code.get(key))
    }

    /// Check whether every non-empty step matches `lang` and at least one uses a non-`*` keyword.
    pub fn steps_match_language(&self, lang: &GherkinLanguage, steps: &[String]) -> bool {
        let mut saw_concrete = false;
        for step in steps {
            let trimmed = step.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((matched, _)) = lang.match_dialect_step_prefix(trimmed) else {
                return false;
            };
            if matched.trim() != "*" {
                saw_concrete = true;
            }
        }
        saw_concrete
    }

    /// Infer a non-English Gherkin language from step lines when English does not match.
    ///
    /// Checks `preferred_codes` before falling back to sorted language codes so ambiguous
    /// keywords (e.g. `假如` shared by `zh-CN` and `zh-TW`) resolve deterministically.
    pub fn infer_from_steps(
        &self,
        steps: &[String],
        preferred_codes: &[&str],
    ) -> Option<&GherkinLanguage> {
        if steps.iter().all(|s| s.trim().is_empty()) {
            return None;
        }
        if self.steps_match_language(self.get("en"), steps) {
            return Some(self.get("en"));
        }

        let mut ordered_codes: Vec<&str> = Vec::new();
        for &code in preferred_codes {
            if self.by_code.contains_key(code) && !ordered_codes.contains(&code) {
                ordered_codes.push(code);
            }
        }
        for default_pref in ["zh-CN", "zh-TW", "ja", "ko", "fr", "de", "es"] {
            if self.by_code.contains_key(default_pref) && !ordered_codes.contains(&default_pref) {
                ordered_codes.push(default_pref);
            }
        }
        let mut rest: Vec<&str> = self.by_code.keys().map(String::as_str).collect();
        rest.sort_unstable();
        for code in rest {
            if !ordered_codes.contains(&code) {
                ordered_codes.push(code);
            }
        }

        ordered_codes
            .into_iter()
            .filter_map(|code| self.by_code.get(code))
            .find(|lang| self.steps_match_language(lang, steps))
    }

    /// Detect the language code from feature file content (first line `# language: xx`).
    /// Returns "en" if no directive is found.
    pub fn detect_from_content(content: &str) -> &str {
        for line in content.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("# language:") {
                let code = rest.trim();
                if !code.is_empty() {
                    return Box::leak(code.to_string().into_boxed_str());
                }
            }
            if trimmed.starts_with('#') {
                continue;
            }
            break; // only check before the first non-comment line
        }
        "en"
    }
}

#[cfg(test)]
mod tests {
    use super::GherkinLanguages;

    #[test]
    fn resolve_handles_exact_case_and_separator_variants() {
        let langs = GherkinLanguages::global();
        assert_eq!(
            langs.resolve("zh-CN").map(|l| l.code.as_str()),
            Some("zh-CN")
        );
        assert_eq!(
            langs.resolve("zh-cn").map(|l| l.code.as_str()),
            Some("zh-CN")
        );
        assert_eq!(
            langs.resolve("zh_CN").map(|l| l.code.as_str()),
            Some("zh-CN")
        );
        assert_eq!(langs.resolve("en").map(|l| l.code.as_str()), Some("en"));
        assert!(langs.resolve("unknown-lang").is_none());
        assert!(langs.resolve("   ").is_none());
    }

    #[test]
    fn infer_from_steps_detects_chinese_and_english_deterministically() {
        let langs = GherkinLanguages::global();
        let zh_cn_only = vec![
            "假如 已打开工作区面板".to_string(),
            "当 点击新建".to_string(),
        ];
        assert_eq!(
            langs
                .infer_from_steps(&zh_cn_only, &["zh-TW"])
                .map(|l| l.code.as_str()),
            Some("zh-CN")
        );
        let shared_zh = vec!["假如 存在工作区".to_string()];
        assert_eq!(
            langs
                .infer_from_steps(&shared_zh, &[])
                .map(|l| l.code.as_str()),
            Some("zh-CN")
        );
        assert_eq!(
            langs
                .infer_from_steps(&shared_zh, &["zh-TW"])
                .map(|l| l.code.as_str()),
            Some("zh-TW")
        );
        let en_steps = vec!["Given a user".to_string(), "When they log in".to_string()];
        assert_eq!(
            langs
                .infer_from_steps(&en_steps, &["zh-CN"])
                .map(|l| l.code.as_str()),
            Some("en")
        );
        let wildcard_only = vec!["* something".to_string()];
        assert!(langs.infer_from_steps(&wildcard_only, &[]).is_none());

        // Official Gherkin dialects whose step keywords omit trailing spaces
        // (zh-CN, zh-TW, ja, fr elided apostrophe) must still infer cleanly.
        let zh_cn_no_space = vec!["假如用户已登录".to_string(), "当点击提交".to_string()];
        assert_eq!(
            langs
                .infer_from_steps(&zh_cn_no_space, &[])
                .map(|l| l.code.as_str()),
            Some("zh-CN")
        );
        let ja_no_space = vec![
            "前提ユーザーがログインしている".to_string(),
            "もしボタンを押す".to_string(),
        ];
        assert_eq!(
            langs
                .infer_from_steps(&ja_no_space, &[])
                .map(|l| l.code.as_str()),
            Some("ja")
        );
        let fr_elided = vec![
            "Sachant qu'un utilisateur existe".to_string(),
            "Lorsqu'il se connecte".to_string(),
            "Alors le tableau s'affiche".to_string(),
        ];
        assert_eq!(
            langs
                .infer_from_steps(&fr_elided, &[])
                .map(|l| l.code.as_str()),
            Some("fr")
        );
        // English keywords still require a space boundary.
        let en_no_space = vec!["Givena user".to_string()];
        assert!(langs.infer_from_steps(&en_no_space, &[]).is_none());
    }
}
