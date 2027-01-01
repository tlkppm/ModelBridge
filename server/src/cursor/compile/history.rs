use std::collections::{HashMap, HashSet};

use crate::{
    cursor::protocol::{image, proto::agent::v1 as pb},
    model::{
        CanonicalMessage, ContentPart, MessageContent, Origin, Role, ToolCallContent,
        ToolResultContent, ToolRoundId,
    },
    store::BlobId,
    Result,
};
use pb::{
    conversation_history_assistant_content::Content as AssistantContent,
    conversation_history_message::Message,
    conversation_history_tool_result_content::Content as ToolContent,
    conversation_history_user_content::Content as UserContent,
};

pub(super) fn sources(
    request: &pb::AgentRunRequest,
) -> (
    Option<&pb::ConversationHistory>,
    Option<&pb::ConversationHistory>,
) {
    let Some(pb::conversation_action::Action::UserMessageAction(action)) = request
        .action
        .as_ref()
        .and_then(|action| action.action.as_ref())
    else {
        return (None, None);
    };
    (
        action
            .conversation_history
            .as_ref()
            .filter(|history| !history.messages.is_empty()),
        action
            .trailing_conversation_history
            .as_ref()
            .filter(|history| !history.messages.is_empty()),
    )
}

pub(super) fn merge(
    base: &mut Vec<CanonicalMessage>,
    primary: Option<&pb::ConversationHistory>,
    trailing: Option<&pb::ConversationHistory>,
) -> Result<(usize, usize)> {
    let primary = decode(primary.filter(|_| base.is_empty()));
    let trailing = decode(trailing);
    if primary.is_empty() && trailing.is_empty() {
        return Ok((0, 0));
    }
    let primary_len = primary.len();
    let overlap = suffix_overlap(primary.iter(), &trailing);
    let messages = primary
        .into_iter()
        .chain(trailing.into_iter().skip(overlap));
    let known = base
        .iter()
        .flat_map(|message| match &message.content {
            MessageContent::Assistant { tool_calls, .. } => tool_calls.as_slice(),
            _ => &[],
        })
        .map(|call| (call.call_id.as_str(), call.name.as_str()))
        .collect::<HashMap<_, _>>();
    let (mut incoming, imported) = pair_tools(messages, primary_len, &known);
    if !base.is_empty() {
        let overlap = suffix_overlap(base.iter().map(|message| &message.content), &incoming);
        incoming.drain(..overlap);
        incoming.retain_mut(|content| match content {
            MessageContent::Assistant { tool_calls, .. } if !tool_calls.is_empty() => {
                retain_calls(tool_calls, |call| {
                    !known.contains_key(call.call_id.as_str())
                });
                !tool_calls.is_empty()
            }
            MessageContent::ToolResult(result) => !known.contains_key(result.call_id.as_str()),
            _ => true,
        });
    }
    let appended = incoming.len() - imported;
    for mut content in incoming {
        let (role, origin) = match &content {
            MessageContent::Parts { .. } => (Role::User, Origin::User),
            MessageContent::Assistant { .. } => (Role::Assistant, Origin::Assistant),
            MessageContent::ToolResult(_) => (Role::Tool, Origin::Tool),
        };
        let digest = BlobId::digest(&serde_json::to_vec(&content)?);
        let message_id = format!("cursor-history:{}:{}", digest.to_base64(), base.len());
        if let MessageContent::Assistant {
            tool_calls,
            tool_round_id,
            ..
        } = &mut content
        {
            if !tool_calls.is_empty() {
                *tool_round_id = Some(ToolRoundId::new(format!("{message_id}:tool-round")));
            }
        }
        base.push(CanonicalMessage {
            message_id,
            role,
            origin,
            content,
            runtime_event_id: None,
        });
    }
    Ok((imported, appended))
}

