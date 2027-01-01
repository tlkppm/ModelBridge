use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use futures_util::stream;
use prost::Message;
use serde_json::json;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

use crate::{
    api::cursor,
    cursor::{
        prompting::{PromptAssets, PromptCompiler},
        protocol::{
            connect::{self, END_STREAM_FLAG},
            inference::{
                inference_content_part, inference_core_message, inference_stream_response,
                run_inference_client_message, run_inference_flag_value,
                run_inference_server_message, run_x_search_response, InferenceAgentTool,
                InferenceContentPart, InferenceContentParts, InferenceCoreMessage,
                InferenceImagePart, InferenceModelConfig, InferenceReasoningPart,
                InferenceRequestedModel, InferenceStreamRequest, InferenceTextPart,
                InferenceToolCall, InferenceToolResultContent, InferenceToolResultPart,
                RunDescribeImageRequest, RunDescribeImageResponse, RunInferenceCancelInvocation,
                RunInferenceClientMessage, RunInferenceCompressedRequest, RunInferenceFinishRun,
                RunInferenceInvokeModel, RunInferenceResolveSubagentModels, RunInferenceRunRequest,
                RunInferenceServerMessage, RunWebSearchRequest, RunWebSearchResponse,
                RunXSearchRequest, RunXSearchResponse, StartRunInferenceImagePrecaptionRequest,
                StartRunInferenceImagePrecaptionResponse, ASSISTANT_PART_REASONING,
                ASSISTANT_PART_TEXT, ASSISTANT_PART_TOOL_CALL, ENCODING_ZSTD,
                PRECAPTION_OUTCOME_NOT_NEEDED, ROLE_ASSISTANT, ROLE_SYSTEM, ROLE_TOOL, ROLE_USER,
            },
            proto::aiserver::v1 as ai,
        },
        transport::{TransportRegistry, TransportRoute, UpstreamKind},
    },
    model::{
        ContentPart, ModelConfigInput, ModelInvocation, ModelType, ProjectedContent,
        ProviderReplayState, Role, Usage,
    },
    network::NetworkClients,
    provider::{FinishReason, ModelEvent, Provider, ProviderStream},
    store::{CursorRuntimeSettings, Store},
};

use super::{
    request::{build_model_invocation, ReplayStateCache},
    run_ready::{build_run_ready, resolve_model, resolve_subagent_models},
    side_tools,
};

async fn test_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let url = format!("sqlite://{}", dir.path().join("test.db").display());
    let store = Store::connect(&url).await.expect("connect sqlite");
    (dir, store)
}

fn sample_model_input(
    display_name: &str,
    model_id: &str,
    model_type: ModelType,
) -> ModelConfigInput {
    ModelConfigInput {
        sort_order: 0,
        display_name: display_name.into(),
        group_name: None,
        provider_id: None,
        model_type,
        base_url: "https://example.invalid/v1".into(),
        use_full_url: false,
        api_key: "test-key".into(),
        tooltip_data: "test model".into(),
        model_id: model_id.into(),
        reasoning_effort: Some("high".into()),
        openai_endpoint: if model_type == ModelType::OpenAi {
            "/v1/responses".into()
        } else {
            String::new()
        },
        openai_extra_params_enabled: false,
        openai_extra_params: json!({}),
        custom_headers_enabled: false,
        custom_headers: json!({}),
        anthropic_extra_params_enabled: false,
        anthropic_extra_params: json!({}),
        context_window_tokens: Some(256_000),
        max_completion_tokens: Some(16_384),
        anthropic_max_tokens: Some(16_384),
        anthropic_thinking_effort: Some("high".into()),
        thinking_budget_tokens: None,
    }
}

struct MockProvider {
    recorded: Arc<Mutex<Vec<ModelInvocation>>>,
    mode: MockMode,
}

#[derive(Clone)]
enum MockMode {
    RichTurn,
    TextReply,
    SlowCancellable,
}

impl Provider for MockProvider {
    fn stream(
        &self,
        invocation: ModelInvocation,
        cancellation: CancellationToken,
    ) -> ProviderStream {
        self.recorded.lock().expect("lock").push(invocation.clone());
        match self.mode {
            MockMode::RichTurn => {
                let events = vec![
                    Ok(ModelEvent::Start {
                        model_call_id: invocation.call_id,
                    }),
                    Ok(ModelEvent::ThinkingStart),
                    Ok(ModelEvent::ThinkingDelta("plan step".into())),
                    Ok(ModelEvent::ThinkingSignature("sig-abc".into())),
                    Ok(ModelEvent::ThinkingEnd),
                    Ok(ModelEvent::RedactedThinking("redacted-blob".into())),
                    Ok(ModelEvent::TextStart),
                    Ok(ModelEvent::TextDelta("Hello ".into())),
                    Ok(ModelEvent::TextDelta("world".into())),
                    Ok(ModelEvent::TextEnd),
                    Ok(ModelEvent::ToolCallStart {
                        index: 0,
                        call_id: "tc-1".into(),
                        name: "Read".into(),
                    }),
                    Ok(ModelEvent::ToolCallArgumentsDelta {
                        index: 0,
                        delta: "{\"path\":\"Cargo.toml\"}".into(),
                    }),
                    Ok(ModelEvent::ToolCallEnd { index: 0 }),
                    Ok(ModelEvent::ProviderReplayState(ProviderReplayState {
                        provider_kind: "openai_responses:scope-1".into(),
                        value: json!({"items":[{"type":"reasoning","encrypted_content":"enc-123"}]}),
                    })),
                    Ok(ModelEvent::Usage(Usage {
                        input_tokens: Some(100),
                        context_input_tokens: Some(120),
                        output_tokens: Some(50),
                        total_tokens: Some(170),
                        cache_read_tokens: Some(20),
                        cache_write_tokens: Some(10),
                        reasoning_tokens: Some(15),
                    })),
                    Ok(ModelEvent::Done(FinishReason::ToolUse)),
                ];
                Box::pin(stream::iter(events))
            }
            MockMode::TextReply => Box::pin(stream::iter([
                Ok(ModelEvent::Start {
                    model_call_id: invocation.call_id,
                }),
                Ok(ModelEvent::TextStart),
                Ok(ModelEvent::TextDelta("Ready".into())),
                Ok(ModelEvent::TextEnd),
                Ok(ModelEvent::Done(FinishReason::Stop)),
            ])),
            MockMode::SlowCancellable => Box::pin(async_stream::try_stream! {
                yield ModelEvent::Start { model_call_id: invocation.call_id };
                yield ModelEvent::TextStart;
                yield ModelEvent::TextDelta("partial".into());
                cancellation.cancelled().await;
            }),
        }
    }
}

