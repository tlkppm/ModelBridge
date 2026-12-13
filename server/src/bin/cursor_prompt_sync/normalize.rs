use std::{collections::BTreeSet, sync::OnceLock};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const RUNTIME_VARIABLES: &[&str] = &[
    "OPEN_FILES",
    "SELECTED_CONTEXT",
    "ACTION_CONTEXT",
    "TIMESTAMP",
    "USER_QUERY",
    "DEBUG_SERVER_ENDPOINT",
    "DEBUG_LOG_PATH",
    "DEBUG_SESSION_ID",
];

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DebugConfigSnapshot {
    pub log_path: String,
    pub server_endpoint: String,
    pub session_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SystemNormalization {
    pub candidate: String,
    pub model_placeholder_applied: bool,
    pub matched_model_phrase: Option<String>,
    pub warnings: Vec<String>,
    pub top_level_tags: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuntimeNormalization {
    pub candidate: String,
    pub valid: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub top_level_tags: Vec<String>,
}

pub fn normalize_line_endings(input: &str) -> String {
    input.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn ensure_trailing_newline(input: &str) -> String {
    let trimmed = input.trim_end_matches('\n');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}\n")
    }
}

pub fn normalize_system_prompt(raw: &str) -> SystemNormalization {
    let text = normalize_line_endings(raw);
    let top_level_tags = extract_xml_tags(&text);
    let mut warnings = Vec::new();
    let mut model_placeholder_applied = text.contains("{{FAKE_MODEL_NAME}}");
    let mut matched_model_phrase = None;

    let candidate = if model_placeholder_applied {
        text
    } else if let Some(caps) = powered_by_regex().captures(&text) {
        let prefix = caps.get(1).map_or("", |m| m.as_str());
        let phrase = caps.get(2).map_or("", |m| m.as_str()).trim().to_string();
        let suffix = caps.get(3).map_or("", |m| m.as_str());
        let trailing = caps.get(4).map_or("", |m| m.as_str());
        let full = caps.get(0).expect("full match");
        let mut replaced = String::with_capacity(text.len());
        replaced.push_str(&text[..full.start()]);
        replaced.push_str(prefix);
        replaced.push_str("{{FAKE_MODEL_NAME}}");
        replaced.push_str(suffix);
        replaced.push_str(trailing);
        replaced.push_str(&text[full.end()..]);
        model_placeholder_applied = true;
        matched_model_phrase = Some(phrase);
        replaced
    } else {
        warnings.push(
            "未检测到 powered by <model> 句式，请检查 prompt.candidate.md 开头是否需要手动替换为 {{FAKE_MODEL_NAME}}"
                .into(),
        );
        text
    };

    SystemNormalization {
        candidate: ensure_trailing_newline(&candidate),
        model_placeholder_applied,
        matched_model_phrase,
        warnings,
        top_level_tags,
    }
}

pub fn normalize_runtime_template(
    raw: &str,
    debug_config: Option<&DebugConfigSnapshot>,
) -> RuntimeNormalization {
    let mut text = normalize_line_endings(raw).trim().to_string();
    let top_level_tags = extract_xml_tags(&text);
    let mut warnings = Vec::new();

    let had_open_files = open_files_regex().is_match(&text);
    if had_open_files {
        text = open_files_regex()
            .replace_all(&text, "{{OPEN_FILES}}")
            .into_owned();
    }

    let had_selected_context = selected_context_regex().is_match(&text);
    if had_selected_context {
        text = selected_context_regex()
            .replace_all(&text, "{{SELECTED_CONTEXT}}")
            .into_owned();
    }

    if timestamp_regex().is_match(&text) {
        text = timestamp_regex()
            .replace_all(&text, "<timestamp>{{TIMESTAMP}}</timestamp>")
            .into_owned();
    }

    if user_query_regex().is_match(&text) {
        text = user_query_regex()
            .replace_all(&text, "<user_query>\n{{USER_QUERY}}\n</user_query>")
            .into_owned();
    }

    if let Some(debug) = debug_config {
        if !debug.server_endpoint.is_empty() {
            text = text.replace(&debug.server_endpoint, "{{DEBUG_SERVER_ENDPOINT}}");
        }
        if !debug.log_path.is_empty() {
            text = text.replace(&debug.log_path, "{{DEBUG_LOG_PATH}}");
        }
        if !debug.session_id.is_empty() {
            text = text.replace(&debug.session_id, "{{DEBUG_SESSION_ID}}");
        }
    } else {
        if debug_endpoint_regex().is_match(&text) {
            text = debug_endpoint_regex()
                .replace_all(&text, "{{DEBUG_SERVER_ENDPOINT}}")
                .into_owned();
            warnings.push(
                "未捕获 DebugModeConfig，已按正则将调试上报地址归一化为 {{DEBUG_SERVER_ENDPOINT}}"
                    .into(),
            );
        }
        if debug_log_path_regex().is_match(&text) {
            text = debug_log_path_regex()
                .replace_all(&text, "{{DEBUG_LOG_PATH}}")
                .into_owned();
            warnings.push(
                "未捕获 DebugModeConfig，已按正则将调试日志路径归一化为 {{DEBUG_LOG_PATH}}".into(),
            );
        }
    }

    let mut prefix = String::new();
    if !text.contains("{{OPEN_FILES}}") {
        prefix.push_str("{{OPEN_FILES}}");
    }
    if !text.contains("{{SELECTED_CONTEXT}}") {
        prefix.push_str("{{SELECTED_CONTEXT}}");
    }
    if !text.contains("{{ACTION_CONTEXT}}") {
        prefix.push_str("{{ACTION_CONTEXT}}");
    }
    if !prefix.is_empty() {
        let stripped = text
            .trim_start_matches("{{OPEN_FILES}}")
            .trim_start_matches("{{SELECTED_CONTEXT}}")
            .trim_start_matches("{{ACTION_CONTEXT}}")
            .trim_start_matches('\n');
        text =
            format!("{{{{OPEN_FILES}}}}{{{{SELECTED_CONTEXT}}}}{{{{ACTION_CONTEXT}}}}{stripped}");
    }

    let candidate = ensure_trailing_newline(&text);
    let errors = validate_runtime_candidate(&candidate);
    let valid = errors.is_empty();

    RuntimeNormalization {
        candidate,
        valid,
        errors,
        warnings,
        top_level_tags,
    }
}

pub fn validate_runtime_candidate(template: &str) -> Vec<String> {
    let mut errors = Vec::new();
    let expr = runtime_placeholder_regex();
    for caps in expr.captures_iter(template) {
        let name = &caps[1];
        if !RUNTIME_VARIABLES.contains(&name) {
            errors.push(format!(
                "runtime template contains unknown variable: {name}"
            ));
        }
    }
    for required in ["TIMESTAMP", "USER_QUERY"] {
        let token = format!("{{{{{required}}}}}");
        if !template.contains(&token) {
            errors.push(format!("runtime template is missing {token}"));
        }
    }
    let stripped = expr.replace_all(template, "");
    if stripped.contains("{{") || stripped.contains("}}") {
        errors.push("runtime template contains unmatched or non-variable {{ / }} braces".into());
    }
    errors
}

pub fn extract_xml_tags(text: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut ordered = Vec::new();
    for caps in xml_tag_regex().captures_iter(text) {
        let tag = caps[1].to_string();
        if seen.insert(tag.clone()) {
            ordered.push(tag);
        }
    }
    ordered
}

pub fn redact_message_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let is_image = map.get("type").and_then(Value::as_str) == Some("image");
            let mut next = serde_json::Map::with_capacity(map.len());
            for (key, val) in map {
                if is_image && key == "image" {
                    let len = val.as_str().map_or(0, str::len);
                    next.insert(
                        key.clone(),
                        Value::String(format!("[REDACTED_IMAGE_BASE64:{len} chars]")),
                    );
                } else {
                    next.insert(key.clone(), redact_message_json(val));
                }
            }
            Value::Object(next)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact_message_json).collect()),
        other => other.clone(),
    }
}