fn decode(history: Option<&pb::ConversationHistory>) -> Vec<MessageContent> {
    history
        .into_iter()
        .flat_map(|history| &history.messages)
        .filter_map(|message| match message.message.as_ref()? {
            Message::User(user) => {
                let parts = user
                    .content
                    .iter()
                    .filter_map(|part| {
                        Some(match part.content.as_ref()? {
                            UserContent::Text(text) => ContentPart::Text {
                                text: text.text.clone(),
                            },
                            UserContent::Image(image) => image_part(image),
                        })
                    })
                    .collect::<Vec<_>>();
                (!parts.is_empty()).then_some(MessageContent::Parts { parts })
            }
            Message::Assistant(assistant) => Some(decode_assistant(assistant)),
            Message::Tool(tool) => Some(tool_result(tool)),
        })
        .collect()
}

fn decode_assistant(assistant: &pb::ConversationHistoryAssistantMessage) -> MessageContent {
    let mut text = String::new();
    let mut thinking = String::new();
    let mut tool_calls = Vec::new();
    let mut ids = HashSet::new();
    for part in assistant
        .content
        .iter()
        .filter_map(|part| part.content.as_ref())
    {
        match part {
            AssistantContent::Text(part) => text.push_str(&part.text),
            AssistantContent::Reasoning(part) => thinking.push_str(&part.text),
            AssistantContent::RedactedReasoning(_) => {}
            AssistantContent::ToolCall(call) => {
                if call.tool_call_id.trim().is_empty() || call.tool_name.trim().is_empty() {
                    continue;
                }
                let Ok(arguments) = serde_json::from_str::<serde_json::Value>(&call.args_json)
                else {
                    continue;
                };
                if arguments.is_object() && ids.insert(call.tool_call_id.as_str()) {
                    tool_calls.push(ToolCallContent {
                        index: tool_calls.len(),
                        call_id: call.tool_call_id.clone(),
                        name: call.tool_name.clone(),
                        arguments,
                    });
                }
            }
        }
    }
    MessageContent::Assistant {
        text,
        thinking,
        tool_calls,
        tool_round_id: None,
        replay_state: None,
    }
}

fn pair_tools(
    messages: impl Iterator<Item = MessageContent>,
    primary_len: usize,
    known: &HashMap<&str, &str>,
) -> (Vec<MessageContent>, usize) {
    let mut incoming = Vec::new();
    let mut imported = 0;
    let mut push = |index, content| {
        imported += usize::from(index < primary_len);
        incoming.push(content);
    };
    let mut completed = HashMap::new();
    let mut messages = messages.enumerate().peekable();
    while let Some((index, mut message)) = messages.next() {
        let MessageContent::Assistant {
            text,
            thinking,
            tool_calls,
            ..
        } = &mut message
        else {
            if let MessageContent::ToolResult(tool) = message {
                if let Some(parts) = unpaired(tool, known, &completed) {
                    push(index, parts);
                }
            } else {
                push(index, message);
            }
            continue;
        };
        let calls = tool_calls
            .iter()
            .map(|call| ((call.call_id.as_str(), call.name.as_str()), call.index))
            .collect::<HashMap<_, _>>();
        let mut paired = vec![false; tool_calls.len()];
        let mut matched = Vec::new();
        let mut unmatched = Vec::new();
        while let Some((ordinal, MessageContent::ToolResult(tool))) =
            messages.next_if(|(_, next)| matches!(next, MessageContent::ToolResult(_)))
        {
            let key = (tool.call_id.as_str(), tool.name.as_str());
            let position = calls.get(&key).filter(|_| {
                !completed.contains_key(key.0) && known.get(key.0).is_none_or(|name| *name == key.1)
            });
            if let Some(&position) = position {
                completed.insert(tool.call_id.clone(), tool.name.clone());
                paired[position] = true;
                matched.push((ordinal, MessageContent::ToolResult(tool)));
            } else if let Some(parts) = unpaired(tool, known, &completed) {
                unmatched.push((ordinal, parts));
            }
        }
        retain_calls(tool_calls, |call| paired[call.index]);
        if !text.is_empty() || !thinking.is_empty() || !tool_calls.is_empty() {
            push(index, message);
        }
        for (ordinal, content) in matched.into_iter().chain(unmatched) {
            push(ordinal, content);
        }
    }
    (incoming, imported)
}