#[tokio::test]
async fn run_ready_satisfies_harness_invariants_and_subagent_resolution() {
    let (_dir, store) = test_store().await;
    let claude = store
        .create_model(&sample_model_input(
            "My Claude",
            "claude-opus-4-6",
            ModelType::Anthropic,
        ))
        .await
        .expect("create claude");
    let gpt = store
        .create_model(&sample_model_input(
            "My Codex",
            "gpt-5.3-codex",
            ModelType::OpenAi,
        ))
        .await
        .expect("create gpt");

    let requested = InferenceRequestedModel {
        model_id: claude.model_hash.clone(),
        max_mode: false,
        parameters: Vec::new(),
        built_in_model: false,
    };
    let resolved = resolve_model(&requested, &store, None)
        .await
        .expect("resolve");
    let rules_dir = tempfile::tempdir().expect("rules dir");
    let rule_store =
        crate::cursor::services::knowledge::RuleStore::open(rules_dir.path().to_path_buf())
            .expect("rule store");
    rule_store
        .upsert(&crate::cursor::services::knowledge::RuleRecord {
            id: "19525615".into(),
            knowledge: "Global user rule content".into(),
            title: "[Untitled]".into(),
            created_at: "2026-12-10T11:48:14.231Z".into(),
            is_generated: false,
            git_origin: String::new(),
        })
        .expect("upsert global rule");
    rule_store
        .upsert(&crate::cursor::services::knowledge::RuleRecord {
            id: "19525616".into(),
            knowledge: "   ".into(),
            title: "Blank".into(),
            created_at: "2026-12-10T11:48:15.231Z".into(),
            is_generated: false,
            git_origin: String::new(),
        })
        .expect("upsert blank rule");
    rule_store
        .upsert(&crate::cursor::services::knowledge::RuleRecord {
            id: "19525617".into(),
            knowledge: "Global user rule content".into(),
            title: "Duplicate".into(),
            created_at: "2026-12-10T11:48:16.231Z".into(),
            is_generated: false,
            git_origin: String::new(),
        })
        .expect("upsert duplicate rule");

    let ready = build_run_ready(&requested, &resolved, &store, None, Some(rules_dir.path()))
        .await
        .expect("build run_ready");

    assert!(ready.supports_self_summary);
    assert!(ready.accepts_client_heartbeat);
    assert!(ready.accepts_agent_events);
    assert!(ready.accepts_aborted_finish);
    assert!(ready.accepts_subagent_model_resolution);
    assert!(!ready.accepts_delta_invocations);
    assert!(!ready.accepts_delta_base_seeds);
    assert_eq!(ready.routed_model_display_name, None);
    assert_eq!(ready.non_file_rules.len(), 1);
    assert_eq!(ready.non_file_rules[0].full_path, "user-rule/19525617");
    assert_eq!(ready.non_file_rules[0].content, "Global user rule content");
    assert_eq!(
        ready.non_file_rules[0].source,
        crate::cursor::protocol::inference::CURSOR_RULE_SOURCE_USER
    );
    assert_eq!(ready.non_file_rules[0].is_saved_user_rule, Some(true));
    assert!(ready.non_file_rules[0].r#type.is_some());
    assert_eq!(
        ready.resolved_model.as_ref().map(|m| m.model_id.as_str()),
        Some(claude.model_hash.as_str())
    );

    let auto_requested = InferenceRequestedModel {
        model_id: "auto".into(),
        max_mode: false,
        parameters: Vec::new(),
        built_in_model: false,
    };
    let auto_ready = build_run_ready(&auto_requested, &resolved, &store, None, None)
        .await
        .expect("build auto run_ready");
    assert_eq!(
        auto_ready.routed_model_display_name.as_deref(),
        Some("My Claude")
    );
    assert!(auto_ready.non_file_rules.is_empty());

    let meta = ready
        .prompt_model_metadata
        .as_ref()
        .expect("prompt metadata");
    assert_eq!(meta.vendor, "anthropic");
    assert_eq!(meta.prompt_version, "latest");
    assert!(!meta.use_dsv3_harness);
    assert_eq!(meta.self_identity_name, "My Claude");
    assert_eq!(meta.stamp_image_content_sha256, Some(true));
    assert_eq!(meta.agent_token_limit, Some(256_000));
    assert_eq!(
        meta.feature_flags
            .get("dynamicToolProfile")
            .and_then(|flag| flag.value.as_ref()),
        Some(&run_inference_flag_value::Value::StringValue(
            "all-static".into()
        ))
    );

    let mode_ids: Vec<&str> = meta
        .agent_mode_configs
        .iter()
        .map(|row| row.mode_id.as_str())
        .collect();
    for required in ["agent", "chat", "plan", "debug", "multitask", "triage"] {
        assert!(
            mode_ids.contains(&required),
            "missing required mode row {required}"
        );
    }
    for row in &meta.agent_mode_configs {
        let targets: Vec<&str> = row
            .switch_mode_tool_config
            .as_ref()
            .map(|cfg| cfg.target_modes.iter().map(String::as_str).collect())
            .unwrap_or_default();
        assert!(
            !targets.contains(&"debug"),
            "mode {} must not offer debug as a SwitchMode target",
            row.mode_id
        );
        match row.mode_id.as_str() {
            "agent" | "plan" => assert_eq!(targets, vec!["plan", "agent"]),
            _ => assert!(
                targets.is_empty(),
                "mode {} should not expose SwitchMode targets",
                row.mode_id
            ),
        }
    }

    let subagent = meta
        .subagent_model_config
        .as_ref()
        .expect("subagent config");
    assert_eq!(subagent.force_policy, "none");
    assert!(!subagent.task_tool_omitted);
    assert!(subagent.models.iter().any(|m| m.slug == claude.model_hash));
    assert!(subagent.models.iter().any(|m| m.slug == gpt.model_hash));

    let resolution = resolve_subagent_models(
        &RunInferenceResolveSubagentModels {
            resolution_id: "res-1".into(),
            requested_models: vec![
                gpt.model_hash.clone(),
                "My Codex".into(),
                "unknown-official-fast".into(),
            ],
        },
        &resolved,
        &store,
        None,
    )
    .await
    .expect("resolve subagent models");
    assert_eq!(resolution.resolution_id, "res-1");
    assert_eq!(resolution.models.len(), 3);
    assert_eq!(
        resolution.models[0].resolved_slug.as_deref(),
        Some(gpt.model_hash.as_str())
    );
    assert_eq!(
        resolution.models[1].resolved_slug.as_deref(),
        Some(gpt.model_hash.as_str())
    );
    assert_eq!(
        resolution.models[2].resolved_slug.as_deref(),
        Some(claude.model_hash.as_str())
    );
}

#[tokio::test]
async fn request_translation_decodes_zstd_normalizes_schema_and_preserves_multimodal_and_replay() {
    let (_dir, store) = test_store().await;
    let model = store
        .create_model(&sample_model_input(
            "Claude Test",
            "claude-sonnet-4-6",
            ModelType::Anthropic,
        ))
        .await
        .expect("create model");
    let requested = InferenceRequestedModel {
        model_id: model.model_hash.clone(),
        max_mode: false,
        parameters: Vec::new(),
        built_in_model: false,
    };
    let resolved = resolve_model(&requested, &store, None)
        .await
        .expect("resolve");

    let png_b64 = STANDARD.encode([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A]);
    let stream_req = InferenceStreamRequest {
        messages: vec![
            InferenceCoreMessage {
                role: ROLE_SYSTEM,
                content: Some(inference_core_message::Content::Text("System rules".into())),
                ..Default::default()
            },
            InferenceCoreMessage {
                role: ROLE_USER,
                content: Some(inference_core_message::Content::Parts(
                    InferenceContentParts {
                        parts: vec![
                            InferenceContentPart {
                                part: Some(inference_content_part::Part::Text(InferenceTextPart {
                                    text: "inspect image".into(),
                                    provider_options: None,
                                })),
                            },
                            InferenceContentPart {
                                part: Some(inference_content_part::Part::Image(
                                    InferenceImagePart {
                                        data: format!("data:image/png;base64,{png_b64}"),
                                        mime_type: None,
                                        provider_options: None,
                                    },
                                )),
                            },
                        ],
                    },
                )),
                ..Default::default()
            },
            InferenceCoreMessage {
                role: ROLE_ASSISTANT,
                content: Some(inference_core_message::Content::Text("Calling Read".into())),
                tool_calls: vec![InferenceToolCall {
                    tool_call_id: "call-1".into(),
                    tool_name: "Read".into(),
                    args: None,
                    raw_tool_call_args: Some("{\"path\":\"img.png\"}".into()),
                    gemini_thought_signature: None,
                    gemini_thought_signature_model_name: None,
                }],
                reasoning_parts: vec![
                    InferenceReasoningPart {
                        is_redacted: false,
                        text: "need to read".into(),
                        signature: Some("sig-1".into()),
                        redacted_data: None,
                        model_name: None,
                        lineage_tag: None,
                    },
                    InferenceReasoningPart {
                        is_redacted: true,
                        text: String::new(),
                        signature: None,
                        redacted_data: Some("opaque-redacted".into()),
                        model_name: None,
                        lineage_tag: None,
                    },
                ],
                ..Default::default()
            },
            InferenceCoreMessage {
                role: ROLE_TOOL,
                content: Some(inference_core_message::Content::ToolContent(
                    InferenceToolResultContent {
                        parts: vec![InferenceToolResultPart {
                            tool_call_id: "call-1".into(),
                            tool_name: "Read".into(),
                            result: Some(prost_types::Value {
                                kind: Some(prost_types::value::Kind::StringValue(
                                    "image loaded".into(),
                                )),
                            }),
                            is_error: false,
                            experimental_content: vec![InferenceContentPart {
                                part: Some(inference_content_part::Part::Image(
                                    InferenceImagePart {
                                        data: png_b64.clone(),
                                        mime_type: Some("image/png".into()),
                                        provider_options: None,
                                    },
                                )),
                            }],
                            provider_options: None,
                            cursor_tool_call_is_error: None,
                        }],
                    },
                )),
                ..Default::default()
            },
        ],
        tools: vec![InferenceAgentTool {
            name: "Batch".into(),
            description: "Run batch".into(),
            parameters: Some(crate::cursor::protocol::inference::json_to_prost_struct(
                &json!({
                    "jsonSchema": {
                        "type": "object",
                        "properties": {
                            "items": {
                                "type": "array",
                                "minItems": 1.0,
                                "maxItems": 5.0
                            }
                        }
                    }
                }),
            )),
            custom_tool_format: None,
        }],
        model_config: Some(InferenceModelConfig {
            max_tokens: Some(4096),
            temperature: Some(0.25),
            top_p: Some(0.9),
            stop_sequences: vec!["END".into()],
            top_k: None,
            continue_final_message: None,
        }),
        conversation_id: Some("conv-req".into()),
        ..Default::default()
    };

    let raw = stream_req.encode_to_vec();
    let zstd_data = zstd::stream::encode_all(raw.as_slice(), 3).expect("zstd");
    let invoke = RunInferenceInvokeModel {
        invocation_id: "inv-req".into(),
        request: None,
        purpose: 0,
        delta_base: None,
        config_fingerprint: None,
        compressed_request: Some(RunInferenceCompressedRequest {
            encoding: ENCODING_ZSTD,
            decoded_size: raw.len() as u32,
            data: zstd_data,
        }),
        request_encoding_arm: 0,
    };

    let cache = ReplayStateCache::default();
    let built = build_model_invocation("run-1", "conv-fallback", 1, &invoke, &resolved, &cache)
        .expect("build invocation");

    assert_eq!(built.request.prompt.instructions, "System rules");
    assert_eq!(built.request.prompt.tools.len(), 1);
    assert_eq!(built.request.prompt.tools[0].parameters["type"], "object");
    assert!(built.request.prompt.tools[0].parameters["properties"]["items"]["minItems"].is_i64());
    assert_eq!(built.request.model.max_output_tokens, Some(4096));
    assert_eq!(built.request.model.temperature, Some(0.25));
    assert_eq!(built.request.model.top_p, Some(0.9));
    assert_eq!(built.request.model.stop_sequences, vec!["END"]);

    assert_eq!(built.request.history.len(), 3);
    assert_eq!(built.request.history[0].role, Role::User);
    let ProjectedContent::Parts(user_parts) = &built.request.history[0].content else {
        panic!("expected user parts");
    };
    assert_eq!(user_parts.len(), 2);
    assert!(matches!(user_parts[1], ContentPart::Image { .. }));

    let ProjectedContent::Assistant {
        replay_state,
        calls,
        ..
    } = &built.request.history[1].content
    else {
        panic!("expected assistant");
    };
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].arguments["path"], "img.png");
    let replay = replay_state.as_ref().expect("anthropic replay");
    assert_eq!(replay.provider_kind, "anthropic");
    assert_eq!(replay.value["blocks"].as_array().unwrap().len(), 2);

    let ProjectedContent::ToolResult(tool_result) = &built.request.history[2].content else {
        panic!("expected tool result");
    };
    assert_eq!(tool_result.call_id, "call-1");
    assert_eq!(tool_result.content, "image loaded");
    assert_eq!(tool_result.provider_parts.len(), 2);
    assert!(matches!(
        tool_result.provider_parts[1],
        ContentPart::Image { .. }
    ));
}

