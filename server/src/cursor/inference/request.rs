use std::collections::VecDeque;

use parking_lot::Mutex;
use serde_json::{json, Value};

use crate::{
    cursor::protocol::{
        image::{blob_key, decode_base64_or_data_url, unavailable_text},
        inference::{
            decode_stream_request, inference_content_part, inference_core_message,
            normalize_tool_schema, prost_struct_to_json, prost_value_to_json, InferenceAgentTool,
            InferenceContentPart, InferenceCoreMessage, InferenceCursorOptions, InferenceFilePart,
            InferenceImagePart, InferenceModelConfig, InferenceProviderOptions,
            InferenceReasoningPart, InferenceTextPart, InferenceToolCall, InferenceToolResultPart,
            RunInferenceInvokeModel, MAX_DECOMPRESSED_REQUEST_BYTES, ROLE_ASSISTANT, ROLE_SYSTEM,
            ROLE_TOOL, ROLE_USER,
        },
    },
    model::{
        ContentPart, ModelInvocation, ModelRequest, ModelSpec, ProjectedContent, ProjectedMessage,
        PromptSpec, ProviderReplayState, ProviderType, Role, ToolCallContent, ToolDefinition,
        ToolResultContent,
    },
    store::BlobId,
    Error, Result,
};

use super::run_ready::{apply_requested_parameters, ResolvedInferenceModel};

const REPLAY_CACHE_CAPACITY: usize = 512;
const IMAGE_PLACEHOLDER: &str = "[An image is attached here.]";

#[derive(Default)]
pub struct ReplayStateCache {
    entries: Mutex<VecDeque<(String, ProviderReplayState)>>,
}

impl ReplayStateCache {
    pub fn insert(&self, message_id: String, state: ProviderReplayState) {
        if message_id.is_empty() {
            return;
        }
        let mut entries = self.entries.lock();
        if let Some(pos) = entries.iter().position(|(key, _)| key == &message_id) {
            entries.remove(pos);
        }
        if entries.len() >= REPLAY_CACHE_CAPACITY {
            entries.pop_front();
        }
        entries.push_back((message_id, state));
    }

    pub fn get(&self, message_id: &str) -> Option<ProviderReplayState> {
        let entries = self.entries.lock();
        entries
            .iter()
            .rev()
            .find(|(key, _)| key == message_id)
            .map(|(_, state)| state.clone())
    }
}

pub fn build_model_invocation(
    run_id: &str,
    conversation_id: &str,
    provider_call_index: u64,
    invoke: &RunInferenceInvokeModel,
    resolved: &ResolvedInferenceModel,
    replay_cache: &ReplayStateCache,
) -> Result<ModelInvocation> {
    let mut stream_request =
        decode_stream_request(invoke.request.clone(), invoke.compressed_request.as_ref())?
            .ok_or_else(|| {
                Error::Protocol("RunInferenceInvokeModel contains no stream request".into())
            })?;

    let mut system_sections = Vec::new();
    let mut history = Vec::new();

    resolve_image_references(&mut stream_request.messages, MAX_DECOMPRESSED_REQUEST_BYTES);
    let last_turn = stream_request
        .messages
        .iter()
        .rposition(|message| matches!(message.role, ROLE_USER | ROLE_ASSISTANT));
    for (index, message) in stream_request.messages.iter().enumerate() {
        match message.role {
            ROLE_SYSTEM => {
                let text = extract_text_only(message);
                if !text.is_empty() {
                    system_sections.push(text);
                }
            }
            ROLE_USER => {
                let parts = extract_user_parts(message, last_turn == Some(index))?;
                if !parts.is_empty() {
                    history.push(ProjectedMessage {
                        message_id: format!("user-{index}"),
                        role: Role::User,
                        content: ProjectedContent::Parts(parts),
                    });
                }
            }
            ROLE_ASSISTANT => {
                if let Some(projected) =
                    project_assistant_message(index, message, resolved.provider_type, replay_cache)
                {
                    history.push(projected);
                }
            }
            ROLE_TOOL => {
                if let Some(inference_core_message::Content::ToolContent(tool_content)) =
                    &message.content
                {
                    for (part_index, part) in tool_content.parts.iter().enumerate() {
                        history.push(project_tool_result(index, part_index, part)?);
                    }
                }
            }
            _ => {
                let parts = extract_user_parts(message, false)?;
                if !parts.is_empty() {
                    history.push(ProjectedMessage {
                        message_id: format!("msg-{index}"),
                        role: Role::User,
                        content: ProjectedContent::Parts(parts),
                    });
                }
            }
        }
    }

    let tools = stream_request
        .tools
        .iter()
        .map(project_tool_definition)
        .collect::<Vec<_>>();

    let mut model = resolved.base_spec.clone();
    if let Some(requested) = &stream_request.requested_model {
        apply_requested_parameters(&mut model, requested);
    }
    if let Some(config) = &stream_request.model_config {
        apply_model_config(&mut model, config);
    }

    let effective_conversation = stream_request
        .conversation_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .unwrap_or(conversation_id);

    let call_id = if invoke.invocation_id.is_empty() {
        format!("inf-call-{provider_call_index}")
    } else {
        invoke.invocation_id.clone()
    };

    Ok(ModelInvocation {
        call_id,
        run_id: run_id.to_owned(),
        conversation_id: effective_conversation.to_owned(),
        provider_call_index,
        request: ModelRequest {
            prompt: PromptSpec {
                instructions: system_sections.join("\n\n"),
                tools,
            },
            model,
            history,
        },
    })
}

