//! Defines the server-wide error type and error conversions.
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};

mod upstream;

pub(crate) use upstream::safe_message;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderFailure {
    pub message: String,
    pub status: Option<u16>,
    pub error_type: Option<String>,
    pub code: Option<String>,
    pub param: Option<String>,
    pub retryable: bool,
}

impl std::fmt::Display for ProviderFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<String> for ProviderFailure {
    fn from(message: String) -> Self {
        Self::plain(message)
    }
}

impl From<&str> for ProviderFailure {
    fn from(message: &str) -> Self {
        Self::plain(message.to_owned())
    }
}

impl ProviderFailure {
    pub(crate) const INCOMPLETE_RESPONSE: &str = "model stopped before completing the response";

    pub fn plain(message: impl Into<String>) -> Self {
        let message = message.into();
        let mut failure = Self {
            message: upstream::plain_message(&message),
            status: None,
            error_type: None,
            code: None,
            param: None,
            retryable: true,
        };
        failure.retryable = !has_non_retryable_message(&message) && failure.allows_retry();
        failure
    }

    pub fn http(label: &str, status: u16, body: &str) -> Self {
        let parsed = serde_json::from_str::<serde_json::Value>(body).ok();
        let fields = parsed.as_ref().map(error_fields_value).unwrap_or_default();
        let message = match &parsed {
            Some(value) => upstream::message(value).or(fields.error_type.as_deref()),
            None if body.trim_start().starts_with(['{', '[', '<']) => None,
            None => Some(body.trim()).filter(|text| !text.is_empty()),
        };
        let fallback = StatusCode::from_u16(status)
            .ok()
            .and_then(|code| code.canonical_reason());
        let detail =
            upstream::plain_message(message.or(fallback).unwrap_or("Upstream request failed"));
        let mut failure = Self {
            message: format!("{label} {status}: {detail}"),
            status: Some(status),
            error_type: fields.error_type,
            code: fields.code,
            param: fields.param,
            retryable: true,
        };
        failure.retryable = !has_non_retryable_message(body) && failure.allows_retry();
        failure
    }

    pub(crate) async fn http_response(
        label: &str,
        mut response: reqwest::Response,
    ) -> Result<Self> {
        let status = response.status().as_u16();
        let mut bytes = Vec::new();
        const LIMIT: usize = 64 * 1024;
        while let Some(chunk) = response.chunk().await? {
            bytes.extend_from_slice(&chunk[..chunk.len().min(LIMIT - bytes.len())]);
            if bytes.len() == LIMIT {
                break;
            }
        }
        Ok(Self::http(label, status, &String::from_utf8_lossy(&bytes)))
    }

    pub fn event(label: &str, message: impl Into<String>, value: &serde_json::Value) -> Self {
        let fields = error_fields_value(value);
        let status = [
            "/error/status",
            "/error/status_code",
            "/response/error/status",
            "/status_code",
            "/status",
        ]
        .iter()
        .filter_map(|path| value.pointer(path))
        .filter_map(|status| {
            status
                .as_u64()
                .and_then(|v| u16::try_from(v).ok())
                .or_else(|| status.as_str()?.parse().ok())
        })
        .find(|status| (400..600).contains(status));
        let message = message.into();
        let detail = upstream::plain_message(&message);
        let mut failure = Self {
            message: match status {
                Some(status) => format!("{label} {status}: {detail}"),
                None => format!("{label} error: {detail}"),
            },
            status,
            error_type: fields.error_type,
            code: fields.code,
            param: fields.param,
            retryable: true,
        };
        failure.retryable = !has_non_retryable_message(&message) && failure.allows_retry();
        failure
    }

    pub(crate) fn redact_secret(&mut self, secret: &str) {
        if secret.is_empty() {
            return;
        }
        if self.message.contains(secret) {
            self.message = self.message.replace(secret, "[REDACTED]");
        }
        for field in [&mut self.code, &mut self.error_type, &mut self.param] {
            if field.as_deref().is_some_and(|value| value.contains(secret)) {
                *field = None;
            }
        }
    }

