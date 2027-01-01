//! Verifies stable checkpoint Message encoding and recovery behavior.
use std::collections::HashSet;

use serde_json::{json, Value};

use crate::model::{
    project_messages, CanonicalMessage, ContentPart, MessageContent, ProjectedContent,
    ProjectedMessage, ProviderReplayState, Role, ToolCall, ToolResultContent, ToolRoundAssistant,
};

use super::{decode, decode_pending, encode::wire_message, staged_tool_round};

#[test]
fn pending_tool_round_is_one_complete_assistant_message_and_round_trips() {
    let replay_state = ProviderReplayState {
        provider_kind: "anthropic".into(),
        value: json!({"blocks":[{"type":"thinking","thinking":"why","signature":"sig"}]}),
    };
    let assistant = ToolRoundAssistant {
        text: "before tools".into(),
        thinking: "why".into(),
        model_call_id: "model-call".into(),
        replay_state: Some(replay_state.clone()),
    };
    let calls = vec![
        ToolCall {
            index: 0,
            call_id: "a".into(),
            model_call_id: "model-call".into(),
            name: "Read".into(),
            arguments_text: r#"{"path":"/a"}"#.into(),
            arguments: json!({"path":"/a"}),
            argument_error: Some("Read arguments are not valid JSON".into()),
        },
        ToolCall {
            index: 1,
            call_id: "b".into(),
            model_call_id: "model-call".into(),
            name: "Grep".into(),
            arguments_text: r#"{"pattern":"x"}"#.into(),
            arguments: json!({"pattern":"x"}),
            argument_error: None,
        },
    ];
    let pending = staged_tool_round(
        &assistant,
        &calls,
        "claude",
        &["Read".into(), "Grep".into()],
        &HashSet::new(),
        42,
    )
    .unwrap();
    let wire: Value = serde_json::from_str(&pending).unwrap();
    assert_eq!(wire["id"], "1");
    assert_eq!(
        wire["providerOptions"]["cursor"]["pendingToolExecutionContracts"]["a"]["toolIdentifier"],
        "READ"
    );
    assert_eq!(
        wire["providerOptions"]["cursor"]["pendingToolExecutionContracts"]["a"]["argumentError"],
        "Read arguments are not valid JSON"
    );
    assert_eq!(wire["role"], "assistant");
    assert_eq!(
        wire["providerOptions"]["cursor"]["pendingToolExecutionContracts"]
            .as_object()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        wire["content"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|part| part["type"] == "tool-call")
            .count(),
        2
    );

    let recovered = decode_pending(&pending).unwrap();
    assert_eq!(recovered.assistant.replay_state, Some(replay_state));
    assert_eq!(recovered.calls.len(), 2);
    assert_eq!(recovered.calls[0].call_id, "a");
    assert_eq!(
        recovered.calls[0].argument_error.as_deref(),
        Some("Read arguments are not valid JSON")
    );
    assert_eq!(recovered.calls[1].call_id, "b");
}

#[test]
fn cursor_wire_ids_are_projection_metadata_not_internal_message_ids() {
    let assistant = ProjectedMessage {
        message_id: "internal-assistant-id".into(),
        role: Role::Assistant,
        content: ProjectedContent::Assistant {
            text: "done".into(),
            thinking: String::new(),
            replay_state: None,
            calls: Vec::new(),
        },
    };
    let result = ProjectedMessage {
        message_id: "internal-result-id".into(),
        role: Role::Tool,
        content: ProjectedContent::ToolResult(ToolResultContent {
            call_id: "call-1".into(),
            name: "Read".into(),
            content: "ok".into(),
            is_error: false,
            image: None,
            provider_parts: Vec::new(),
        }),
    };

    assert_eq!(wire_message(&assistant, "model", None).unwrap()["id"], "1");
    assert_eq!(
        wire_message(&result, "model", None).unwrap()["id"],
        "call-1"
    );
}

#[test]
fn runtime_wire_identity_survives_checkpoint_hydration() {
    let wire = json!({
        "role": "user",
        "id": "runtime:subagent-completed:child-id",
        "content": "child completed",
    });
    let message = decode(
        serde_json::to_vec(&wire).unwrap().as_slice(),
        "cursor-root:blob-id:19".into(),
    )
    .unwrap();

    assert_eq!(message.message_id, "runtime:subagent-completed:child-id");
    assert_eq!(
        message.runtime_event_id.as_deref(),
        Some("subagent-completed:child-id")
    );
}

#[test]
fn request_context_identity_survives_checkpoint_hydration() {
    let wire = json!({
        "role": "user",
        "id": "request-context:digest",
        "content": "<rules>current rules</rules>",
    });
    let message = decode(
        serde_json::to_vec(&wire).unwrap().as_slice(),
        "cursor-root:blob-id:20".into(),
    )
    .unwrap();

    assert_eq!(message.message_id, "request-context:digest");
    assert_eq!(message.origin, crate::model::Origin::Prompt);
}

