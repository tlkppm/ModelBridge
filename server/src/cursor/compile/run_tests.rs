use super::*;
use crate::model::{project_messages, ProjectedContent};
use pb::{
    conversation_history_assistant_content::Content as AssistantPart,
    conversation_history_message::Message as Entry,
    conversation_history_tool_result_content::Content as ToolPart,
    conversation_history_user_content::Content as UserPart,
};

fn request(text: &str, message_id: &str, subagent: Option<&str>) -> pb::AgentRunRequest {
    pb::AgentRunRequest {
        conversation_id: Some("child-conversation".into()),
        subagent_type_name: subagent.map(str::to_owned),
        action: Some(pb::ConversationAction {
            action: Some(pb::conversation_action::Action::UserMessageAction(
                pb::UserMessageAction {
                    user_message: Some(pb::UserMessage {
                        text: text.into(),
                        message_id: message_id.into(),
                        mode: pb::AgentMode::Agent as i32,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn project(request: &pb::AgentRunRequest) -> Result<ActionProjection> {
    let conversation_id =
        ConversationId::new(request.conversation_id.as_deref().unwrap_or("test-request"));
    action(request, &conversation_id)
}

#[test]
fn subagent_without_message_id_receives_a_stable_user_identity() {
    let request = request("Inspect the project", "", Some("generalPurpose"));
    let projection = project(&request).unwrap();
    let user = projection.turn_user.unwrap();
    assert!(projection.starts_turn);
    assert!(user.message_id.starts_with("subagent-user:"));
    assert_eq!(user.text, "Inspect the project");
    assert_eq!(
        projection.input_id,
        Some(format!("cursor:user:{}", user.message_id))
    );
    let Some(pb::conversation_action::Action::UserMessageAction(original)) =
        request.action.unwrap().action
    else {
        panic!("expected a user message action")
    };
    assert!(original.user_message.unwrap().message_id.is_empty());
}

#[test]
fn main_conversation_still_requires_a_user_message_id() {
    assert!(matches!(
        project(&request("Inspect the project", "", None)),
        Err(Error::Protocol(error)) if error == "Cursor user message action has no message_id"
    ));
}

#[test]
fn existing_user_message_ids_are_preserved() {
    for subagent in [None, Some("generalPurpose")] {
        let projection =
            project(&request("Inspect the project", "client-message", subagent)).unwrap();
        assert_eq!(
            projection.input_id.as_deref(),
            Some("cursor:user:client-message")
        );
        assert_eq!(projection.turn_user.unwrap().message_id, "client-message");
    }
}

#[test]
fn subagent_retry_identity_does_not_depend_on_execution_metadata() {
    let mut first = request("Inspect the project", "", Some("generalPurpose"));
    first.run_id = Some("first-run".into());
    first.agent_session_id = Some("first-session".into());
    let mut retry = first.clone();
    retry.run_id = Some("retry-run".into());
    retry.agent_session_id = Some("retry-session".into());
    assert_eq!(
        project(&first).unwrap().input_id,
        project(&retry).unwrap().input_id
    );
}

#[test]
fn subagent_conversations_and_prompts_have_distinct_input_identities() {
    let first = request("Inspect the project", "", Some("generalPurpose"));
    let mut other_conversation = first.clone();
    other_conversation.conversation_id = Some("another-child-conversation".into());
    let other_prompt = request("Inspect the tests", "", Some("generalPurpose"));
    let identity = project(&first).unwrap().input_id;
    assert_ne!(identity, project(&other_conversation).unwrap().input_id);
    assert_ne!(identity, project(&other_prompt).unwrap().input_id);
}

#[test]
fn empty_checkpoint_and_absent_checkpoint_have_the_same_subagent_identity() {
    let first = request("Inspect the project", "", Some("generalPurpose"));
    let mut retry = first.clone();
    retry.conversation_state = Some(pb::ConversationStateStructure::default());
    assert_eq!(
        project(&first).unwrap().input_id,
        project(&retry).unwrap().input_id
    );
}

#[test]
fn subagent_follow_up_identity_changes_with_checkpoint_history() {
    let first = request("continue", "", Some("generalPurpose"));
    let identity = project(&first).unwrap().input_id;
    for state in [
        pb::ConversationStateStructure {
            root_prompt_messages_json: vec![vec![1]],
            ..Default::default()
        },
        pb::ConversationStateStructure {
            turns: vec![vec![2]],
            ..Default::default()
        },
        pb::ConversationStateStructure {
            summary: Some(vec![3]),
            ..Default::default()
        },
    ] {
        let mut follow_up = first.clone();
        follow_up.conversation_state = Some(state);
        assert_ne!(identity, project(&follow_up).unwrap().input_id);
    }
}

#[test]
fn mutable_checkpoint_maps_do_not_change_subagent_input_identity() {
    let mut first = request("Inspect the project", "", Some("generalPurpose"));
    let mut state = pb::ConversationStateStructure::default();
    state.file_states.insert("first.rs".into(), vec![1]);
    state.file_states.insert("second.rs".into(), vec![2]);
    first.conversation_state = Some(state);
    let mut retry = first.clone();
    let state = retry.conversation_state.as_mut().unwrap();
    state.file_states.clear();
    state.file_states.insert("second.rs".into(), vec![3]);
    state.file_states.insert("first.rs".into(), vec![4]);
    assert_eq!(
        project(&first).unwrap().input_id,
        project(&retry).unwrap().input_id
    );
}

fn history(entries: impl IntoIterator<Item = Entry>) -> pb::ConversationHistory {
    pb::ConversationHistory {
        messages: entries
            .into_iter()
            .map(|message| pb::ConversationHistoryMessage {
                message: Some(message),
            })
            .collect(),
        ..Default::default()
    }
}

fn user_entry(text: &str) -> Entry {
    Entry::User(pb::ConversationHistoryUserMessage {
        content: vec![pb::ConversationHistoryUserContent {
            content: Some(UserPart::Text(pb::ConversationHistoryTextContent {
                text: text.into(),
            })),
        }],
    })
}

fn assistant_entry(calls: &[(&str, &str)]) -> Entry {
    Entry::Assistant(pb::ConversationHistoryAssistantMessage {
        content: calls
            .iter()
            .map(|&(id, args)| pb::ConversationHistoryAssistantContent {
                content: Some(AssistantPart::ToolCall(pb::ConversationHistoryToolCall {
                    tool_call_id: id.into(),
                    tool_name: "Read".into(),
                    args_json: args.into(),
                })),
            })
            .collect(),
    })
}

fn tool_entry(id: &str, name: &str, parts: Vec<ToolPart>) -> Entry {
    Entry::Tool(pb::ConversationHistoryToolMessage {
        tool_call_id: id.into(),
        tool_name: name.into(),
        content: parts
            .into_iter()
            .map(|content| pb::ConversationHistoryToolResultContent {
                content: Some(content),
            })
            .collect(),
        ..Default::default()
    })
}

fn tool_text(text: &str) -> ToolPart {
    ToolPart::Text(pb::ConversationHistoryTextContent { text: text.into() })
}

fn image(data: &str) -> pb::ConversationHistoryImageContent {
    pb::ConversationHistoryImageContent {
        data: data.into(),
        mime_type: None,
    }
}

#[test]
fn history_uses_the_longest_boundary_overlap_and_preserves_a_repeated_follow_up() {
    let primary = history(["old", "a", "b", "a"].map(user_entry));
    let trailing = history(["a", "b", "a", "a", "new"].map(user_entry));
    let mut base = Vec::new();
    assert_eq!(
        history::merge(&mut base, Some(&primary), Some(&trailing)).unwrap(),
        (4, 2)
    );
    assert_eq!(base.len(), 6);
    assert_eq!(base[3].content, base[4].content);
    assert_ne!(base[3].message_id, base[4].message_id);
    let saved = base.clone();
    let other = history([user_entry("ignored")]);
    assert_eq!(
        history::merge(&mut base, Some(&other), Some(&trailing)).unwrap(),
        (0, 0)
    );
    assert_eq!(base, saved);
}

#[test]
fn history_pairs_parallel_calls_across_the_overlap_and_replays_native_images() {
    let first_result = tool_entry("second", "Read", vec![tool_text("done")]);
    let primary = history([
        Entry::User(pb::ConversationHistoryUserMessage {
            content: vec![pb::ConversationHistoryUserContent {
                content: Some(UserPart::Image(image("R0lGODlh"))),
            }],
        }),
        assistant_entry(&[("missing", "{}"), ("first", "{}"), ("second", "{}")]),
        first_result.clone(),
    ]);
    let trailing = history([
        first_result,
        tool_entry(
            "first",
            "Read",
            vec![
                ToolPart::Image(image("data:image/gif;base64,R0lGODlh")),
                tool_text("caption"),
                ToolPart::Image(image("invalid!")),
            ],
        ),
        user_entry("continue"),
    ]);
    let mut request = request("next", "message", None);
    let Some(pb::conversation_action::Action::UserMessageAction(action)) =
        request.action.as_mut().unwrap().action.as_mut()
    else {
        panic!("expected a user action")
    };
    action.conversation_history = Some(primary);
    action.trailing_conversation_history = Some(trailing);
    let (primary, trailing) = history::sources(&request);
    let mut base = Vec::new();
    assert_eq!(
        history::merge(&mut base, primary, trailing).unwrap(),
        (3, 2)
    );
    assert!(project(&request).unwrap().starts_turn);
    assert!(base
        .iter()
        .all(|message| message.runtime_event_id.is_none()));
    let projected = project_messages(&base).unwrap();
    assert_eq!(projected.len(), 5);
    let gif = ContentPart::Image {
        mime_type: "image/gif".into(),
        data: b"GIF89a".to_vec(),
    };
    assert_eq!(
        projected[0].content,
        ProjectedContent::Parts(vec![gif.clone()])
    );
    let ProjectedContent::Assistant { calls, .. } = &projected[1].content else {
        panic!("expected a completed assistant round")
    };
    assert_eq!(calls.len(), 2);
    assert_eq!((calls[0].index, calls[0].call_id.as_str()), (0, "first"));
    assert_eq!((calls[1].index, calls[1].call_id.as_str()), (1, "second"));
    assert!(
        matches!(&projected[2].content, ProjectedContent::ToolResult(result) if result.call_id == "second")
    );
    let ProjectedContent::ToolResult(result) = &projected[3].content else {
        panic!("expected a replayed image result")
    };
    assert_eq!(result.call_id, "first");
    assert_eq!(
        result.provider_parts,
        vec![
            gif,
            ContentPart::Text {
                text: "caption".into()
            },
            ContentPart::Text {
                text: "[Historical image unavailable]".into()
            },
        ]
    );
    let saved = base.clone();
    assert_eq!(
        history::merge(&mut base, primary, trailing).unwrap(),
        (0, 0)
    );
    assert_eq!(base, saved);
}

#[test]
fn mismatches_do_not_consume_calls_and_orphan_images_remain_replay_only() {
    let valid = tool_entry("call", "Read", vec![tool_text("valid")]);
    let primary = history([
        assistant_entry(&[("call", "{}"), ("invalid", "[]"), ("pending", "{}")]),
        tool_entry("call", "Other", vec![ToolPart::Image(image("R0lGODlh"))]),
        valid.clone(),
        valid,
        tool_entry("invalid", "Read", vec![tool_text("unpaired")]),
        tool_entry("call", "Other", vec![tool_text("later mismatch")]),
    ]);
    let mut base = Vec::new();
    assert_eq!(
        history::merge(&mut base, Some(&primary), None).unwrap(),
        (5, 0)
    );
    let projected = project_messages(&base).unwrap();
    assert!(
        matches!(&projected[0].content, ProjectedContent::Assistant { calls, .. } if calls.len() == 1 && calls[0].call_id == "call")
    );
    assert!(
        matches!(&projected[1].content, ProjectedContent::ToolResult(result) if result.content == "valid")
    );
    assert!(projected[2..]
        .iter()
        .all(|message| message.role == Role::User));
    let marker = ContentPart::Text {
        text: "[Historical tool result]".into(),
    };
    assert_eq!(
        projected[2].content,
        ProjectedContent::Parts(vec![
            marker.clone(),
            ContentPart::Image {
                mime_type: "image/gif".into(),
                data: b"GIF89a".to_vec(),
            }
        ])
    );
    assert_eq!(
        projected[3].content,
        ProjectedContent::Parts(vec![
            marker.clone(),
            ContentPart::Text {
                text: "unpaired".into()
            }
        ])
    );
    assert_eq!(
        projected[4].content,
        ProjectedContent::Parts(vec![
            marker,
            ContentPart::Text {
                text: "later mismatch".into()
            }
        ])
    );
    assert_eq!(
        history::merge(&mut base, None, Some(&primary)).unwrap(),
        (0, 0)
    );
}

#[test]
fn trailing_orphan_results_replay_once_after_an_existing_checkpoint() {
    let mut base = vec![CanonicalMessage::text(
        "root",
        Role::User,
        Origin::User,
        "existing",
    )];
    let ignored = history([user_entry("superseded")]);
    let trailing = history([
        user_entry("existing"),
        tool_entry("orphan", "Read", vec![tool_text("earlier result")]),
    ]);
    assert_eq!(
        history::merge(&mut base, Some(&ignored), Some(&trailing)).unwrap(),
        (0, 1)
    );
    assert_eq!(base[0].message_id, "root");
    assert_eq!(base[1].origin, Origin::User);
    assert_eq!(base[1].role, Role::User);
    assert!(base[1].runtime_event_id.is_none());
    let saved = base.clone();
    assert_eq!(
        history::merge(&mut base, None, Some(&trailing)).unwrap(),
        (0, 0)
    );
    assert_eq!(base, saved);
}
