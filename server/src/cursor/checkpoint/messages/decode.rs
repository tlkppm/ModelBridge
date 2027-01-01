//! Decodes Cursor checkpoint message data into canonical Messages.
use crate::cursor::protocol::{
    image::{blob_key, inline_image, json_bytes, UNAVAILABLE},
    media::{file_from_bytes, inline_file},
};
use base64::{engine::general_purpose::STANDARD, Engine};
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
    pub source: ImageSource,
    pub size_bytes: Option<usize>,
}

pub(crate) enum ImageSource {
    Digest(BlobId),
    Attachment(String),
}

pub fn decode(data: &[u8], internal_id: String) -> Result<CanonicalMessage> {
    let value = serde_json::from_slice(data)?;
    decode_entry(&value, internal_id, value.pointer("/content/0")).map(|(message, _)| message)
}

pub(crate) fn decode_with_images(
    data: &[u8],
    internal_id: String,
) -> Result<Vec<(CanonicalMessage, HistoryImages)>> {
    let value: Value = serde_json::from_slice(data)?;
    if value.get("role").and_then(Value::as_str) == Some("tool") {
        let parts = value
            .get("content")
            .and_then(Value::as_array)
            .filter(|parts| !parts.is_empty())
            .ok_or_else(|| Error::Protocol("Cursor tool message has no result part".into()))?;
        return parts
            .iter()
            .enumerate()
            .map(|(index, part)| {
                let id = if index == 0 {
                    internal_id.clone()
                } else {
                    format!("{internal_id}:tool:{index}")
                };
                decode_entry(&value, id, Some(part))
            })
            .collect();
    }
    let internal_id = if value.get("role").and_then(Value::as_str) == Some("assistant")
        && value
            .get("content")
            .and_then(Value::as_str)
            .is_some_and(|text| !text.is_empty())
    {
        format!("{internal_id}:text")
    } else {
        internal_id
    };
    Ok(vec![decode_entry(&value, internal_id, None)?])
}

