use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

const MAX_MESSAGE_CHARS: usize = 600;

pub(super) fn message(value: &Value) -> Option<&str> {
    [
        "/error/message",
        "/response/error/message",
        "/error/detail",
        "/error/description",
        "/message",
        "/error_description",
        "/detail",
        "/detail/0/msg",
        "/error",
        "/response/error",
        "/error/code",
        "/response/error/code",
        "/code",
        "/error/type",
    ]
    .iter()
    .filter_map(|path| value.pointer(path).and_then(Value::as_str))
    .chain(value.as_str())
    .map(str::trim)
    .find(|text| !text.is_empty())
}

pub(crate) fn safe_message(raw: &str) -> String {
    static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r#"(?ix)\b(?:proxy-authorization|authorization|set-cookie|cookie|password|client[_-]?secret|(?:x-)?api[_\x20-]?key|(?:access|refresh|id)[_-]?token|token|session[_-]?id|request[_-]?id|trace[_-]?id|prompt|request[_-]?body|headers)\b[\x20\t'\"]*[:=][^\r\n]*"#,
            r#"|\b(?:bearer|basic)\s+[^\s,;]+|\b(?:sk-|ghp_|github_pat_|eyJ|AIza)[\w.*/+=-]+"#,
            r#"|(?:[a-z][\w+.-]*://|command:|javascript:|data:|file:)[^\s]+"#,
            r#"|[\w.+-]+@[\w.-]+\.[a-z]{2,}|\b[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\b"#,
            r#"|[a-z0-9_+/=.-]{40,}"#,
        ))
        .expect("valid upstream redaction pattern")
    });
    let text = raw.trim();
    if text.is_empty() || text.starts_with('<') {
        return "Upstream returned no readable error message".into();
    }
    let mut text = PRIVATE.replace_all(text, "[REDACTED]").into_owned();
    if let Some(index) = text.find(['{', '<']) {
        text.truncate(index);
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return "Upstream returned no readable error message".into();
    }
    let mut safe: String = text
        .chars()
        .filter(|ch| !ch.is_control())
        .take(MAX_MESSAGE_CHARS)
        .collect();
    if safe.len() < text.len() {
        safe.push_str("...");
    }
    safe
}

pub(super) fn plain_message(raw: &str) -> String {
    if let Some(index) = raw.find('{') {
        if let Ok(value) = serde_json::from_str::<Value>(&raw[index..]) {
            let detail = message(&value).unwrap_or("Upstream returned no readable error message");
            return safe_message(&format!("{}{detail}", &raw[..index]));
        }
    }
    safe_message(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProviderFailure;

    #[test]
    fn nested_message_omits_unrelated_fields_and_private_data() {
        let body = serde_json::json!({
            "response": {"error": {"message":"额度不足 https://example.invalid/?private=discarded\nAuthorization: discarded", "code":"insufficient_quota"}},
            "request": {"input": "discarded"}, "trace": "discarded"
        });
        let failure = ProviderFailure::http("Responses", 429, &body.to_string());
        assert!(failure.message.contains("429"));
        assert!(failure.message.contains("额度不足"));
        assert!(!failure.message.contains("discarded"));
        assert!(!failure.retryable);
        assert_eq!(failure.code.as_deref(), Some("insufficient_quota"));
    }

    #[test]
    fn upstream_text_is_bounded_and_does_not_embed_links_or_markup() {
        for text in [
            "bad key: Bearer discarded",
            "invalid [link](command:discarded)",
            "<html>discarded</html>",
            "bad response Cookie: discarded",
            "data:image/png;base64,discarded",
            "invalid API key: discarded",
        ] {
            assert!(!safe_message(text).contains("discarded"));
        }
        let long = safe_message(&"限流".repeat(600));
        assert_eq!(long.chars().count(), MAX_MESSAGE_CHARS + 3);
        assert_eq!(
            plain_message(r#"plugin: {"error":"busy","debug":"discarded"}"#),
            "plugin: busy"
        );
    }
}