    pub fn allows_retry(&self) -> bool {
        if self
            .error_type
            .as_deref()
            .is_some_and(is_non_retryable_marker)
            || self.code.as_deref().is_some_and(is_non_retryable_marker)
            || has_non_retryable_message(&self.message)
        {
            return false;
        }
        !matches!(self.status, Some(status) if (400..500).contains(&status) && !matches!(status, 408 | 425 | 429))
    }
}

fn is_non_retryable_marker(value: &str) -> bool {
    let normalized = value.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    matches!(
        normalized.as_str(),
        "invalid_value"
            | "image_generation_user_error"
            | "invalid_request_error"
            | "invalid_api_key"
            | "invalid_api_key_error"
            | "authentication_error"
            | "permission_error"
            | "permission_denied"
            | "model_not_found"
            | "context_length_exceeded"
            | "invalid_prompt"
            | "prompt_invalid"
            | "content_filter"
            | "content_policy"
            | "content_policy_violation"
            | "safety_filter"
            | "safety_violation"
            | "moderation_blocked"
            | "blocked_by_policy"
            | "policy_violation"
            | "unsupported_country_region_territory"
            | "unsupported_region"
            | "region_restriction"
            | "geographic_restriction"
            | "insufficient_quota"
            | "quota_exceeded"
            | "quota_exhausted"
            | "billing_hard_limit_reached"
            | "billing_not_active"
            | "account_deactivated"
            | "usage_limit_reached"
            | "monthly_limit_exceeded"
    )
}

fn has_non_retryable_message(message: &str) -> bool {
    let normalized = message.to_ascii_lowercase();
    [
        "this content was flagged for possible cybersecurity risk",
        "invalid prompt:",
        "user location is not supported",
        "you have no credits remaining",
        "content policy",
        "content-policy",
        "content safety",
        "safety filter",
        "safety policy",
        "blocked by policy",
        "content was blocked",
        "not available in your region",
        "not available in your country",
        "unsupported country",
        "exceeded your current quota",
        "insufficient quota",
        "quota exhausted",
        "billing hard limit",
        "usage limit reached",
    ]
    .iter()
    .any(|marker| normalized.contains(marker))
}

#[derive(Default)]
struct ErrorFields {
    error_type: Option<String>,
    code: Option<String>,
    param: Option<String>,
}

fn error_fields_value(value: &serde_json::Value) -> ErrorFields {
    let error = value
        .get("error")
        .filter(|error| error.is_object())
        .or_else(|| {
            value
                .pointer("/response/error")
                .filter(|error| error.is_object())
        })
        .unwrap_or(value);
    ErrorFields {
        error_type: text_field(error, "type").or_else(|| text_field(value, "error_type")),
        code: text_field(error, "code").or_else(|| text_field(value, "code")),
        param: text_field(error, "param").or_else(|| text_field(value, "param")),
    }
}