fn decode_entry(
    value: &Value,
    internal_id: String,
    tool_part: Option<&Value>,
) -> Result<(CanonicalMessage, HistoryImages)> {
    let role = match required_string(value, "role")? {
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
    let runtime_event_id = wire_id
        .strip_prefix("runtime:")
        .filter(|_| role == Role::User)
        .map(str::to_string);
    let mut images = HistoryImages::default();
    let content = match role {
        Role::Assistant => decode_assistant(value, &internal_id)?,
        Role::Tool => MessageContent::ToolResult(decode_tool_result(
            tool_part
                .ok_or_else(|| Error::Protocol("Cursor tool message has no result part".into()))?,
            &mut images,
        )?),
        _ => decode_text(value, &mut images)?,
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
    Ok(MessageContent::Parts {
        parts: decode_parts(content, images, None)?,
    })
}

fn decode_parts(
    content: &[Value],
    images: &mut HistoryImages,
    tool: Option<&Value>,
) -> Result<Vec<ContentPart>> {
    let mut parts = Vec::with_capacity(content.len());
    for (index, part) in content.iter().enumerate() {
        let cursor_ref = part
            .pointer("/providerOptions/cursor/imageRef")
            .or_else(|| part.get("imageRef"));
        let decoded = match part.get("type").and_then(Value::as_str) {
            Some("text" | "input_text") => {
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
            Some("image_ref" | "imageRef") => images.reference(part, parts.len()),
            Some("image" | "image_url" | "input_image") => {
                images.image(part, cursor_ref, parts.len())
            }
            Some("file")
                if part_mime(part)
                    .get(..6)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("image/"))
                    || cursor_ref.is_some()
                    || part
                        .get("data")
                        .and_then(Value::as_str)
                        .is_some_and(|data| {
                            let data = data.trim();
                            data.get(..11)
                                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:image/"))
                                || data.starts_with("inline-image/")
                                || (data.starts_with("attachment-blob:")
                                    && blob_key(data).is_some())
                        }) =>
            {
                images.image(part, cursor_ref, parts.len())
            }
            Some(
                "file" | "input_file" | "document" | "video" | "audio" | "input_audio"
                | "video_ref" | "audio_ref" | "file_ref",
            ) => decode_file_part(part),
            _ if tool.is_some() => continue,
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
        let mut decoded = decoded;
        if let ContentPart::Text { text } = &mut decoded {
            if text == UNAVAILABLE && part.get("note").is_none() {
                let reference = cursor_ref.unwrap_or(part);
                let held = reference
                    .get("blobKey")
                    .or_else(|| reference.get("blob_key"))
                    .and_then(Value::as_str)
                    .is_some_and(|key| key.starts_with("inline-image/"));
                if !held {
                    let caption = part
                        .pointer("/providerOptions/cursor/imageDescription")
                        .or_else(|| {
                            tool?
                                .pointer("/providerOptions/cursor/imageDescriptions")?
                                .get(index.to_string())
                        })
                        .and_then(Value::as_str);
                    *text = crate::cursor::protocol::image::unavailable_text(caption);
                }
            }
        }
        parts.push(decoded);
    }
    Ok(parts)
}

impl HistoryImages {
    fn image(&mut self, part: &Value, cursor_ref: Option<&Value>, index: usize) -> ContentPart {
        let hint = part_mime(part);
        let payloads = [
            part.get("image"),
            part.get("data"),
            part.pointer("/image_url/url"),
            part.get("image_url"),
            part.get("source"),
            part.get("imageData"),
        ];
        for raw in payloads.into_iter().flatten() {
            if let Some(image) = inline_image(raw, hint) {
                return image;
            }
            if raw.get("type").and_then(Value::as_str) == Some("base64") {
                if let Some(image) = raw
                    .get("data")
                    .and_then(|data| inline_image(data, part_mime(raw)))
                {
                    return image;
                }
            }
        }
        for reference in cursor_ref
            .into_iter()
            .chain(std::iter::once(part))
            .chain(payloads.into_iter().flatten())
        {
            if let Some(reference) = parse_image_reference(reference, index) {
                self.references.push(reference);
                return unavailable_image();
            }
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
    if value.get("note").is_some_and(Value::is_string) {
        return None;
    }
    let source = value.get("source").unwrap_or(value);
    let key = source.get("blob_key").or_else(|| source.get("blobKey"));
    let id = source.get("blobId").or_else(|| source.get("blob_id"));
    let path = source
        .get("attachmentPath")
        .or_else(|| source.get("attachment_path"));
    let source = match (key, id, path) {
        (None, None, Some(path)) => {
            let path = path.as_str()?.trim();
            if path.is_empty() || path.len() > 4096 || path.chars().any(char::is_control) {
                return None;
            }
            if path.starts_with("attachment-blob:") {
                ImageSource::Digest(blob_key(path)?)
            } else {
                ImageSource::Attachment(path.to_owned())
            }
        }
        (Some(key), None, None) => ImageSource::Digest(blob_key(key.as_str()?)?),
        (None, Some(raw), None) => ImageSource::Digest(match raw.as_str() {
            Some(key) => blob_key(key)?,
            None => BlobId::from_bytes(&json_bytes(raw)?).ok()?,
        }),
        (None, None, None) => {
            let raw = value.as_str()?;
            if !raw.starts_with("attachment-blob:") && !raw.starts_with("inline-image/") {
                return None;
            }
            ImageSource::Digest(blob_key(raw)?)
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
        source,
        size_bytes,
    })
}

fn unavailable_image() -> ContentPart {
    ContentPart::Text {
        text: UNAVAILABLE.into(),
    }
}

fn part_mime(part: &Value) -> &str {
    part.get("mimeType")
        .or_else(|| part.get("mediaType"))
        .or_else(|| part.get("mime_type"))
        .or_else(|| part.get("media_type"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

fn decode_file_part(part: &Value) -> ContentPart {
    let source = part
        .get("source")
        .or_else(|| part.get("input_audio"))
        .unwrap_or(part);
    let mime = match (part_mime(part), part_mime(source)) {
        ("", "") => match source.get("format").and_then(Value::as_str) {
            Some("mp3") => "audio/mpeg",
            Some("wav") => "audio/wav",
            _ => "",
        },
        ("", kind) | (kind, _) => kind,
    };
    let filename = part
        .get("filename")
        .or_else(|| part.get("name"))
        .and_then(Value::as_str);
    let raw = source.get("data").or_else(|| part.get("file_data"));
    let file = raw
        .filter(|_| part.get("note").is_none())
        .and_then(|value| match value {
            Value::String(encoded) => inline_file(encoded, mime, filename).or_else(|| {
                if !mime.starts_with("text/")
                    || encoded.trim().starts_with("data:")
                    || encoded.contains("://")
                {
                    return None;
                }
                file_from_bytes(encoded.as_bytes().to_vec(), mime, filename)
            }),
            _ => file_from_bytes(json_bytes(value)?, mime, filename),
        });
    file.unwrap_or_else(|| ContentPart::Text {
        text: "[Historical file unavailable]".into(),
    })
}

fn decode_assistant(value: &Value, internal_id: &str) -> Result<MessageContent> {
    let mut text = value
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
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

fn decode_tool_result(part: &Value, images: &mut HistoryImages) -> Result<ToolResultContent> {
    let name = required_string(part, "toolName")?;
    let items = part
        .get("experimental_content")
        .or_else(|| part.get("experimentalContent"))
        .and_then(Value::as_array);
    let mut provider_parts = match items {
        Some(items) => decode_parts(items, images, Some(part))?,
        None => Vec::new(),
    };
    let content = match part.get("result") {
        Some(Value::String(text)) => text.clone(),
        None | Some(Value::Null) => provider_parts
            .iter()
            .filter_map(|part| match part {
                ContentPart::Text { text } if !text.starts_with(UNAVAILABLE) => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some(other) => crate::model::limit_tool_result_text(name, &other.to_string()),
    };
    if !provider_parts.is_empty()
        && !content.is_empty()
        && !provider_parts.iter().any(
            |part| matches!(part, ContentPart::Text { text } if !text.starts_with(UNAVAILABLE)),
        )
    {
        provider_parts.insert(
            0,
            ContentPart::Text {
                text: content.clone(),
            },
        );
        for reference in &mut images.references {
            reference.index += 1;
        }
    }
    if images.references.is_empty()
        && matches!(provider_parts.as_slice(), [ContentPart::Text { text }] if text == &content)
    {
        provider_parts.clear();
    }
    Ok(ToolResultContent {
        call_id: required_string(part, "toolCallId")?.into(),
        name: name.into(),
        content,
        is_error: part
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        image: None,
        provider_parts,
    })
}

fn required_string<'a>(value: &'a Value, name: &str) -> Result<&'a str> {
    value
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Protocol(format!("Cursor message is missing {name}")))
}
