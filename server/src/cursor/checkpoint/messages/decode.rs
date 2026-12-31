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

#[derive(Default)]
pub(crate) struct HistoryImages {
    pub references: Vec<ImageReference>,
    pub invalid_references: usize,
    pub invalid_inline: usize,
}

pub(crate) struct ImageReference {
    pub index: usize,
    pub id: BlobId,
    pub size_bytes: Option<usize>,
}

pub fn decode(data: &[u8], internal_id: String) -> Result<CanonicalMessage> {
    decode_with_images(data, internal_id).map(|(message, _)| message)
}

pub(crate) fn decode_with_images(
    data: &[u8],
    internal_id: String,
) -> Result<(CanonicalMessage, HistoryImages)> {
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
    let mut images = HistoryImages::default();
    let content = match role {
        Role::Assistant => decode_assistant(&value, &internal_id)?,
        Role::Tool => MessageContent::ToolResult(decode_tool_result(&value)?),
        _ => decode_text(&value, &mut images)?,
    };
    let message_id = if runtime_event_id.is_some() || is_request_context {
        wire_id
    } else {
        internal_id
    };
    let message = CanonicalMessage {
        message_id,
        role,
        origin,
        content,
        runtime_event_id,
    };
    Ok((message, images))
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

fn decode_text(value: &Value, images: &mut HistoryImages) -> Result<MessageContent> {
    let content = value.get("content").unwrap_or(&Value::Null);
    if let Some(text) = content.as_str() {
        return Ok(MessageContent::Parts {
            parts: vec![ContentPart::Text { text: text.into() }],
        });
    }
    let content = content
        .as_array()
        .ok_or_else(|| Error::Protocol("Cursor message content is not an array".into()))?;
    let mut parts = Vec::with_capacity(content.len());
    for part in content {
        let cursor_ref = part.pointer("/providerOptions/cursor/imageRef");
        let decoded = match part.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(reference) = cursor_ref {
                    let text = part.get("text").and_then(Value::as_str).unwrap_or_default();
                    if !text.is_empty() && text != "[An image is attached here.]" {
                        parts.push(ContentPart::Text { text: text.into() });
                    }
                    images.reference(reference, parts.len())
                } else {
                    ContentPart::Text {
                        text: required_string(part, "text")?.into(),
                    }
                }
            }
            Some("image_ref") => images.reference(part, parts.len()),
            Some("image") => images.image(part, cursor_ref, parts.len()),
            Some("file") if part_mime(part).starts_with("image/") => {
                images.image(part, cursor_ref, parts.len())
            }
            Some("file") => decode_file_part(part),
            Some(kind) => {
                return Err(Error::Protocol(format!(
                    "unsupported Cursor message content part: {kind}"
                )))
            }
            None => {
                return Err(Error::Protocol(
                    "Cursor message content part is missing type".into(),
                ))
            }
        };
        parts.push(decoded);
    }
    Ok(MessageContent::Parts { parts })
}

impl HistoryImages {
    fn image(&mut self, part: &Value, cursor_ref: Option<&Value>, index: usize) -> ContentPart {
        for raw in [part.get("image"), part.get("data")].into_iter().flatten() {
            if let Some(image) = decode_inline_image(part, raw) {
                return image;
            }
        }
        if let Some(reference) = cursor_ref.or_else(|| {
            [Some(part), part.get("image"), part.get("data")]
                .into_iter()
                .flatten()
                .find(|value| value.get("blobKey").is_some() || value.get("blob_key").is_some())
        }) {
            return self.reference(reference, index);
        }
        self.invalid_inline += 1;
        unavailable_image()
    }

    fn reference(&mut self, value: &Value, index: usize) -> ContentPart {
        if let Some(reference) = parse_image_reference(value, index) {
            self.references.push(reference);
        } else {
            self.invalid_references += 1;
        }
        unavailable_image()
    }
}

fn parse_image_reference(value: &Value, index: usize) -> Option<ImageReference> {
    if value.get("note").is_some_and(Value::is_string)
        || value.get("attachmentPath").is_some()
        || value.get("attachment_path").is_some()
    {
        return None;
    }
    let key = value
        .get("blob_key")
        .or_else(|| value.get("blobKey"))?
        .as_str()?;
    let key = key.strip_prefix("inline-image/").unwrap_or(key);
    let id = match key.len() {
        64 => BlobId::from_bytes(&hex::decode(key).ok()?).ok()?,
        43 | 44 if !key.bytes().any(|byte| byte.is_ascii_whitespace()) => {
            BlobId::from_bytes(&decode_base64_bytes(key).ok()?).ok()?
        }
        _ => return None,
    };
    let size_bytes = match value.get("size_bytes").or_else(|| value.get("sizeBytes")) {
        Some(Value::String(size)) => Some(size.parse().ok()?),
        Some(size) => Some(usize::try_from(size.as_u64()?).ok()?),
        None => None,
    };
    Some(ImageReference {
        index,
        id,
        size_bytes,
    })
}

fn unavailable_image() -> ContentPart {
    ContentPart::Text {
        text: "[Historical image unavailable]".into(),
    }
}

fn part_mime(part: &Value) -> &str {
    part.get("mimeType")
        .or_else(|| part.get("mediaType"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

fn decode_inline_image(part: &Value, raw: &Value) -> Option<ContentPart> {
    let (data_url_mime, data) = if let Some(text) = raw.as_str() {
        let (mime, payload) = parse_data_url(text.trim());
        (mime, decode_base64_bytes(payload).ok()?)
    } else {
        (None, decode_json_bytes(raw)?)
    };
    if data.is_empty() {
        return None;
    }
    let mime_type = Some(part_mime(part))
        .filter(|mime| !mime.is_empty())
        .or(data_url_mime)
        .filter(|mime| {
            mime.strip_prefix("image/").is_some_and(|kind| {
                !kind.is_empty()
                    && kind
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b".+-_".contains(&byte))
            })
        })
        .or_else(|| sniff_image_mime(&data))
        .unwrap_or("image/png");
    Some(ContentPart::Image {
        mime_type: mime_type.into(),
        data,
    })
}

fn decode_file_part(part: &Value) -> ContentPart {
    let mime = part_mime(part);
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
                return ContentPart::Text {
                    text: format!("{header}{text}"),
                };
            }
        }
    }
    let label = filename.unwrap_or(if mime.is_empty() { "file" } else { mime });
    ContentPart::Text {
        text: format!("[attached file: {label}]"),
    }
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

pub(crate) fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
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