#[test]
fn cursor_user_image_uses_image_field() {
    let wire = json!({
        "role": "user",
        "id": "user-image",
        "content": [
            {"type":"text", "text":"look"},
            {"type":"image", "image":"AQID", "mimeType":"image/png"},
        ],
    });
    let message = decode(
        serde_json::to_vec(&wire).unwrap().as_slice(),
        "cursor-root:user-image".into(),
    )
    .unwrap();
    assert!(matches!(
        &message.content,
        MessageContent::Parts { parts }
            if parts[1] == ContentPart::Image {
                mime_type: "image/png".into(),
                data: vec![1, 2, 3],
            }
    ));

    let projected = project_messages(&[message]).unwrap();
    let encoded = wire_message(&projected[0], "model", None).unwrap();
    assert_eq!(encoded["content"][1]["image"], "AQID");
    assert!(encoded["content"][1].get("data").is_none());
}

#[test]
fn unavailable_checkpoint_images_keep_text_and_do_not_disclose_sources() {
    let wire = json!({
        "role": "user",
        "content": [
            {"type":"text", "text":"before"},
            {"type":"image"},
            {"type":"image", "image":null, "data":"AQID", "mimeType":"image/png"},
            {"type":"image", "image":{}},
            {"type":"image", "image":"   "},
            {"type":"file", "mediaType":"image/png", "data":[256]},
            {"type":"image", "image":"https://example.invalid/hidden"},
            {"type":"image", "image":"file:///hidden"},
            {"type":"image_ref", "attachment_path":"/hidden"},
            {"type":"image_ref", "blob_key":"inline-image/hidden", "note":"hidden"},
            {"type":"text", "text":"[An image is attached here.]", "providerOptions":{"cursor":{"imageRef":{"attachmentPath":"/hidden"}}}},
            {"type":"text", "text":"after", "providerOptions":{"cursor":{"imageRef":{"blobKey":"invalid"}}}},
            {"type":"text", "providerOptions":{"cursor":{"imageRef":{}}}}
        ]
    });
    let message = decode(&serde_json::to_vec(&wire).unwrap(), "history".into()).unwrap();
    let MessageContent::Parts { parts } = message.content else {
        panic!("expected parts");
    };
    assert_eq!(parts.len(), 14);
    assert_eq!(
        parts[0],
        ContentPart::Text {
            text: "before".into()
        }
    );
    assert_eq!(
        parts[2],
        ContentPart::Image {
            mime_type: "image/png".into(),
            data: vec![1, 2, 3]
        }
    );
    assert_eq!(
        parts[11],
        ContentPart::Text {
            text: "after".into()
        }
    );
    for index in [1, 3, 4, 5, 6, 7, 8, 9, 10, 12, 13] {
        assert_eq!(
            parts[index],
            ContentPart::Text {
                text: "[Historical image unavailable]".into()
            }
        );
    }
}

#[test]
fn native_typed_arrays_and_compatible_image_parts_decode_without_path_access() {
    let wire = json!({"role":"user","content":[
        {"type":"image","image":{"__type":"Uint8Array","hex":"474946383961"}},
        {"type":"image_url","image_url":{"url":"data:image/gif;base64,R0lGODlh"}},
        {"type":"input_image","image_url":"data:image/gif;base64,R0lGODlh"},
        {"type":"image","source":{"type":"base64","media_type":"image/gif","data":"R0lGODlh"}},
        {"type":"file","mime_type":"image/gif","data":{"type":"Buffer","data":[71,73,70,56,57,97]}},
        {"type":"image","image":{"__type":"Uint8Array","hex":"0fg"}},
        {"type":"image","image":{"0":71,"2":70}},
        {"type":"input_image","image_url":"https://example.invalid/private"},
        {"type":"image_ref","attachment_path":"/private","size_bytes":6},
        {"type":"text","text":"kept"}
    ]});
    let message = decode(&serde_json::to_vec(&wire).unwrap(), "image-test".into()).unwrap();
    let MessageContent::Parts { parts } = message.content else {
        panic!("user parts")
    };
    assert_eq!(parts.len(), 10);
    assert!(parts[..5].iter().all(|part| matches!(part, ContentPart::Image { mime_type, data } if mime_type == "image/gif" && data == b"GIF89a")));
    assert!(parts[5..9].iter().all(|part| matches!(part, ContentPart::Text { text } if text == "[Historical image unavailable]")));
    assert!(matches!(&parts[9], ContentPart::Text {text} if text == "kept"));
}