fn powered_by_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?mi)(powered by\s+)([^\r\n]+?)(\.)([ \t]|$)").expect("valid powered by regex")
    })
}

fn open_files_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?s)<open_and_recently_viewed_files>.*?</open_and_recently_viewed_files>\s*")
            .expect("valid open files regex")
    })
}

fn selected_context_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?s)<selected_context>.*?</selected_context>\s*")
            .expect("valid selected context regex")
    })
}

fn timestamp_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<timestamp>.*?</timestamp>").expect("valid timestamp regex"))
}

fn user_query_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?s)<user_query>.*?</user_query>").expect("valid user query regex")
    })
}

fn debug_endpoint_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"https?://(?:127\.0\.0\.1|localhost):\d+/ingest/[A-Za-z0-9._-]+")
            .expect("valid debug endpoint regex")
    })
}

fn debug_log_path_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:[A-Za-z]:[/\\]|/)[^\s<>`'\x22]*\.cursor[/\\]debug-[A-Za-z0-9._-]+\.log")
            .expect("valid debug log path regex")
    })
}

fn runtime_placeholder_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{([A-Z_]+)\}\}").expect("valid runtime placeholder regex"))
}

fn xml_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)^<([a-z][a-z0-9_]{1,48})>").expect("valid xml tag regex"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_system_prompt_model_placeholder() {
        let raw = "You are an AI coding assistant, powered by Claude 4.5 Sonnet. You operate in Cursor.\n\n<communication>\nHello\n</communication>";
        let result = normalize_system_prompt(raw);
        assert!(result.model_placeholder_applied);
        assert_eq!(
            result.matched_model_phrase.as_deref(),
            Some("Claude 4.5 Sonnet")
        );
        assert!(result
            .candidate
            .starts_with("You are an AI coding assistant, powered by {{FAKE_MODEL_NAME}}."));
        assert_eq!(result.top_level_tags, vec!["communication"]);

        let eol = "You are powered by GPT-5.2-codex.\nNext line.";
        let eol_result = normalize_system_prompt(eol);
        assert!(eol_result.model_placeholder_applied);
        assert_eq!(
            eol_result.matched_model_phrase.as_deref(),
            Some("GPT-5.2-codex")
        );
        assert_eq!(
            eol_result.candidate,
            "You are powered by {{FAKE_MODEL_NAME}}.\nNext line.\n"
        );
    }

    #[test]
    fn normalizes_runtime_template_and_debug_vars() {
        let raw = "<open_and_recently_viewed_files>\nfoo.rs\n</open_and_recently_viewed_files>\n<selected_context>\nbar\n</selected_context>\n<system_reminder>\nLog: C:\\repo\\.cursor\\debug-123.log\nURL: http://127.0.0.1:7242/ingest/abc\nID: sess-42\n</system_reminder>\n<timestamp>2026-12-12 10:00:00 UTC</timestamp>\n<user_query>\nfix bug\n</user_query>";
        let debug = DebugConfigSnapshot {
            log_path: r"C:\repo\.cursor\debug-123.log".into(),
            server_endpoint: "http://127.0.0.1:7242/ingest/abc".into(),
            session_id: "sess-42".into(),
        };
        let result = normalize_runtime_template(raw, Some(&debug));
        assert!(result.valid, "errors: {:?}", result.errors);
        assert!(result
            .candidate
            .starts_with("{{OPEN_FILES}}{{SELECTED_CONTEXT}}{{ACTION_CONTEXT}}<system_reminder>"));
        assert!(result.candidate.contains("{{DEBUG_LOG_PATH}}"));
        assert!(result.candidate.contains("{{DEBUG_SERVER_ENDPOINT}}"));
        assert!(result.candidate.contains("{{DEBUG_SESSION_ID}}"));
        assert!(result
            .candidate
            .contains("<timestamp>{{TIMESTAMP}}</timestamp>"));
        assert!(result
            .candidate
            .contains("<user_query>\n{{USER_QUERY}}\n</user_query>"));
    }

    #[test]
    fn detects_malformed_runtime_braces() {
        let raw = "<system_reminder>Keep {{foo}} literal</system_reminder>\n<timestamp>now</timestamp>\n<user_query>hi</user_query>";
        let result = normalize_runtime_template(raw, None);
        assert!(!result.valid);
        assert!(!result.errors.is_empty());
    }

    #[test]
    fn redacts_base64_images_in_messages() {
        let value = serde_json::json!({
            "role": "user",
            "content": [
                {"type": "text", "text": "look"},
                {"type": "image", "mimeType": "image/png", "image": "AAAA1234"}
            ]
        });
        let redacted = redact_message_json(&value);
        assert_eq!(redacted["content"][0]["text"], "look");
        assert_eq!(
            redacted["content"][1]["image"],
            "[REDACTED_IMAGE_BASE64:8 chars]"
        );
    }
}
