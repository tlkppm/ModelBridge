use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine};
use prost::Message;

use super::{
    connect::{ConnectCode, ConnectErrorDetail, ConnectStreamError},
    inference::{RunInferenceErrorDetail, RunInferenceInvocationError, REFUSAL_UNSPECIFIED},
    proto::aiserver::v1 as ai,
};
use crate::{error::safe_message, Error, ProviderFailure};

const DETAIL_TYPE: &str = "aiserver.v1.ErrorDetails";

pub(crate) fn user_message(error: &Error) -> String {
    match error {
        Error::Provider(failure) => {
            let mut message = safe_message(&failure.message);
            if let Some(code) = failure.code.as_deref().filter(|code| {
                !code.is_empty()
                    && code.len() <= 64
                    && !message.contains(*code)
                    && code
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || b"_-".contains(&ch))
            }) {
                message.push_str(&format!(" ({code})"));
            }
            message
        }
        Error::Http(source) if source.is_timeout() => "The upstream request timed out.".into(),
        Error::Http(source) if source.is_connect() => {
            "Could not connect to the upstream service. Check the gateway address and proxy.".into()
        }
        Error::Http(source) if source.is_decode() || source.is_body() => {
            "The upstream response could not be read. Check the endpoint and API protocol.".into()
        }
        Error::Http(_) => {
            "Could not send the upstream request. Check the gateway connection.".into()
        }
        Error::Protocol(message) | Error::Config(message) => safe_message(message),
        Error::RunNotFound(_) => "The requested run is no longer available.".into(),
        Error::Cancelled => "run was cancelled".into(),
        Error::Decode(_) | Error::Json(_) => "The gateway could not decode the message.".into(),
        _ => "PrismGate could not complete the request. Check the local diagnostic log.".into(),
    }
}

fn details(error: &Error, message: &str) -> Option<Vec<u8>> {
    let (title, incomplete) = match error {
        Error::Provider(failure) if failure.message == ProviderFailure::INCOMPLETE_RESPONSE => {
            ("Provider Error", true)
        }
        Error::Provider(_) | Error::Http(_) => ("PrismGate 上游错误", false),
        Error::Config(_) => ("PrismGate 配置错误", false),
        Error::Protocol(_) => ("PrismGate 请求错误", false),
        _ => return None,
    };
    let detail = ai::ErrorDetails {
        error: if incomplete { ai::error_details::Error::ProviderError as i32 } else { ai::error_details::Error::CustomMessage as i32 },
        details: Some(ai::CustomErrorDetails {
            title: title.into(),
            detail: message.to_owned(),
            allow_command_links_potentially_unsafe_please_only_use_for_handwritten_trusted_markdown: Some(false),
            is_retryable: Some(incomplete),
            show_request_id: Some(false),
            should_show_immediate_error: Some(!incomplete),
        }),
        is_expected: Some(true),
    };
    Some(detail.encode_to_vec())
}

pub(crate) fn stream_error(error: &Error) -> ConnectStreamError {
    let message = user_message(error);
    let code = match error {
        Error::Provider(failure) if failure.message == ProviderFailure::INCOMPLETE_RESPONSE => {
            ConnectCode::Unavailable
        }
        Error::Provider(_) | Error::Http(_) | Error::Config(_) => ConnectCode::FailedPrecondition,
        Error::Protocol(_) | Error::Decode(_) | Error::Json(_) => ConnectCode::InvalidArgument,
        Error::RunNotFound(_) => ConnectCode::NotFound,
        Error::Cancelled => ConnectCode::Canceled,
        _ => ConnectCode::Internal,
    };
    let details = details(error, &message)
        .into_iter()
        .map(|value| ConnectErrorDetail {
            type_name: DETAIL_TYPE.into(),
            value: STANDARD_NO_PAD.encode(value),
        })
        .collect();
    ConnectStreamError {
        code,
        message,
        details,
    }
}

pub(crate) fn invocation_error(error: &Error, fallback_code: i32) -> RunInferenceInvocationError {
    let message = user_message(error);
    let details = details(error, &message)
        .into_iter()
        .map(|value| RunInferenceErrorDetail {
            r#type: DETAIL_TYPE.into(),
            value,
        })
        .collect();
    RunInferenceInvocationError {
        code: match error {
            Error::Provider(_) | Error::Http(_) | Error::Config(_) => 9,
            Error::Cancelled => 1,
            _ => fallback_code,
        },
        message,
        details,
        refusal: REFUSAL_UNSPECIFIED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_and_inference_use_the_same_untrusted_upstream_detail() {
        for status in [400, 401, 403, 429, 503] {
            let body = serde_json::json!({"error":{"message":"模型暂不可用 [link](command:discarded)","code":"model_busy"},"private":"discarded"});
            let error =
                Error::Provider(ProviderFailure::http("gateway", status, &body.to_string()));
            let invocation = invocation_error(&error, 13);
            let terminal = stream_error(&error);
            assert_eq!(terminal.code, ConnectCode::FailedPrecondition);
            assert_eq!(invocation.code, 9);
            assert_eq!(invocation.details.len(), 1);
            assert_eq!(invocation.details[0].r#type, DETAIL_TYPE);
            assert_eq!(terminal.message, invocation.message);
            assert!(terminal.message.contains("模型暂不可用"));
            assert!(terminal.message.contains("model_busy"));
            assert!(terminal.message.contains(&status.to_string()));
            assert!(!terminal.message.contains("discarded"));
            let bytes = STANDARD_NO_PAD.decode(&terminal.details[0].value).unwrap();
            assert_eq!(bytes, invocation.details[0].value);
            let details = ai::ErrorDetails::decode(bytes.as_slice()).unwrap();
            assert_eq!(
                details.error,
                ai::error_details::Error::CustomMessage as i32
            );
            let custom = details.details.unwrap();
            assert_eq!(custom.detail, terminal.message);
            assert_eq!(custom.should_show_immediate_error, Some(true));
            assert_eq!(custom.is_retryable, Some(false));
            assert_eq!(custom.show_request_id, Some(false));
            assert_eq!(custom.allow_command_links_potentially_unsafe_please_only_use_for_handwritten_trusted_markdown, Some(false));
        }
    }

    #[test]
    fn cancelled_requests_never_request_a_popup() {
        assert!(stream_error(&Error::Cancelled).details.is_empty());
        assert!(invocation_error(&Error::Cancelled, 13).details.is_empty());
    }
}