fn text_field(value: &serde_json::Value, name: &str) -> Option<String> {
    value
        .get(name)
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 96)
        .map(safe_message)
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("configuration error: {0}")]
    Config(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("provider error: {0}")]
    Provider(ProviderFailure),
    #[error("store error: {0}")]
    Store(String),
    #[error("run was cancelled")]
    Cancelled,
    #[error("run not found: {0}")]
    RunNotFound(String),
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    #[error("database migration error: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),
    #[error(
        "database migration stage '{stage}' timed out after {timeout_seconds} seconds; close other Cursor BYOK processes and try again"
    )]
    MigrationTimeout { stage: String, timeout_seconds: u64 },
    #[error("http error: {0}")]
    Http(#[source] reqwest::Error),
    #[error("protobuf decode error: {0}")]
    Decode(#[from] prost::DecodeError),
    #[error("protobuf encode error: {0}")]
    Encode(#[from] prost::EncodeError),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        Self::Http(error.without_url())
    }
}

impl Error {
    pub(crate) fn category(&self) -> &'static str {
        match self {
            Self::Config(_) => "configuration",
            Self::Protocol(_) => "protocol",
            Self::Provider(_) => "provider",
            Self::Http(source) if source.is_timeout() => "timeout",
            Self::Http(source) if source.is_connect() => "connect",
            Self::Http(source) if source.is_decode() => "response_decode",
            Self::Http(source) if source.is_body() => "response_body",
            Self::Http(_) => "transport",
            Self::Cancelled => "cancelled",
            Self::RunNotFound(_) => "run_not_found",
            Self::Json(_) => "json",
            Self::Decode(_) | Self::Encode(_) => "protobuf",
            Self::Io(_) => "io",
            Self::Store(_)
            | Self::Database(_)
            | Self::Migration(_)
            | Self::MigrationTimeout { .. } => "storage",
        }
    }

    pub fn provider(message: String) -> Self {
        Self::Provider(ProviderFailure::plain(message))
    }

    pub(crate) fn is_cursor_cancellation(message: &str) -> bool {
        let message = message.trim();
        message.eq_ignore_ascii_case("canceled") || message.eq_ignore_ascii_case("cancelled")
    }

    pub(crate) fn cursor(message: impl Into<String>, wrap: impl FnOnce(String) -> String) -> Self {
        let message = message.into();
        if Self::is_cursor_cancellation(&message) {
            Self::Cancelled
        } else {
            Self::Protocol(wrap(message))
        }
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match self {
            Self::Config(_) | Self::Protocol(_) | Self::Decode(_) | Self::Json(_) => {
                StatusCode::BAD_REQUEST
            }
            Self::RunNotFound(_) => StatusCode::NOT_FOUND,
            Self::Provider(_) | Self::Http(_) => StatusCode::BAD_GATEWAY,
            Self::Cancelled => StatusCode::CONFLICT,
            Self::Store(_)
            | Self::Database(_)
            | Self::Migration(_)
            | Self::MigrationTimeout { .. }
            | Self::Encode(_)
            | Self::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        // 所有回给 UI 的错误统一落日志,否则失败原因只出现在前端提示里。
        let upstream_status = match &self {
            Self::Provider(failure) => failure.status,
            Self::Http(source) => source.status().map(|code| code.as_u16()),
            _ => None,
        };
        tracing::warn!(%status, reason = self.category(), upstream_status, "request failed");
        let code = match status {
            StatusCode::BAD_REQUEST => "invalid_argument",
            StatusCode::NOT_FOUND => "not_found",
            StatusCode::CONFLICT => "aborted",
            StatusCode::BAD_GATEWAY => "unavailable",
            _ => "internal",
        };
        (
            status,
            Json(serde_json::json!({ "code": code, "message": self.to_string() })),
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, ProviderFailure};

    #[test]
    fn permanent_rejections_do_not_retry_identical_requests() {
        for message in [
            "This content was flagged for possible cybersecurity risk.",
            "agy bridge: agy failed: Invalid prompt: prompt rejected",
            "User location is not supported for the API use.",
            "You have no credits remaining.",
        ] {
            let failure = ProviderFailure::event("provider", message, &serde_json::json!({}));
            assert!(!failure.retryable, "{message}");
        }
        for code in [
            "insufficient_quota",
            "usage_limit_reached",
            "content_policy_violation",
        ] {
            let body = serde_json::json!({"error": {"code": code}});
            assert!(!ProviderFailure::http("provider", 429, &body.to_string()).retryable);
            assert!(!ProviderFailure::event("provider", "rejected", &body).retryable);
            let event = serde_json::json!({"response": {"error": {"type": code}}});
            assert!(!ProviderFailure::event("provider", "rejected", &event).retryable);
        }
    }

    #[test]
    fn temporary_failures_remain_retryable() {
        for status in [408, 425, 429, 500, 503] {
            assert!(ProviderFailure::http("provider", status, "service busy").retryable);
        }
        let event = serde_json::json!({"error": {"type": "overloaded_error"}});
        assert!(ProviderFailure::event("provider", "overloaded", &event).retryable);
        assert!(ProviderFailure::plain("stream disconnected").retryable);
    }

    #[test]
    fn cursor_error_classifies_only_pure_cancellations() {
        assert!(matches!(Error::cursor("Canceled", |m| m), Error::Cancelled));
        assert!(matches!(
            Error::cursor(" cancelled ", |m| m),
            Error::Cancelled
        ));
        assert!(matches!(
            Error::cursor("write failed: Canceled", |m| format!("KV SET: {m}")),
            Error::Protocol(message) if message == "KV SET: write failed: Canceled"
        ));
        assert!(matches!(
            Error::cursor("timeout", |m| m),
            Error::Protocol(message) if message == "timeout"
        ));
    }
}