#[tokio::test]
async fn end_to_end_session_streams_rich_turn_replays_state_and_handles_subagents_and_finish() {
    let (_dir, store) = test_store().await;
    let model = store
        .create_model(&sample_model_input(
            "Responses Test",
            "gpt-5.4",
            ModelType::OpenAi,
        ))
        .await
        .expect("create model");

    let recorded = Arc::new(Mutex::new(Vec::new()));
    let provider: Arc<dyn Provider> = Arc::new(MockProvider {
        recorded: recorded.clone(),
        mode: MockMode::RichTurn,
    });
    let compiler = PromptCompiler::new(
        PromptAssets::load(
            &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("prompt/cursor"),
        )
        .expect("load prompts"),
    );
    let registry = TransportRegistry::new(store.clone(), provider, compiler);

    let request_id = "req-inf-e2e";
    let handle = registry
        .open_local_inference(request_id)
        .await
        .expect("open local inference");
    let mut rx = handle.subscribe();

    let conv_id = uuid::Uuid::new_v4().to_string();
    let run_req_msg = RunInferenceClientMessage {
        message: Some(run_inference_client_message::Message::RunRequest(
            RunInferenceRunRequest {
                conversation_id: conv_id.clone(),
                requested_model: Some(InferenceRequestedModel {
                    model_id: model.model_hash.clone(),
                    max_mode: false,
                    parameters: Vec::new(),
                    built_in_model: false,
                }),
                agent_mode: Some("agent".into()),
                ..Default::default()
            },
        )),
        append_seq: 1,
    };
    handle
        .append(0, Bytes::from(run_req_msg.encode_to_vec()))
        .await
        .expect("append run_request");

    let first_frame = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("timeout")
        .expect("frame");
    let (_, payload) = connect::decode_frames(&first_frame).expect("decode")[0].clone();
    let server_msg = RunInferenceServerMessage::decode(payload.as_ref()).expect("decode ready");
    assert!(matches!(
        server_msg.message,
        Some(run_inference_server_message::Message::RunReady(_))
    ));

    let invoke_msg = RunInferenceClientMessage {
        message: Some(run_inference_client_message::Message::InvokeModel(
            RunInferenceInvokeModel {
                invocation_id: "inv-1".into(),
                request: Some(InferenceStreamRequest {
                    messages: vec![InferenceCoreMessage {
                        role: ROLE_USER,
                        content: Some(inference_core_message::Content::Text("hi".into())),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )),
        append_seq: 2,
    };
    handle
        .append(1, Bytes::from(invoke_msg.encode_to_vec()))
        .await
        .expect("append invoke");

    let mut saw_thinking_sig = false;
    let mut saw_redacted = false;
    let mut saw_tool_complete = false;
    let mut saw_final_text = false;
    let mut saw_extended_usage = false;
    let mut cached_provider_msg_id: Option<String> = None;

    loop {
        let frame = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("timeout")
            .expect("frame");
        let (_, payload) = connect::decode_frames(&frame).expect("decode")[0].clone();
        let msg = RunInferenceServerMessage::decode(payload.as_ref()).expect("decode msg");
        match msg.message {
            Some(run_inference_server_message::Message::InvocationResponse(resp)) => {
                match resp.response.and_then(|r| r.response) {
                    Some(inference_stream_response::Response::ThinkingPart(part)) => {
                        if part.signature.as_deref() == Some("sig-abc") {
                            saw_thinking_sig = true;
                        }
                        if part.redacted_data.as_deref() == Some("redacted-blob") {
                            saw_redacted = true;
                        }
                    }
                    Some(inference_stream_response::Response::ToolCallPart(part)) => {
                        if part.is_complete {
                            saw_tool_complete = true;
                            assert_eq!(part.tool_name, "Read");
                            assert_eq!(part.args, "{\"path\":\"Cargo.toml\"}");
                        }
                    }
                    Some(inference_stream_response::Response::TextPart(part)) if part.is_final => {
                        saw_final_text = true;
                    }
                    Some(inference_stream_response::Response::ExtendedUsage(usage)) => {
                        saw_extended_usage = true;
                        assert_eq!(usage.input_tokens, 100);
                        assert_eq!(usage.output_tokens, 50);
                        assert_eq!(usage.cache_read_tokens, 20);
                        assert_eq!(usage.reasoning_tokens, Some(15));
                    }
                    Some(inference_stream_response::Response::ResponseInfo(info)) => {
                        let first = &info.messages[0];
                        assert_eq!(
                            first.assistant_part_order,
                            vec![
                                ASSISTANT_PART_REASONING,
                                ASSISTANT_PART_REASONING,
                                ASSISTANT_PART_TEXT,
                                ASSISTANT_PART_TOOL_CALL,
                            ]
                        );
                        cached_provider_msg_id = first.model_provider_message_id.clone();
                    }
                    _ => {}
                }
            }
            Some(run_inference_server_message::Message::InvocationEnd(end)) => {
                assert_eq!(end.invocation_id, "inv-1");
                assert!(end.error.is_none());
                break;
            }
            _ => {}
        }
    }

    assert!(saw_thinking_sig);
    assert!(saw_redacted);
    assert!(saw_tool_complete);
    assert!(saw_final_text);
    assert!(saw_extended_usage);
    let replay_id = cached_provider_msg_id.expect("provider message id for replay");

    let invoke_turn_2 = RunInferenceClientMessage {
        message: Some(run_inference_client_message::Message::InvokeModel(
            RunInferenceInvokeModel {
                invocation_id: "inv-2".into(),
                request: Some(InferenceStreamRequest {
                    messages: vec![InferenceCoreMessage {
                        role: ROLE_ASSISTANT,
                        content: Some(inference_core_message::Content::Text("Hello world".into())),
                        model_provider_message_id: Some(replay_id),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )),
        append_seq: 3,
    };
    handle
        .append(2, Bytes::from(invoke_turn_2.encode_to_vec()))
        .await
        .expect("append turn 2");

    loop {
        let frame = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("timeout")
            .expect("frame");
        let (_, payload) = connect::decode_frames(&frame).expect("decode")[0].clone();
        let msg = RunInferenceServerMessage::decode(payload.as_ref()).expect("decode msg");
        if matches!(
            msg.message,
            Some(run_inference_server_message::Message::InvocationEnd(_))
        ) {
            break;
        }
    }

    {
        let invocations = recorded.lock().expect("lock");
        assert_eq!(invocations.len(), 2);
        let ProjectedContent::Assistant { replay_state, .. } =
            &invocations[1].request.history[0].content
        else {
            panic!("expected assistant message on turn 2");
        };
        let restored = replay_state.as_ref().expect("restored cached replay state");
        assert_eq!(restored.provider_kind, "openai_responses:scope-1");
    }

    let finish_msg = RunInferenceClientMessage {
        message: Some(run_inference_client_message::Message::FinishRun(
            RunInferenceFinishRun {
                aborted: false,
                turn_completed: Some(true),
            },
        )),
        append_seq: 4,
    };
    handle
        .append(3, Bytes::from(finish_msg.encode_to_vec()))
        .await
        .expect("append finish");

    let end_frame = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("timeout")
        .expect("end frame");
    assert_ne!(end_frame[0] & END_STREAM_FLAG, 0);
    handle.wait_closed().await;
}

#[tokio::test]
async fn native_video_and_image_replies_match_live_text_saved_parts_and_send_message() {
    use inference_stream_response::Response;
    use run_inference_server_message::Message as Server;
    let chunks = [
        "Before\n\n<vid",
        "eo src=\"D:/media/示例 (1).mp4\" controls></vi",
        "deo>\n\n![cover](</work/cover.png>)",
    ];
    let text = chunks.concat();
    let args = json!({"message":text}).to_string();
    for send_message in [false, true] {
        let mut events = vec![ModelEvent::Start {
            model_call_id: "media".into(),
        }];
        if send_message {
            events.push(ModelEvent::ToolCallStart {
                index: 0,
                call_id: "show".into(),
                name: "SendMessage".into(),
            });
            let split = args.find("mp4").unwrap();
            for delta in [&args[..split], &args[split..]] {
                events.push(ModelEvent::ToolCallArgumentsDelta {
                    index: 0,
                    delta: delta.into(),
                });
            }
            events.push(ModelEvent::ToolCallEnd { index: 0 });
            events.push(ModelEvent::Done(FinishReason::ToolUse));
        } else {
            events.push(ModelEvent::TextStart);
            events.extend(chunks.map(|chunk| ModelEvent::TextDelta(chunk.into())));
            events.push(ModelEvent::TextEnd);
            events.push(ModelEvent::Done(FinishReason::Stop));
        }
        let mut live = String::new();
        let mut tool_args = String::new();
        let mut saved = None;
        super::response::stream_provider_invocation(
            "media".into(),
            "local".into(),
            4096,
            Box::pin(stream::iter(events.into_iter().map(Ok))),
            Arc::new(ReplayStateCache::default()),
            |event| {
                if let Server::InvocationResponse(frame) = event {
                    match frame.response.and_then(|message| message.response) {
                        Some(Response::TextPart(part)) => live.push_str(&part.text),
                        Some(Response::ToolCallPart(part)) if !part.is_complete => {
                            tool_args.push_str(&part.args)
                        }
                        Some(Response::ResponseInfo(info)) => {
                            saved = info.messages.into_iter().next()
                        }
                        _ => {}
                    }
                }
                true
            },
            CancellationToken::new(),
        )
        .await;
        let saved = saved.unwrap();
        if send_message {
            assert!(live.is_empty());
            assert_eq!(tool_args, args);
            assert_eq!(saved.tool_calls.len(), 1);
            assert_eq!(
                saved.tool_calls[0].raw_tool_call_args.as_deref(),
                Some(args.as_str())
            );
        } else {
            assert_eq!(live, text);
            assert_eq!(saved.content.as_deref(), Some(text.as_str()));
            assert_eq!(saved.assistant_text_parts.concat(), text);
        }
    }
}

#[tokio::test]
async fn upstream_failures_end_the_invocation_once_with_native_display_details() {
    use crate::cursor::protocol::inference::run_inference_server_message::Message as Payload;

    for partial in [true, false] {
        let mut events = Vec::new();
        if partial {
            events.push(Ok(ModelEvent::TextDelta("partial".into())));
        }
        events.push(Err(crate::Error::Provider(crate::ProviderFailure::http(
            "test provider",
            429,
            r#"{"error":{"message":"rate limit hit","code":"rate_limit"},"private":"omitted"}"#,
        ))));
        let mut sent = Vec::new();
        super::response::stream_provider_invocation(
            "current".into(),
            "local".into(),
            4096,
            Box::pin(stream::iter(events)),
            Arc::new(ReplayStateCache::default()),
            |event| {
                sent.push(event);
                true
            },
            CancellationToken::new(),
        )
        .await;
        let Some(Payload::InvocationEnd(end)) = sent.pop() else {
            panic!("missing terminal error")
        };
        assert_eq!(end.invocation_id, "current");
        assert!(end.delta_refused.is_none());
        let error = end.error.unwrap();
        assert_eq!(error.code, 9);
        assert_eq!(error.details.len(), 1);
        let detail = ai::ErrorDetails::decode(error.details[0].value.as_slice())
            .unwrap()
            .details
            .unwrap();
        assert!(detail.detail.contains("rate limit hit"));
        assert!(detail.detail.contains("429"));
        assert!(!detail.detail.contains("omitted"));
        assert_eq!(detail.should_show_immediate_error, Some(true));
        for item in sent {
            let Payload::InvocationResponse(part) = item else {
                panic!("duplicate terminal frame")
            };
            assert!(matches!(
                part.response.and_then(|message| message.response),
                Some(inference_stream_response::Response::InvocationId(_))
                    | Some(inference_stream_response::Response::TextPart(_))
            ));
        }
    }
}

#[tokio::test]
async fn cancel_invocation_aborts_in_flight_provider_stream() {
    let (_dir, store) = test_store().await;
    let model = store
        .create_model(&sample_model_input(
            "Slow Model",
            "gpt-5.4",
            ModelType::OpenAi,
        ))
        .await
        .expect("create model");

    let provider: Arc<dyn Provider> = Arc::new(MockProvider {
        recorded: Arc::new(Mutex::new(Vec::new())),
        mode: MockMode::SlowCancellable,
    });
    let compiler = PromptCompiler::new(
        PromptAssets::load(
            &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("prompt/cursor"),
        )
        .expect("load prompts"),
    );
    let registry = TransportRegistry::new(store.clone(), provider, compiler);

    let handle = registry
        .open_local_inference("req-cancel")
        .await
        .expect("open");
    let mut rx = handle.subscribe();

    let run_req = RunInferenceClientMessage {
        message: Some(run_inference_client_message::Message::RunRequest(
            RunInferenceRunRequest {
                conversation_id: uuid::Uuid::new_v4().to_string(),
                requested_model: Some(InferenceRequestedModel {
                    model_id: model.model_hash.clone(),
                    max_mode: false,
                    parameters: Vec::new(),
                    built_in_model: false,
                }),
                ..Default::default()
            },
        )),
        append_seq: 1,
    };
    handle
        .append(0, Bytes::from(run_req.encode_to_vec()))
        .await
        .unwrap();
    let _ = rx.recv().await.unwrap();

    let invoke = RunInferenceClientMessage {
        message: Some(run_inference_client_message::Message::InvokeModel(
            RunInferenceInvokeModel {
                invocation_id: "inv-slow".into(),
                request: Some(InferenceStreamRequest {
                    messages: vec![InferenceCoreMessage {
                        role: ROLE_USER,
                        content: Some(inference_core_message::Content::Text("wait".into())),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )),
        append_seq: 2,
    };
    handle
        .append(1, Bytes::from(invoke.encode_to_vec()))
        .await
        .unwrap();

    loop {
        let frame = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("timeout")
            .expect("frame");
        let (_, payload) = connect::decode_frames(&frame).unwrap()[0].clone();
        let msg = RunInferenceServerMessage::decode(payload.as_ref()).unwrap();
        if matches!(
            msg.message,
            Some(run_inference_server_message::Message::InvocationResponse(_))
        ) {
            break;
        }
    }

    let cancel = RunInferenceClientMessage {
        message: Some(run_inference_client_message::Message::CancelInvocation(
            RunInferenceCancelInvocation {
                invocation_id: "inv-slow".into(),
            },
        )),
        append_seq: 3,
    };
    handle
        .append(2, Bytes::from(cancel.encode_to_vec()))
        .await
        .unwrap();

    loop {
        let frame = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("timeout")
            .expect("frame");
        let (_, payload) = connect::decode_frames(&frame).unwrap()[0].clone();
        let msg = RunInferenceServerMessage::decode(payload.as_ref()).unwrap();
        if let Some(run_inference_server_message::Message::InvocationEnd(end)) = msg.message {
            assert_eq!(end.invocation_id, "inv-slow");
            assert_eq!(end.error.as_ref().map(|e| e.code), Some(1));
            break;
        }
    }

    handle.disconnect();
    handle.wait_closed().await;
}

#[test]
fn native_presentation_defaults_to_the_client_and_respects_classic_sessions() {
    for json in [r#"{}"#, r#"{"local_loop_enabled":true}"#] {
        let settings: CursorRuntimeSettings = serde_json::from_str(json).unwrap();
        assert_eq!(settings, CursorRuntimeSettings::default());
        assert!(settings.uses_native_presentation());
    }
    let classic: CursorRuntimeSettings =
        serde_json::from_str(r#"{"local_loop_enabled":false}"#).unwrap();
    assert!(!classic.uses_native_presentation());
    assert!(
        serde_json::from_str::<CursorRuntimeSettings>(r#"{"native_presentation":"true"}"#).is_err()
    );
}

#[tokio::test]
async fn native_inference_leaves_tool_descriptions_history_and_display_to_the_client() {
    use inference_stream_response::Response;
    use run_inference_client_message::Message as Client;
    use run_inference_server_message::Message as Server;

    let (_dir, store) = test_store().await;
    let model = store
        .create_model(&sample_model_input("Local", "fixture", ModelType::OpenAi))
        .await
        .unwrap();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let registry = TransportRegistry::new(
        store.clone(),
        Arc::new(MockProvider {
            recorded: recorded.clone(),
            mode: MockMode::TextReply,
        }),
        PromptCompiler::new(PromptAssets::embedded().unwrap()),
    );
    let original = r#"{"result":{"case":"success","value":{"filePath":"/work/assets/image.png"}}}"#;
    let start = Client::RunRequest(RunInferenceRunRequest {
        conversation_id: "presentation".into(),
        agent_mode: Some("client-mode".into()),
        turn_agent_mode: Some("client-mode".into()),
        requested_model: Some(InferenceRequestedModel {
            model_id: model.model_hash,
            ..Default::default()
        }),
        ..Default::default()
    });
    let invoke = Client::InvokeModel(RunInferenceInvokeModel {
        invocation_id: "display".into(),
        request: Some(InferenceStreamRequest {
            tools: ["SendMessage", "GenerateImage", "NewClientTool"]
                .map(|name| InferenceAgentTool {
                    name: name.into(),
                    description: format!("Native {name}"),
                    ..Default::default()
                })
                .to_vec(),
            messages: vec![InferenceCoreMessage {
                role: ROLE_TOOL,
                content: Some(inference_core_message::Content::ToolContent(
                    InferenceToolResultContent {
                        parts: vec![InferenceToolResultPart {
                            tool_call_id: "generated".into(),
                            tool_name: "GenerateImage".into(),
                            result: Some(prost_types::Value {
                                kind: Some(prost_types::value::Kind::StringValue(original.into())),
                            }),
                            ..Default::default()
                        }],
                    },
                )),
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    });
    for native in [true, false] {
        let handle = registry
            .open_local_inference(if native { "native" } else { "enhanced" })
            .await
            .unwrap();
        let mut rx = handle.subscribe();
        store
            .set_cursor_runtime_settings(CursorRuntimeSettings {
                native_presentation: !native,
                ..Default::default()
            })
            .await
            .unwrap();
        for (seqno, message) in [start.clone(), invoke.clone()].into_iter().enumerate() {
            let mut raw = RunInferenceClientMessage {
                message: Some(message),
                append_seq: seqno as u64 + 1,
            }
            .encode_to_vec();
            raw.extend_from_slice(&[0xb0, 0x09, 0x01]);
            handle.append(seqno as i64, Bytes::from(raw)).await.unwrap();
        }
        let mut live = String::new();
        let mut saved = None;
        let mut received_modes = false;
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .unwrap()
                .unwrap();
            let (_, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
            match RunInferenceServerMessage::decode(payload).unwrap().message {
                Some(Server::RunReady(ready)) => {
                    let metadata = ready.prompt_model_metadata.unwrap();
                    let mut modes = metadata
                        .agent_mode_configs
                        .iter()
                        .filter(|row| row.mode_id == "client-mode");
                    let mode = modes.next().expect("client mode echoed in run ready");
                    assert!(modes.next().is_none());
                    assert!(!mode.enable_ask_question_tool);
                    assert!(mode.switch_mode_tool_config.is_none());
                    received_modes = true;
                }
                Some(Server::InvocationResponse(response)) => match response
                    .response
                    .and_then(|part| part.response)
                {
                    Some(Response::TextPart(part)) => live.push_str(&part.text),
                    Some(Response::ResponseInfo(info)) => saved = info.messages.into_iter().next(),
                    _ => {}
                },
                Some(Server::InvocationEnd(end)) => {
                    assert!(end.error.is_none());
                    break;
                }
                _ => {}
            }
        }
        handle.disconnect();
        handle.wait_closed().await;
        assert!(received_modes);
        let request = recorded.lock().unwrap().pop().unwrap().request;
        assert_eq!(request.prompt.tools[2].name, "NewClientTool");
        assert_eq!(request.prompt.tools[2].description, "Native NewClientTool");
        let ProjectedContent::ToolResult(result) = &request.history[0].content else {
            panic!("expected image result")
        };
        if native {
            assert!(request.prompt.tools[0]
                .description
                .starts_with("Native SendMessage"));
            assert!(request.prompt.tools[0].description.contains("<video"));
            assert_eq!(result.content, original);
            assert_eq!(live, "Ready");
        } else {
            assert!(request.prompt.tools[0].description.contains("Markdown"));
            assert!(result.content.contains("Include this preview"));
            assert_eq!(
                live,
                "Ready\n\n![Generated image](</work/assets/image.png>)"
            );
        }
        let saved = saved.unwrap();
        assert_eq!(saved.content.as_deref(), Some(live.as_str()));
        assert_eq!(saved.assistant_text_parts.concat(), live);
    }
}

#[tokio::test]
async fn router_splits_byok_vs_official_run_inference_and_handles_side_rpcs_and_settings() {
    let (_dir, store) = test_store().await;
    assert!(
        serde_json::from_str::<CursorRuntimeSettings>("{}")
            .unwrap()
            .local_loop_enabled
    );
    assert!(
        store
            .cursor_runtime_settings()
            .await
            .unwrap()
            .local_loop_enabled
    );
    let disabled = store
        .set_cursor_runtime_settings(CursorRuntimeSettings {
            local_loop_enabled: false,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(!disabled.local_loop_enabled);
    assert!(
        !store
            .cursor_runtime_settings()
            .await
            .unwrap()
            .local_loop_enabled
    );
    let saved = store
        .set_cursor_runtime_settings(CursorRuntimeSettings {
            local_loop_enabled: true,
            native_presentation: true,
        })
        .await
        .unwrap();
    assert!(saved.local_loop_enabled);
    assert!(
        store
            .cursor_runtime_settings()
            .await
            .unwrap()
            .local_loop_enabled
    );

    let model = store
        .create_model(&sample_model_input(
            "Local BYOK",
            "claude-opus-4-6",
            ModelType::Anthropic,
        ))
        .await
        .expect("create model");

    let provider: Arc<dyn Provider> = Arc::new(MockProvider {
        recorded: Arc::new(Mutex::new(Vec::new())),
        mode: MockMode::RichTurn,
    });
    let compiler = PromptCompiler::new(
        PromptAssets::load(
            &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("prompt/cursor"),
        )
        .expect("load prompts"),
    );
    let registry = TransportRegistry::new(store.clone(), provider, compiler);
    let clients = NetworkClients::new(store.clone());
    let app = cursor::router(registry.clone(), clients).expect("router");

    let byok_req_id = "req-router-byok";
    let byok_msg = RunInferenceClientMessage {
        message: Some(run_inference_client_message::Message::RunRequest(
            RunInferenceRunRequest {
                conversation_id: uuid::Uuid::new_v4().to_string(),
                requested_model: Some(InferenceRequestedModel {
                    model_id: model.model_hash.clone(),
                    max_mode: false,
                    parameters: Vec::new(),
                    built_in_model: false,
                }),
                ..Default::default()
            },
        )),
        append_seq: 1,
    };
    let bidi_req = ai::BidiAppendRequest {
        data: String::new(),
        request_id: Some(ai::BidiRequestId {
            request_id: byok_req_id.into(),
        }),
        append_seqno: 0,
        data_binary: byok_msg.encode_to_vec(),
    };
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/aiserver.v1.BidiService/BidiAppend")
                .header(header::CONTENT_TYPE, "application/proto")
                .body(Body::from(bidi_req.encode_to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        registry.wait_route(byok_req_id).await,
        TransportRoute::LocalInference
    );

    let official_req_id = "req-router-official";
    let official_msg = RunInferenceClientMessage {
        message: Some(run_inference_client_message::Message::RunRequest(
            RunInferenceRunRequest {
                conversation_id: uuid::Uuid::new_v4().to_string(),
                requested_model: Some(InferenceRequestedModel {
                    model_id: "grok-4.7".into(),
                    max_mode: false,
                    parameters: Vec::new(),
                    built_in_model: true,
                }),
                ..Default::default()
            },
        )),
        append_seq: 1,
    };
    let official_bidi = ai::BidiAppendRequest {
        data: String::new(),
        request_id: Some(ai::BidiRequestId {
            request_id: official_req_id.into(),
        }),
        append_seqno: 0,
        data_binary: official_msg.encode_to_vec(),
    };
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/aiserver.v1.BidiService/BidiAppend")
                .header(header::CONTENT_TYPE, "application/proto")
                .header(
                    crate::api::cursor::proxy::UPSTREAM_URL_HEADER,
                    "http://127.0.0.1:1/aiserver.v1.BidiService/BidiAppend",
                )
                .body(Body::from(official_bidi.encode_to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(matches!(
        registry.upstream_route(official_req_id).await,
        Some(route) if route.kind == UpstreamKind::Inference
    ));

    let describe_req = RunDescribeImageRequest {
        image_data: STANDARD.encode([1, 2, 3]),
        mime_type: "image/png".into(),
        context_text: String::new(),
        model_id: model.model_hash.clone(),
        max_mode: false,
    };
    let describe_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(side_tools::RUN_DESCRIBE_IMAGE_PATH)
                .header(header::CONTENT_TYPE, "application/proto")
                .body(Body::from(describe_req.encode_to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(describe_resp.status(), StatusCode::OK);
    let body = to_bytes(describe_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let decoded_describe = RunDescribeImageResponse::decode(body.as_ref()).unwrap();
    assert!(!decoded_describe.applicable);

    let precaption_req = StartRunInferenceImagePrecaptionRequest {
        conversation_id: "conv-1".into(),
        image: vec![1, 2, 3, 4],
        mime_type: "image/png".into(),
        draft_text: String::new(),
        model_name: model.model_hash.clone(),
        before_submit_prompt_hooks_checked: true,
    };
    let precaption_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(side_tools::START_IMAGE_PRECAPTION_PATH)
                .header(header::CONTENT_TYPE, "application/proto")
                .body(Body::from(precaption_req.encode_to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(precaption_resp.status(), StatusCode::OK);
    let body = to_bytes(precaption_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let decoded_precaption =
        StartRunInferenceImagePrecaptionResponse::decode(body.as_ref()).unwrap();
    assert_eq!(decoded_precaption.outcome, PRECAPTION_OUTCOME_NOT_NEEDED);
    assert_eq!(decoded_precaption.content_sha256.len(), 64);

    let x_search_req = RunXSearchRequest {
        query: String::new(),
        from_date: None,
        to_date: None,
        allowed_x_handles: Vec::new(),
        excluded_x_handles: Vec::new(),
        model_id: model.model_hash.clone(),
        max_mode: false,
        call_signature: None,
    };
    let x_search_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(side_tools::RUN_X_SEARCH_PATH)
                .header(header::CONTENT_TYPE, "application/proto")
                .body(Body::from(x_search_req.encode_to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(x_search_resp.status(), StatusCode::OK);
    let body = to_bytes(x_search_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let decoded_x = RunXSearchResponse::decode(body.as_ref()).unwrap();
    assert!(matches!(
        decoded_x.result,
        Some(run_x_search_response::Result::Error(_))
    ));

    let web_search_req = RunWebSearchRequest {
        search_term: String::new(),
        model_id: "grok-4.7".into(),
        call_signature: Some("signed-by-cursor".into()),
        ..Default::default()
    };
    let web_search_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(side_tools::RUN_WEB_SEARCH_PATH)
                .header(header::CONTENT_TYPE, "application/proto")
                .header(
                    crate::api::cursor::proxy::UPSTREAM_URL_HEADER,
                    "http://127.0.0.1:1/aiserver.v1.AiService/RunWebSearch",
                )
                .body(Body::from(web_search_req.encode_to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(web_search_resp.status(), StatusCode::OK);
    let body = to_bytes(web_search_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let decoded_web = RunWebSearchResponse::decode(body.as_ref()).unwrap();
    assert!(decoded_web.documents.is_empty());
    assert!(decoded_web
        .answer
        .as_deref()
        .is_some_and(|answer| answer.contains("query is empty")));

    let telemetry_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(side_tools::RECORD_FOLLOWUP_CLASSIFICATION_PATH)
                .header(header::CONTENT_TYPE, "application/proto")
                .body(Body::from(Vec::new()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(telemetry_resp.status(), StatusCode::OK);

    registry.shutdown().await;
}

#[tokio::test]
async fn stream_provider_invocation_serializes_parallel_tool_calls_without_overlap() {
    let events = vec![
        Ok(ModelEvent::Start {
            model_call_id: "call-1".into(),
        }),
        Ok(ModelEvent::ToolCallStart {
            index: 0,
            call_id: "tc-a".into(),
            name: "Read".into(),
        }),
        Ok(ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: "{\"path\":\"a".into(),
        }),
        Ok(ModelEvent::ToolCallStart {
            index: 1,
            call_id: "tc-b".into(),
            name: "Read".into(),
        }),
        Ok(ModelEvent::ToolCallArgumentsDelta {
            index: 1,
            delta: "{\"path\":\"b.rs\"}".into(),
        }),
        Ok(ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: ".rs\"}".into(),
        }),
        Ok(ModelEvent::ToolCallEnd { index: 0 }),
        Ok(ModelEvent::ToolCallEnd { index: 1 }),
        Ok(ModelEvent::Done(FinishReason::ToolUse)),
    ];
    let provider_stream: ProviderStream = Box::pin(stream::iter(events));
    let replay_cache = Arc::new(ReplayStateCache::default());
    let mut emitted = Vec::new();
    super::response::stream_provider_invocation(
        "inv-parallel".into(),
        "test-model".into(),
        200_000,
        provider_stream,
        replay_cache,
        |payload| {
            emitted.push(payload);
            true
        },
        CancellationToken::new(),
    )
    .await;

    let mut active_id: Option<String> = None;
    let mut completed_ids = Vec::new();
    for payload in emitted {
        let run_inference_server_message::Message::InvocationResponse(resp) = payload else {
            continue;
        };
        let Some(inference_stream_response::Response::ToolCallPart(part)) =
            resp.response.and_then(|r| r.response)
        else {
            continue;
        };
        assert!(
            !completed_ids.contains(&part.tool_call_id),
            "received chunk for already completed tool_call_id {}",
            part.tool_call_id
        );
        if let Some(current) = &active_id {
            assert_eq!(
                current, &part.tool_call_id,
                "overlapping tool call stream: active={current}, got={}",
                part.tool_call_id
            );
        }
        if part.is_complete {
            completed_ids.push(part.tool_call_id);
            active_id = None;
        } else {
            active_id = Some(part.tool_call_id);
        }
    }

    assert_eq!(completed_ids, vec!["tc-a", "tc-b"]);
    assert!(active_id.is_none());
}
