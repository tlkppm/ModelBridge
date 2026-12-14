//! Decodes Cursor checkpoint message data into canonical Messages.
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
    Engine,
};
use serde_json::Value;

use crate::{
    model::{
        CanonicalMessage, ContentPart, MessageContent, Origin, RecoveredToolRound, Role, ToolCall,
        ToolCallContent, ToolResultContent, ToolRoundAssistant, ToolRoundId,
    },
    store::BlobId,
    Error, Result,
};

use super::REPLAY_ENVELOPE_PREFIX;

pub fn decode(data: &[u8], internal_id: String) -> Result<CanonicalMessage> {
    let value: Value = serde_json::from_slice(data)?;
    let role = match required_string(&value, "role")? {
        "system" => Role::System,
        "user" => Role::User,
        "assistant" => Role::Assistant,
        "tool" => Role::Tool,
        role => {
            return Err(Error::Protocol(format!(
                "unknown Cursor message role: {role}"
            )))
        }
    };
    let wire_id = value
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let is_request_context = role == Role::User && wire_id.starts_with("request-context:");
    let is_prompt_context =
        is_request_context || role == Role::User && wire_id.starts_with("selected-context:");
    let origin = match role {
        Role::System => Origin::Prompt,
        Role::Assistant => Origin::Assistant,
        Role::Tool => Origin::Tool,
        Role::User if wire_id.starts_with("runtime:") => Origin::Runtime,
        Role::User if is_prompt_context => Origin::Prompt,
        Role::User => Origin::User,
    };
    let runtime_event_id = wire_id.strip_prefix("runtime:").map(str::to_string);
    let content = match role {
        Role::Assistant => decode_assistant(&value, &internal_id)?,
        Role::Tool => MessageContent::ToolResult(decode_tool_result(&value)?),
        _ => decode_text(&value)?,
    };
    let message_id = if runtime_event_id.is_some() || is_request_context {
        wire_id
    } else {
        internal_id
    };
    Ok(CanonicalMessage {
        message_id,
        role,
        origin,
        content,
        runtime_event_id,
    })
}