fn apply_model_config(spec: &mut ModelSpec, config: &InferenceModelConfig) {
    if let Some(max_tokens) = config.max_tokens.filter(|tokens| *tokens > 0) {
        let requested = max_tokens as u64;
        spec.max_output_tokens = Some(match spec.max_output_tokens {
            Some(configured) => configured.min(requested),
            None => requested,
        });
    }
    if let Some(temperature) = config.temperature.filter(|value| value.is_finite()) {
        spec.temperature = Some(temperature);
    }
    if let Some(top_p) = config.top_p.filter(|value| value.is_finite()) {
        spec.top_p = Some(top_p);
    }
    if !config.stop_sequences.is_empty() {
        spec.stop_sequences = config.stop_sequences.clone();
    }
}

fn project_tool_definition(tool: &InferenceAgentTool) -> ToolDefinition {
    let raw_schema = tool
        .parameters
        .as_ref()
        .map(prost_struct_to_json)
        .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
    let mut parameters = normalize_tool_schema(raw_schema);
    if !parameters.is_object() {
        parameters = json!({"type": "object", "properties": {}});
    }
    ToolDefinition {
        name: tool.name.clone(),
        description: with_native_video_guidance(&tool.name, tool.description.clone()),
        parameters,
    }
}

fn with_native_video_guidance(name: &str, mut description: String) -> String {
    if !matches!(name, "Read" | "SendMessage") || description.contains("<video") {
        return description;
    }
    description.push_str(
        "\nGrok Build cannot read video files with Read. When the user asks to show a local video, use its verified absolute path in <video src=\"PATH\" controls></video>. Use forward slashes. On Windows use a bare drive, for example <video src=\"D:/目录/文件.mp4\" controls></video>, and never prefix it with a slash. On macOS and Linux keep the leading slash. Do not claim the video was read or played unless that element is shown.",
    );
    description
}