#[test]
fn tool_history_keeps_interleaved_images_and_indexed_descriptions_across_round_trips() {
    let wire = json!({"role":"tool","content":[{
        "type":"tool-result", "toolCallId":"tool", "toolName":"Read", "result":"description",
        "providerOptions":{"cursor":{"imageDescriptions":{"2":"image caption", "3":"private"}}},
        "experimental_content":[
            {"type":"image","data":"R0lGODlh","mimeType":"image/gif"},
            {"type":"text","text":"description"},
            {"type":"image_ref","attachment_path":"/missing"},
            {"type":"image_ref","blob_key":"inline-image/unknown"}
        ]
    }]});
    let message = decode(&serde_json::to_vec(&wire).unwrap(), "tool-image".into()).unwrap();
    let stored: CanonicalMessage =
        serde_json::from_slice(&serde_json::to_vec(&message).unwrap()).unwrap();
    assert_eq!(message, stored);
    let projected = project_messages(&[stored]).unwrap();
    let encoded = wire_message(&projected[0], "model", None).unwrap();
    let output = &encoded["content"][0]["experimental_content"];
    assert_eq!(output[0]["data"], "R0lGODlh");
    assert_eq!(output[1]["text"], "description");
    assert_eq!(
        output[2]["text"],
        "[Historical image unavailable] image caption"
    );
    assert_eq!(output[3]["text"], "[Historical image unavailable]");
    assert_eq!(
        decode(&serde_json::to_vec(&encoded).unwrap(), "tool-image".into()).unwrap(),
        message
    );
}

#[test]
fn image_recovery_does_not_hide_other_message_errors() {
    for invalid in [
        json!({"type":"text"}),
        json!({"type":"unsupported"}),
        json!({}),
    ] {
        let wire = json!({"role":"user", "content":[{"type":"image"}, invalid]});
        assert!(decode(&serde_json::to_vec(&wire).unwrap(), "history".into()).is_err());
    }
}

#[test]
fn repeated_cursor_wire_ids_do_not_merge_distinct_tool_rounds() {
    fn assistant(call_id: &str, internal_id: &str) -> CanonicalMessage {
        let wire = json!({
            "role": "assistant",
            "id": "1",
            "content": [{
                "type": "tool-call",
                "toolCallId": call_id,
                "toolName": "Read",
                "args": {"path": format!("/{call_id}")},
            }],
        });
        decode(
            serde_json::to_vec(&wire).unwrap().as_slice(),
            internal_id.into(),
        )
        .unwrap()
    }
    fn result(call_id: &str, internal_id: &str) -> CanonicalMessage {
        let wire = json!({
            "role": "tool",
            "id": call_id,
            "content": [{
                "type": "tool-result",
                "toolCallId": call_id,
                "toolName": "Read",
                "result": "ok",
            }],
        });
        decode(
            serde_json::to_vec(&wire).unwrap().as_slice(),
            internal_id.into(),
        )
        .unwrap()
    }

    let messages = vec![
        assistant("a", "cursor-root:a"),
        result("a", "cursor-root:a-result"),
        assistant("b", "cursor-root:b"),
        result("b", "cursor-root:b-result"),
    ];
    assert_ne!(messages[0].message_id, messages[2].message_id);
    let projected = project_messages(&messages).unwrap();
    assert_eq!(projected.len(), 4);
    assert!(matches!(
        &projected[0].content,
        ProjectedContent::Assistant { calls, .. } if calls[0].call_id == "a"
    ));
    assert!(matches!(
        &projected[2].content,
        ProjectedContent::Assistant { calls, .. } if calls[0].call_id == "b"
    ));
}

#[test]
fn user_and_tool_history_round_trip_file_parts_without_exposing_paths_or_urls() {
    let parts = json!([
        {"type":"file","mediaType":"video/mp4","data":{"__type":"Uint8Array","hex":"000000186674797069736f6d"},"filename":"/private/demo.mp4"},
        {"type":"text","text":"caption"},
        {"type":"file","mimeType":"audio/wav","data":"UklGRg=="},
        {"type":"document","source":{"type":"base64","media_type":"application/pdf","data":"JVBERi0xLjc="}},
        {"type":"file","mediaType":"video/mp4","data":"https://example.invalid/private.mp4"}
    ]);
    for wire in [
        json!({"role":"user","content":parts}),
        json!({"role":"tool","content":[{"type":"tool-result","toolCallId":"call","toolName":"Read","result":"caption","experimental_content":parts}]}),
    ] {
        let message = decode(&serde_json::to_vec(&wire).unwrap(), "media".into()).unwrap();
        let parts = match &message.content {
            MessageContent::Parts { parts } => parts,
            MessageContent::ToolResult(tool) => &tool.provider_parts,
            _ => panic!("expected media parts"),
        };
        assert_eq!(parts.len(), 5);
        assert!(
            matches!(&parts[0], ContentPart::File { filename, mime_type, data } if filename.as_deref()==Some("demo.mp4") && mime_type=="video/mp4" && data.ends_with(b"ftypisom"))
        );
        assert!(matches!(&parts[2], ContentPart::File { mime_type, .. } if mime_type=="audio/wav"));
        assert!(
            matches!(&parts[3], ContentPart::File { mime_type, .. } if mime_type=="application/pdf")
        );
        assert!(matches!(&parts[4], ContentPart::Text { text } if text.contains("unavailable")));
        let projected = project_messages(std::slice::from_ref(&message)).unwrap();
        let encoded = wire_message(&projected[0], "model", None).unwrap();
        assert!(!encoded.to_string().contains("private"));
        assert_eq!(
            decode(&serde_json::to_vec(&encoded).unwrap(), "media".into()).unwrap(),
            message
        );
    }
}