fn retain_calls(calls: &mut Vec<ToolCallContent>, keep: impl Fn(&ToolCallContent) -> bool) {
    calls.retain(keep);
    for (index, call) in calls.iter_mut().enumerate() {
        call.index = index;
    }
}

fn unpaired(
    tool: ToolResultContent,
    known: &HashMap<&str, &str>,
    completed: &HashMap<String, String>,
) -> Option<MessageContent> {
    if known.get(tool.call_id.as_str()).copied() == Some(tool.name.as_str())
        || completed.get(&tool.call_id) == Some(&tool.name)
    {
        return None;
    }
    let mut parts = tool.provider_parts;
    if parts.is_empty() && !tool.content.is_empty() {
        parts.push(ContentPart::Text { text: tool.content });
    }
    if parts.is_empty() {
        return None;
    }
    parts.insert(
        0,
        ContentPart::Text {
            text: "[Historical tool result]".into(),
        },
    );
    Some(MessageContent::Parts { parts })
}

fn tool_parts(tool: &pb::ConversationHistoryToolMessage) -> Vec<ContentPart> {
    tool.content
        .iter()
        .filter_map(|part| part.content.as_ref())
        .map(|part| match part {
            ToolContent::Text(text) => ContentPart::Text {
                text: text.text.clone(),
            },
            ToolContent::Image(image) => image_part(image),
        })
        .collect()
}

fn tool_result(tool: &pb::ConversationHistoryToolMessage) -> MessageContent {
    let mut provider_parts = tool_parts(tool);
    let content = provider_parts
        .iter()
        .filter_map(|part| match part {
            ContentPart::Text { text } => Some(text.as_str()),
            ContentPart::Image { .. } | ContentPart::File { .. } => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    if matches!(provider_parts.as_slice(), [ContentPart::Text { .. }]) {
        provider_parts.clear();
    }
    MessageContent::ToolResult(ToolResultContent {
        call_id: tool.tool_call_id.clone(),
        name: tool.tool_name.clone(),
        content,
        is_error: tool.is_error.unwrap_or_default(),
        image: None,
        provider_parts,
    })
}

fn image_part(image: &pb::ConversationHistoryImageContent) -> ContentPart {
    match image::decode_base64_or_data_url(
        &image.data,
        image.mime_type.as_deref().unwrap_or_default(),
    ) {
        Some((mime_type, data)) => ContentPart::Image { mime_type, data },
        None => ContentPart::Text {
            text: image::UNAVAILABLE.into(),
        },
    }
}

fn suffix_overlap<'a>(
    base: impl ExactSizeIterator<Item = &'a MessageContent>,
    incoming: &[MessageContent],
) -> usize {
    let skip = base.len().saturating_sub(incoming.len());
    let count = base.len() - skip;
    let advance = |mut matched: usize, content: &MessageContent, fallback: &[usize]| {
        while matched > 0 && !same_content(content, &incoming[matched]) {
            matched = fallback[matched - 1];
        }
        matched + usize::from(same_content(content, &incoming[matched]))
    };
    let mut fallback = vec![0; count];
    for index in 1..count {
        fallback[index] = advance(fallback[index - 1], &incoming[index], &fallback);
    }
    base.skip(skip)
        .fold(0, |matched, content| advance(matched, content, &fallback))
}

fn same_content(left: &MessageContent, right: &MessageContent) -> bool {
    match (left, right) {
        (
            MessageContent::Assistant {
                text,
                thinking,
                tool_calls,
                ..
            },
            MessageContent::Assistant {
                text: other_text,
                thinking: other_thinking,
                tool_calls: other_calls,
                ..
            },
        ) => text == other_text && thinking == other_thinking && tool_calls == other_calls,
        _ => left == right,
    }
}