pub fn decode_pending(value: &str) -> Result<RecoveredToolRound> {
    let wire: Value = serde_json::from_str(value)?;
    let started_at_ms = wire
        .pointer("/providerOptions/cursor/pendingToolCallStartedAtMs")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            Error::Protocol("Cursor pending assistant is missing pendingToolCallStartedAtMs".into())
        })?;
    let internal_id = format!(
        "cursor-pending:{}",
        BlobId::digest(value.as_bytes()).to_base64()
    );
    let message = decode(value.as_bytes(), internal_id.clone())?;
    let MessageContent::Assistant {
        text,
        thinking,
        tool_round_id: _,
        replay_state,
        tool_calls,
    } = message.content
    else {
        return Err(Error::Protocol(
            "Cursor pending message is not an assistant message".into(),
        ));
    };
    if tool_calls.is_empty() {
        return Err(Error::Protocol(
            "Cursor resume contains a pending assistant without tool calls".into(),
        ));
    }
    let model_call_id = wire
        .pointer("/providerOptions/cursor/modelProviderMessageId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(&internal_id)
        .to_string();
    let calls = tool_calls
        .into_iter()
        .enumerate()
        .map(|(index, call)| {
            let argument_error = wire
                .pointer("/providerOptions/cursor/pendingToolExecutionContracts")
                .and_then(|contracts| contracts.get(&call.call_id))
                .and_then(|contract| contract.get("argumentError"))
                .and_then(Value::as_str)
                .map(str::to_string);
            Ok(ToolCall {
                index,
                call_id: call.call_id,
                model_call_id: model_call_id.clone(),
                name: call.name,
                arguments_text: serde_json::to_string(&call.arguments)?,
                arguments: call.arguments,
                argument_error,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(RecoveredToolRound {
        assistant: ToolRoundAssistant {
            text,
            thinking,
            model_call_id,
            replay_state,
        },
        calls,
        started_at_ms,
    })
}

fn decode_text(value: &Value) -> Result<MessageContent> {
    let content = value.get("content").unwrap_or(&Value::Null);
    if let Some(text) = content.as_str() {
        return Ok(MessageContent::Parts {
            parts: vec![ContentPart::Text { text: text.into() }],
        });
    }
    let parts = content
        .as_array()
        .ok_or_else(|| Error::Protocol("Cursor message content is not an array".into()))?
        .iter()
        .map(|part| match part.get("type").and_then(Value::as_str) {
            Some("text") => Ok(ContentPart::Text {
                text: required_string(part, "text")?.into(),
            }),
            Some("image") => decode_image_part(part),
            Some("file") => decode_file_part(part),
            Some(kind) => Err(Error::Protocol(format!(
                "unsupported Cursor message content part: {kind}"
            ))),
            None => Err(Error::Protocol(
                "Cursor message content part is missing type".into(),
            )),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(MessageContent::Parts { parts })
}

fn decode_image_part(part: &Value) -> Result<ContentPart> {
    let raw = part
        .get("image")
        .or_else(|| part.get("data"))
        .ok_or_else(|| Error::Protocol("Cursor message is missing image".into()))?;
    let explicit_mime = part
        .get("mimeType")
        .or_else(|| part.get("mediaType"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());

    if let Some(text) = raw.as_str() {
        let trimmed = text.trim();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            return Ok(ContentPart::Text {
                text: format!("[image url: {trimmed}]"),
            });
        }
        let (data_url_mime, b64) = parse_data_url(trimmed);
        let bytes = decode_base64_bytes(b64)
            .map_err(|error| Error::Protocol(format!("invalid Cursor image base64: {error}")))?;
        let mime_type = explicit_mime
            .or(data_url_mime)
            .or_else(|| sniff_image_mime(&bytes))
            .unwrap_or("image/png");
        return Ok(ContentPart::Image {
            mime_type: mime_type.into(),
            data: bytes,
        });
    }

    let bytes = decode_json_bytes(raw)
        .ok_or_else(|| Error::Protocol("Cursor message is missing image".into()))?;
    let mime_type = explicit_mime
        .or_else(|| sniff_image_mime(&bytes))
        .unwrap_or("image/png");
    Ok(ContentPart::Image {
        mime_type: mime_type.into(),
        data: bytes,
    })
}

fn decode_file_part(part: &Value) -> Result<ContentPart> {
    let mime = part
        .get("mimeType")
        .or_else(|| part.get("mediaType"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if mime.starts_with("image/") {
        return decode_image_part(part);
    }
    let filename = part
        .get("filename")
        .or_else(|| part.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let Some(raw) = part.get("data") {
        let bytes = if let Some(text) = raw.as_str() {
            let trimmed = text.trim();
            let (_, payload) = parse_data_url(trimmed);
            decode_base64_bytes(payload)
                .ok()
                .unwrap_or_else(|| trimmed.as_bytes().to_vec())
        } else {
            decode_json_bytes(raw).unwrap_or_default()
        };
        if let Ok(text) = String::from_utf8(bytes) {
            if !text.is_empty() {
                let header = filename
                    .map(|name| format!("[file: {name}]\n"))
                    .unwrap_or_default();
                return Ok(ContentPart::Text {
                    text: format!("{header}{text}"),
                });
            }
        }
    }
    let label = filename.unwrap_or(if mime.is_empty() { "file" } else { mime });
    Ok(ContentPart::Text {
        text: format!("[attached file: {label}]"),
    })
}

fn parse_data_url(raw: &str) -> (Option<&str>, &str) {
    let Some(rest) = raw.strip_prefix("data:") else {
        return (None, raw);
    };
    let Some((meta, data)) = rest.split_once(',') else {
        return (None, raw);
    };
    let mime = meta
        .split(';')
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    (mime, data.trim())
}

fn decode_base64_bytes(raw: &str) -> std::result::Result<Vec<u8>, base64::DecodeError> {
    let compact: String = raw.chars().filter(|ch| !ch.is_ascii_whitespace()).collect();
    STANDARD
        .decode(&compact)
        .or_else(|_| STANDARD_NO_PAD.decode(&compact))
        .or_else(|_| URL_SAFE.decode(&compact))
        .or_else(|_| URL_SAFE_NO_PAD.decode(&compact))
}

fn decode_json_bytes(value: &Value) -> Option<Vec<u8>> {
    if let Some(items) = value.as_array() {
        return items
            .iter()
            .map(|item| item.as_u64().and_then(|n| u8::try_from(n).ok()))
            .collect();
    }
    let map = value.as_object()?;
    if map.get("type").and_then(Value::as_str) == Some("Buffer") {
        if let Some(items) = map.get("data").and_then(Value::as_array) {
            return items
                .iter()
                .map(|item| item.as_u64().and_then(|n| u8::try_from(n).ok()))
                .collect();
        }
    }
    if map.is_empty() {
        return None;
    }
    let mut indexed = Vec::with_capacity(map.len());
    for (key, val) in map {
        let index = key.parse::<usize>().ok()?;
        let byte = val.as_u64().and_then(|n| u8::try_from(n).ok())?;
        indexed.push((index, byte));
    }
    indexed.sort_unstable_by_key(|(index, _)| *index);
    Some(indexed.into_iter().map(|(_, byte)| byte).collect())
}

fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    None
}

fn decode_assistant(value: &Value, internal_id: &str) -> Result<MessageContent> {
    let mut text = String::new();
    let mut thinking = String::new();
    let mut calls = Vec::new();
    let mut replay_state = None;
    for part in value
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match part.get("type").and_then(Value::as_str) {
            Some("text") => {
                text.push_str(part.get("text").and_then(Value::as_str).unwrap_or_default())
            }
            Some("reasoning") => {
                thinking.push_str(part.get("text").and_then(Value::as_str).unwrap_or_default());
                if let Some(signature) = part.get("signature").and_then(Value::as_str) {
                    if replay_state.is_some() {
                        return Err(Error::Protocol(
                            "Cursor assistant has multiple reasoning signatures".into(),
                        ));
                    }
                    replay_state = Some(decode_replay_state(signature)?);
                }
            }
            Some("tool-call") => calls.push(ToolCallContent {
                index: calls.len(),
                call_id: required_string(part, "toolCallId")?.into(),
                name: required_string(part, "toolName")?.into(),
                arguments: part.get("args").cloned().unwrap_or(Value::Null),
            }),
            _ => {}
        }
    }
    Ok(MessageContent::Assistant {
        text,
        thinking,
        tool_round_id: (!calls.is_empty())
            .then(|| ToolRoundId::new(format!("{internal_id}:tool-round"))),
        replay_state,
        tool_calls: calls,
    })
}

fn decode_replay_state(signature: &str) -> Result<crate::model::ProviderReplayState> {
    let Some(encoded) = signature.strip_prefix(REPLAY_ENVELOPE_PREFIX) else {
        return Ok(crate::model::ProviderReplayState {
            provider_kind: "cursor_opaque".into(),
            value: Value::String(signature.into()),
        });
    };
    let bytes = STANDARD.decode(encoded).map_err(|error| {
        Error::Protocol(format!(
            "invalid Cursor BYOK replay envelope base64: {error}"
        ))
    })?;
    serde_json::from_slice(&bytes)
        .map_err(|error| Error::Protocol(format!("invalid Cursor BYOK replay envelope: {error}")))
}

fn decode_tool_result(value: &Value) -> Result<ToolResultContent> {
    let part = value
        .get("content")
        .and_then(Value::as_array)
        .and_then(|parts| parts.first())
        .ok_or_else(|| Error::Protocol("Cursor tool message has no result part".into()))?;
    Ok(ToolResultContent {
        call_id: required_string(part, "toolCallId")?.into(),
        name: required_string(part, "toolName")?.into(),
        content: part
            .get("result")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into(),
        is_error: part
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        image: None,
        provider_parts: Vec::new(),
    })
}

fn required_string<'a>(value: &'a Value, name: &str) -> Result<&'a str> {
    value
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Protocol(format!("Cursor message is missing {name}")))
}