#[test]
fn native_media_markup_round_trips_in_plain_and_segmented_replies() {
    let video = r#"<video src="D:/media/示例 (1).mp4" controls></video>"#;
    let intro = "Preview\n\n";
    let text = format!("{intro}{video}");
    for content in [
        json!(text),
        json!([{"type":"text", "text":intro}, {"type":"text", "text":video}]),
    ] {
        let wire = json!({"role":"assistant", "content":content});
        let message = decode(&serde_json::to_vec(&wire).unwrap(), "reply".into()).unwrap();
        assert!(
            matches!(&message.content, MessageContent::Assistant { text: actual, .. } if actual == &text)
        );
        let projected = project_messages(&[message]).unwrap();
        let encoded = wire_message(&projected[0], "model", None).unwrap();
        assert_eq!(encoded["content"][0]["text"], text);
    }
}

#[test]
fn opaque_cursor_reasoning_signature_round_trips_without_decoding() {
    let signature = "opaque-url-safe_signature-value";
    let wire = json!({
        "role": "assistant",
        "id": "1",
        "content": [{"type":"reasoning", "text":"", "signature":signature}],
    });
    let message = decode(
        serde_json::to_vec(&wire).unwrap().as_slice(),
        "cursor-root:opaque".into(),
    )
    .unwrap();
    let MessageContent::Assistant { replay_state, .. } = &message.content else {
        panic!("expected assistant");
    };
    assert_eq!(
        replay_state.as_ref().unwrap().provider_kind,
        "cursor_opaque"
    );
    let projected = project_messages(&[message]).unwrap();
    let encoded = wire_message(&projected[0], "model", None).unwrap();
    assert_eq!(encoded["content"][0]["signature"], signature);
}

#[test]
fn cursor_user_image_decodes_local_loop_data_url_uint8array_buffer_and_file_parts() {
    let png_header: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2];
    let uint8_obj: serde_json::Map<String, Value> = png_header
        .iter()
        .enumerate()
        .map(|(idx, byte)| (idx.to_string(), json!(*byte)))
        .collect();
    let wire = json!({
        "role": "user",
        "id": "local-loop-images",
        "content": [
            {"type": "image", "data": "data:image/jpeg;base64,/9j/AA=="},
            {"type": "image", "image": Value::Object(uint8_obj)},
            {"type": "image", "data": {"type": "Buffer", "data": [71, 73, 70, 56, 57, 97]}},
            {"type": "image", "image": [1, 2, 3], "mediaType": "image/webp"},
            {"type": "file", "data": "aGVsbG8=", "mediaType": "text/plain", "filename": "note.txt"},
            {"type": "file", "data": "AQID", "mimeType": "image/png"},
        ],
    });
    let message = decode(
        serde_json::to_vec(&wire).unwrap().as_slice(),
        "cursor-root:local-loop-images".into(),
    )
    .unwrap();
    let MessageContent::Parts { parts } = message.content else {
        panic!("expected parts");
    };
    assert_eq!(parts.len(), 6);
    assert_eq!(
        parts[0],
        ContentPart::Image {
            mime_type: "image/jpeg".into(),
            data: vec![0xFF, 0xD8, 0xFF, 0x00],
        }
    );
    assert_eq!(
        parts[1],
        ContentPart::Image {
            mime_type: "image/png".into(),
            data: png_header,
        }
    );
    assert_eq!(
        parts[2],
        ContentPart::Image {
            mime_type: "image/gif".into(),
            data: b"GIF89a".to_vec(),
        }
    );
    assert_eq!(
        parts[3],
        ContentPart::Image {
            mime_type: "image/webp".into(),
            data: vec![1, 2, 3],
        }
    );
    assert_eq!(
        parts[4],
        ContentPart::Text {
            text: "[file: note.txt]\nhello".into(),
        }
    );
    assert_eq!(
        parts[5],
        ContentPart::Image {
            mime_type: "image/png".into(),
            data: vec![1, 2, 3],
        }
    );
}