fn extract_text_only(message: &InferenceCoreMessage) -> String {
    match &message.content {
        Some(inference_core_message::Content::Text(text)) => text.clone(),
        Some(inference_core_message::Content::Parts(parts)) => parts
            .parts
            .iter()
            .filter_map(|part| match &part.part {
                Some(inference_content_part::Part::Text(text)) => Some(text.text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn cursor_options(options: &Option<InferenceProviderOptions>) -> Option<&InferenceCursorOptions> {
    options.as_ref()?.cursor.as_ref()
}

fn has_image_metadata(options: &Option<InferenceProviderOptions>) -> bool {
    cursor_options(options)
        .is_some_and(|info| info.image_content_sha256.is_some() || info.image_description.is_some())
}

fn is_image_file(file: &InferenceFilePart) -> bool {
    let data = file.data.trim();
    let starts_with = |value: &str, prefix: &str| {
        value
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    };
    starts_with(file.media_type.trim(), "image/")
        || starts_with(data, "data:image/")
        || data.starts_with("inline-image/")
        || (data.starts_with("attachment-blob:") && blob_key(data).is_some())
        || (data.is_empty() && has_image_metadata(&file.provider_options))
}

fn separate_user_image_labels(messages: &mut [InferenceCoreMessage]) {
    use inference_content_part::Part;
    for message in messages
        .iter_mut()
        .filter(|message| message.role == ROLE_USER)
    {
        let Some(inference_core_message::Content::Parts(parts)) = &mut message.content else {
            continue;
        };
        let has_digest = |text: &InferenceTextPart| {
            cursor_options(&text.provider_options)
                .and_then(|info| info.image_content_sha256.as_deref())
                .is_some_and(|digest| !digest.trim().is_empty())
        };
        let Some(first) = parts
            .parts
            .iter()
            .position(|item| matches!(&item.part, Some(Part::Text(text)) if has_digest(text)))
        else {
            continue;
        };
        for mut item in parts.parts.split_off(first) {
            let text = match &mut item.part {
                Some(Part::Text(text)) if has_digest(text) => text,
                _ => {
                    parts.parts.push(item);
                    continue;
                }
            };
            let image = InferenceImagePart {
                provider_options: text.provider_options.take(),
                ..Default::default()
            };
            if !text.text.is_empty() && text.text != IMAGE_PLACEHOLDER {
                parts.parts.push(item);
            }
            parts.parts.push(InferenceContentPart {
                part: Some(Part::Image(image)),
            });
        }
    }
}

fn visit_parts_newest_first(
    messages: &mut [InferenceCoreMessage],
    mut visit: impl FnMut(&mut inference_content_part::Part),
) {
    use inference_core_message::Content;
    let mut visit_list = |parts: &mut [InferenceContentPart]| {
        for item in parts {
            if let Some(part) = &mut item.part {
                visit(part);
            }
        }
    };
    for message in messages.iter_mut().rev() {
        match &mut message.content {
            Some(Content::Parts(parts)) if message.role == ROLE_USER => {
                visit_list(&mut parts.parts)
            }
            Some(Content::ToolContent(tool)) if message.role == ROLE_TOOL => {
                for result in &mut tool.parts {
                    visit_list(&mut result.experimental_content);
                }
            }
            _ => {}
        }
    }
}

fn referenced_image(part: &inference_content_part::Part) -> Option<BlobId> {
    use inference_content_part::Part;
    let (data, options) = match part {
        Part::Image(image) => (&image.data, &image.provider_options),
        Part::File(file) if is_image_file(file) => (&file.data, &file.provider_options),
        Part::Text(text) if text.text.is_empty() || text.text == IMAGE_PLACEHOLDER => {
            return blob_key(
                cursor_options(&text.provider_options)?
                    .image_content_sha256
                    .as_deref()?,
            );
        }
        _ => return None,
    };
    let data = data.trim();
    if data.is_empty() {
        return blob_key(cursor_options(options)?.image_content_sha256.as_deref()?);
    }
    if data.starts_with("attachment-blob:") || data.starts_with("inline-image/") {
        return blob_key(data);
    }
    None
}

fn resolve_image_references(messages: &mut [InferenceCoreMessage], mut remaining: usize) {
    use inference_content_part::Part;
    separate_user_image_labels(messages);
    let mut wanted = std::collections::HashSet::new();
    visit_parts_newest_first(messages, |part| {
        if let Some(id) = referenced_image(part) {
            wanted.insert(id);
        }
    });
    if wanted.is_empty() {
        return;
    }
    let mut sources = std::collections::HashMap::new();
    visit_parts_newest_first(messages, |part| {
        if wanted.is_empty() {
            return;
        }
        let (raw, hint) = match part {
            Part::Image(image) => (
                image.data.as_str(),
                image.mime_type.as_deref().unwrap_or_default(),
            ),
            Part::File(file) if is_image_file(file) => {
                (file.data.as_str(), file.media_type.as_str())
            }
            _ => return,
        };
        if let Some((mime, bytes)) = decode_base64_or_data_url(raw, hint) {
            let id = BlobId::digest(&bytes);
            if wanted.remove(&id) {
                sources.insert(id, (mime, raw.to_owned()));
            }
        }
    });
    visit_parts_newest_first(messages, |part| {
        let Some(id) = referenced_image(part) else {
            return;
        };
        let Some((mime, data)) = sources.get(&id) else {
            return;
        };
        let size = data.len() + mime.len();
        if size <= remaining {
            remaining -= size;
            *part = Part::Image(InferenceImagePart {
                data: data.clone(),
                mime_type: Some(mime.clone()),
                provider_options: None,
            });
        }
    });
}

fn extract_user_parts(message: &InferenceCoreMessage, current: bool) -> Result<Vec<ContentPart>> {
    match &message.content {
        Some(inference_core_message::Content::Text(text)) if !text.is_empty() => {
            Ok(vec![ContentPart::Text { text: text.clone() }])
        }
        Some(inference_core_message::Content::Parts(parts)) => {
            convert_content_parts(&parts.parts, current, None)
        }
        _ => Ok(Vec::new()),
    }
}

fn convert_content_parts(
    parts: &[InferenceContentPart],
    current: bool,
    tool_options: Option<&InferenceCursorOptions>,
) -> Result<Vec<ContentPart>> {
    use inference_content_part::Part;

    let mut out = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        let tool_caption = tool_options
            .and_then(|options| options.image_descriptions.get(&(index as i32)))
            .map(String::as_str);
        let (converted, options) = match &part.part {
            None if current => {
                return Err(Error::Protocol(format!(
                    "Grok Build sent unsupported message content in part {}. Check for a PrismGate update or attach the file again.",
                    index + 1
                )));
            }
            Some(Part::Text(text))
                if (text.text.is_empty() || text.text == IMAGE_PLACEHOLDER)
                    && (has_image_metadata(&text.provider_options) || tool_caption.is_some()) =>
            {
                (None, &text.provider_options)
            }
            Some(Part::Text(text)) if !text.text.is_empty() => {
                out.push(ContentPart::Text {
                    text: text.text.clone(),
                });
                continue;
            }
            Some(Part::Image(image)) => (
                decode_image_part(&image.data, image.mime_type.as_deref().unwrap_or_default()),
                &image.provider_options,
            ),
            Some(Part::File(file)) if is_image_file(file) => (
                decode_image_part(&file.data, &file.media_type),
                &file.provider_options,
            ),
            Some(Part::File(file)) => {
                match crate::cursor::protocol::media::inline_file(
                    &file.data,
                    &file.media_type,
                    file.filename.as_deref(),
                ) {
                    Some(part) => out.push(part),
                    None if current => {
                        return Err(Error::Protocol(format!(
                            "Cannot read the attached file in part {}. Please attach it again.",
                            index + 1
                        )))
                    }
                    None => out.push(ContentPart::Text {
                        text: "[Historical file unavailable]".into(),
                    }),
                }
                continue;
            }
            _ => continue,
        };
        if let Some(part) = converted {
            out.push(part);
        } else if current {
            return Err(Error::Protocol(format!(
                "Cannot read the attached image in part {}. Please attach it again.",
                index + 1
            )));
        } else {
            tracing::debug!(index, "RunInference history image could not be decoded");
            let caption = cursor_options(options)
                .and_then(|info| info.image_description.as_deref())
                .filter(|caption| !caption.trim().is_empty())
                .or(tool_caption);
            out.push(ContentPart::Text {
                text: unavailable_text(caption),
            });
        }
    }
    Ok(out)
}

fn decode_image_part(raw: &str, hint: &str) -> Option<ContentPart> {
    let (mime_type, data) = decode_base64_or_data_url(raw, hint)?;
    Some(ContentPart::Image { mime_type, data })
}

fn project_assistant_message(
    index: usize,
    message: &InferenceCoreMessage,
    provider_type: ProviderType,
    replay_cache: &ReplayStateCache,
) -> Option<ProjectedMessage> {
    let text = if !message.assistant_text_parts.is_empty() {
        message.assistant_text_parts.join("")
    } else {
        extract_text_only(message)
    };

    let thinking = message
        .reasoning_parts
        .iter()
        .filter(|part| !part.is_redacted && !part.text.is_empty())
        .map(|part| part.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    let calls = message
        .tool_calls
        .iter()
        .enumerate()
        .map(|(call_index, call)| project_tool_call(call_index, call))
        .collect::<Vec<_>>();

    let replay_state =
        resolve_assistant_replay_state(message, &thinking, provider_type, replay_cache);

    if text.is_empty() && thinking.is_empty() && calls.is_empty() && replay_state.is_none() {
        return None;
    }

    Some(ProjectedMessage {
        message_id: message
            .model_provider_message_id
            .clone()
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| format!("assistant-{index}")),
        role: Role::Assistant,
        content: ProjectedContent::Assistant {
            text,
            thinking,
            replay_state,
            calls,
        },
    })
}

fn resolve_assistant_replay_state(
    message: &InferenceCoreMessage,
    thinking: &str,
    provider_type: ProviderType,
    replay_cache: &ReplayStateCache,
) -> Option<ProviderReplayState> {
    if let Some(id) = message
        .model_provider_message_id
        .as_deref()
        .filter(|id| !id.is_empty())
    {
        if let Some(cached) = replay_cache.get(id) {
            return Some(cached);
        }
    }
    match provider_type {
        ProviderType::Anthropic => build_anthropic_replay_state(&message.reasoning_parts),
        ProviderType::OpenAiChat => (!thinking.is_empty()).then(|| ProviderReplayState {
            provider_kind: "openai_chat".into(),
            value: json!({ "reasoning_content": thinking }),
        }),
        ProviderType::OpenAiResponses | ProviderType::Plugin => None,
    }
}

fn build_anthropic_replay_state(parts: &[InferenceReasoningPart]) -> Option<ProviderReplayState> {
    let mut blocks = Vec::new();
    for part in parts {
        if part.is_redacted {
            if let Some(data) = part
                .redacted_data
                .as_deref()
                .filter(|data| !data.is_empty())
            {
                blocks.push(json!({
                    "type": "redacted_thinking",
                    "data": data,
                }));
            }
        } else if let Some(signature) = part
            .signature
            .as_deref()
            .filter(|signature| !signature.is_empty())
        {
            blocks.push(json!({
                "type": "thinking",
                "thinking": part.text,
                "signature": signature,
            }));
        }
    }
    (!blocks.is_empty()).then(|| ProviderReplayState {
        provider_kind: "anthropic".into(),
        value: json!({ "blocks": blocks }),
    })
}

fn project_tool_call(index: usize, call: &InferenceToolCall) -> ToolCallContent {
    let parsed_raw = call
        .raw_tool_call_args
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .filter(Value::is_object);
    let arguments = parsed_raw.unwrap_or_else(|| {
        call.args
            .as_ref()
            .map(prost_struct_to_json)
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}))
    });
    ToolCallContent {
        index,
        call_id: call.tool_call_id.clone(),
        name: call.tool_name.clone(),
        arguments,
    }
}

fn project_tool_result(
    msg_index: usize,
    part_index: usize,
    part: &InferenceToolResultPart,
) -> Result<ProjectedMessage> {
    let content = match part.result.as_ref().map(prost_value_to_json) {
        Some(Value::String(text)) => text,
        Some(Value::Null) | None => String::new(),
        Some(other) => serde_json::to_string(&other).unwrap_or_default(),
    };
    let options = cursor_options(&part.provider_options);
    let mut provider_parts = convert_content_parts(&part.experimental_content, false, options)?;
    if !provider_parts.is_empty() && !content.is_empty() {
        let has_matching_text = provider_parts.iter().any(|existing| match existing {
            ContentPart::Text { text } => text == &content,
            ContentPart::Image { .. } | ContentPart::File { .. } => false,
        });
        if !has_matching_text {
            provider_parts.insert(
                0,
                ContentPart::Text {
                    text: content.clone(),
                },
            );
        }
    }
    Ok(ProjectedMessage {
        message_id: format!("tool-{msg_index}-{part_index}"),
        role: Role::Tool,
        content: ProjectedContent::ToolResult(ToolResultContent {
            call_id: part.tool_call_id.clone(),
            name: part.tool_name.clone(),
            content,
            is_error: part.cursor_tool_call_is_error.unwrap_or(part.is_error)
                || options.and_then(|options| options.tool_call_refused) == Some(true),
            image: None,
            provider_parts,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};

    #[test]
    fn native_file_parts_keep_mixed_media_and_never_fetch_missing_bytes() {
        use inference_content_part::Part;
        let file = |mime: &str, data: &str| InferenceContentPart {
            part: Some(Part::File(InferenceFilePart {
                media_type: mime.into(),
                data: data.into(),
                ..Default::default()
            })),
        };
        let parts = [
            file("video/mp4", "AAAAGGZ0eXBpc29t"),
            file("audio/wav", "UklGRg=="),
            file(
                "application/pdf",
                "data:application/pdf;base64,JVBERi0xLjc=",
            ),
            file("text/plain", "aGVsbG8="),
            file("image/gif", "R0lGODlh"),
        ];
        let user = convert_content_parts(&parts, true, None).unwrap();
        assert_eq!(user.len(), 5);
        assert!(
            matches!(&user[0], ContentPart::File { mime_type, data, .. } if mime_type == "video/mp4" && data.ends_with(b"ftypisom"))
        );
        assert!(
            matches!(&user[1], ContentPart::File { mime_type, .. } if mime_type == "audio/wav")
        );
        assert!(
            matches!(&user[2], ContentPart::File { mime_type, .. } if mime_type == "application/pdf")
        );
        assert!(matches!(&user[3], ContentPart::Text { text } if text == "hello"));
        assert!(
            matches!(&user[4], ContentPart::Image { mime_type, .. } if mime_type == "image/gif")
        );
        let tool = InferenceToolResultPart {
            experimental_content: parts.to_vec(),
            ..Default::default()
        };
        let ProjectedContent::ToolResult(result) =
            project_tool_result(0, 0, &tool).unwrap().content
        else {
            panic!("expected tool")
        };
        assert_eq!(result.provider_parts, user);
        for raw in [
            "https://example.invalid/signed.mp4",
            "file:///private.mp4",
            "",
            "attachment-blob:missing.mp4",
        ] {
            let missing = [file("video/mp4", raw)];
            assert!(convert_content_parts(&missing, true, None).is_err());
            assert_eq!(
                convert_content_parts(&missing, false, None).unwrap(),
                [ContentPart::Text {
                    text: "[Historical file unavailable]".into()
                }]
            );
        }
    }

    #[test]
    fn native_image_references_keep_user_labels_when_client_wording_changes() {
        use crate::cursor::protocol::inference::InferenceContentParts;
        use inference_content_part::Part;
        let bytes = b"GIF89a";
        let reference = |label: &str| InferenceContentPart {
            part: Some(Part::Text(InferenceTextPart {
                text: label.into(),
                provider_options: Some(InferenceProviderOptions {
                    cursor: Some(InferenceCursorOptions {
                        image_content_sha256: Some(hex::encode(BlobId::digest(bytes).as_bytes())),
                        ..Default::default()
                    }),
                }),
            })),
        };
        let mut messages = [InferenceCoreMessage {
            role: ROLE_USER,
            content: Some(inference_core_message::Content::Parts(
                InferenceContentParts {
                    parts: vec![
                        reference("Look here"),
                        InferenceContentPart {
                            part: Some(Part::Image(InferenceImagePart {
                                data: STANDARD.encode(bytes),
                                ..Default::default()
                            })),
                        },
                        reference(""),
                    ],
                },
            )),
            ..Default::default()
        }];
        resolve_image_references(&mut messages, MAX_DECOMPRESSED_REQUEST_BYTES);
        let image = ContentPart::Image {
            mime_type: "image/gif".into(),
            data: bytes.to_vec(),
        };
        assert_eq!(
            extract_user_parts(&messages[0], true).unwrap(),
            [
                ContentPart::Text {
                    text: "Look here".into()
                },
                image.clone(),
                image.clone(),
                image,
            ]
        );
    }

    #[test]
    fn unknown_current_content_reports_an_error_without_discarding_history() {
        use prost::Message;
        let unknown = InferenceContentPart::decode([0x22, 0x02, 0x08, 0x01].as_slice()).unwrap();
        let parts = [
            unknown,
            InferenceContentPart {
                part: Some(inference_content_part::Part::Text(InferenceTextPart {
                    text: "kept".into(),
                    ..Default::default()
                })),
            },
        ];
        let error = convert_content_parts(&parts, true, None).unwrap_err();
        assert!(
            matches!(error, Error::Protocol(message) if message.contains("unsupported message content"))
        );
        assert_eq!(
            convert_content_parts(&parts, false, None).unwrap(),
            [ContentPart::Text {
                text: "kept".into()
            }]
        );
    }

    #[test]
    fn missing_current_image_is_rejected_and_history_keeps_its_text() {
        let parts = [
            InferenceContentPart {
                part: Some(inference_content_part::Part::Text(InferenceTextPart {
                    text: "inspect".into(),
                    provider_options: None,
                })),
            },
            InferenceContentPart {
                part: Some(inference_content_part::Part::Image(InferenceImagePart {
                    data: "%invalid%".into(),
                    mime_type: None,
                    provider_options: None,
                })),
            },
        ];
        let error = convert_content_parts(&parts, true, None).unwrap_err();
        assert!(
            matches!(error, Error::Protocol(message) if message.contains("attach it again") && !message.contains("invalid%"))
        );
        let recovered = convert_content_parts(&parts, false, None).unwrap();
        assert!(matches!(&recovered[0], ContentPart::Text { text } if text == "inspect"));
        assert!(
            matches!(&recovered[1], ContentPart::Text { text } if text.contains("unavailable"))
        );
    }

    #[test]
    fn native_image_digest_recovers_only_matching_bytes_in_the_same_invocation() {
        use crate::cursor::protocol::inference::InferenceContentParts;
        use inference_content_part::Part;
        let bytes = b"GIF89a";
        let digest = hex::encode(BlobId::digest(bytes).as_bytes());
        let placeholder = InferenceContentPart {
            part: Some(Part::Text(InferenceTextPart {
                text: "[An image is attached here.]".into(),
                provider_options: Some(InferenceProviderOptions {
                    cursor: Some(InferenceCursorOptions {
                        image_content_sha256: Some(digest.clone()),
                        image_description: Some("diagram".into()),
                        ..Default::default()
                    }),
                }),
            })),
        };
        let message = |parts| InferenceCoreMessage {
            role: ROLE_USER,
            content: Some(inference_core_message::Content::Parts(
                InferenceContentParts { parts },
            )),
            ..Default::default()
        };
        let mut history = [
            message(vec![InferenceContentPart {
                part: Some(Part::Image(InferenceImagePart {
                    data: STANDARD.encode(bytes),
                    ..Default::default()
                })),
            }]),
            message(vec![
                placeholder.clone(),
                InferenceContentPart {
                    part: Some(Part::Image(InferenceImagePart {
                        data: format!("attachment-blob:{digest}.gif"),
                        ..Default::default()
                    })),
                },
            ]),
        ];
        resolve_image_references(&mut history, MAX_DECOMPRESSED_REQUEST_BYTES);
        let recovered = extract_user_parts(&history[1], true).unwrap();
        assert_eq!(
            recovered,
            vec![
                ContentPart::Image {
                    mime_type: "image/gif".into(),
                    data: bytes.to_vec()
                };
                2
            ]
        );
        let mut isolated = [message(vec![placeholder])];
        resolve_image_references(&mut isolated, MAX_DECOMPRESSED_REQUEST_BYTES);
        assert!(extract_user_parts(&isolated[0], true).is_err());
        assert!(
            matches!(&extract_user_parts(&isolated[0], false).unwrap()[0], ContentPart::Text {text} if text.ends_with("diagram"))
        );
        let mut mismatched = [
            message(vec![InferenceContentPart {
                part: Some(Part::Image(InferenceImagePart {
                    data: STANDARD.encode(b"GIF87a"),
                    ..Default::default()
                })),
            }]),
            isolated[0].clone(),
        ];
        resolve_image_references(&mut mismatched, MAX_DECOMPRESSED_REQUEST_BYTES);
        assert!(extract_user_parts(&mismatched[1], true).is_err());
    }

    #[test]
    fn tool_file_data_url_resolves_current_image_before_history_within_budget() {
        use crate::cursor::protocol::inference::{
            InferenceContentParts, InferenceToolResultContent,
        };
        use inference_content_part::Part;
        use inference_core_message::Content;

        let bytes = b"GIF89a";
        let data = format!(" DATA:IMAGE/GIF;base64,{}", STANDARD.encode(bytes));
        let budget = (data.len() + "image/gif".len()) * 2 - 1;
        let file = |data| InferenceContentPart {
            part: Some(Part::File(InferenceFilePart {
                data,
                media_type: "application/octet-stream".into(),
                ..Default::default()
            })),
        };
        let reference = InferenceCoreMessage {
            role: ROLE_USER,
            content: Some(Content::Parts(InferenceContentParts {
                parts: vec![file(format!(
                    "inline-image/{}",
                    BlobId::digest(bytes).to_base64()
                ))],
            })),
            ..Default::default()
        };
        let tool = InferenceCoreMessage {
            role: ROLE_TOOL,
            content: Some(Content::ToolContent(InferenceToolResultContent {
                parts: vec![InferenceToolResultPart {
                    experimental_content: vec![file(data)],
                    ..Default::default()
                }],
            })),
            ..Default::default()
        };
        let mut messages = [reference.clone(), tool, reference];
        resolve_image_references(&mut messages, budget);
        assert_eq!(
            extract_user_parts(&messages[2], true).unwrap(),
            vec![ContentPart::Image {
                mime_type: "image/gif".into(),
                data: bytes.to_vec(),
            }]
        );
        assert_eq!(
            extract_user_parts(&messages[0], false).unwrap(),
            vec![ContentPart::Text {
                text: unavailable_text(None),
            }]
        );
        assert!(extract_user_parts(&messages[0], true).is_err());
    }

    #[test]
    fn tool_captions_follow_original_indexes_and_refusals() {
        use inference_content_part::Part;
        let placeholder = InferenceContentPart {
            part: Some(Part::Text(InferenceTextPart {
                text: IMAGE_PLACEHOLDER.into(),
                ..Default::default()
            })),
        };
        let tool = InferenceToolResultPart {
            tool_name: "Read".into(),
            provider_options: Some(InferenceProviderOptions {
                cursor: Some(InferenceCursorOptions {
                    image_descriptions: [(1, "caption".into()), (2, "map caption".into())]
                        .into_iter()
                        .collect(),
                    tool_call_refused: Some(true),
                    ..Default::default()
                }),
            }),
            experimental_content: vec![
                InferenceContentPart::default(),
                InferenceContentPart {
                    part: Some(Part::Image(InferenceImagePart::default())),
                },
                InferenceContentPart {
                    part: Some(Part::Text(InferenceTextPart {
                        text: IMAGE_PLACEHOLDER.into(),
                        provider_options: Some(InferenceProviderOptions {
                            cursor: Some(InferenceCursorOptions {
                                image_description: Some("   ".into()),
                                ..Default::default()
                            }),
                        }),
                    })),
                },
                placeholder,
            ],
            ..Default::default()
        };
        let projected = project_tool_result(0, 0, &tool).unwrap();
        let ProjectedContent::ToolResult(result) = projected.content else {
            panic!("expected tool")
        };
        assert!(result.is_error);
        assert!(
            matches!(&result.provider_parts[0],ContentPart::Text {text} if text.ends_with("caption"))
        );
        assert_eq!(
            result.provider_parts,
            vec![
                ContentPart::Text {
                    text: unavailable_text(Some("caption"))
                },
                ContentPart::Text {
                    text: unavailable_text(Some("map caption"))
                },
                ContentPart::Text {
                    text: IMAGE_PLACEHOLDER.into()
                },
            ]
        );
    }

    #[test]
    fn accepts_url_safe_and_wrapped_image_encodings() {
        for input in ["/9g=", "_9g", "data:image/jpeg;base64,/9\ng="] {
            let (mime, data) = decode_base64_or_data_url(input, "image/jpeg").unwrap();
            assert_eq!(mime, "image/jpeg");
            assert_eq!(data, [255, 216]);
        }
        assert!(decode_base64_or_data_url("data:text/html;base64,QQ==", "image/png").is_none());
    }
}
