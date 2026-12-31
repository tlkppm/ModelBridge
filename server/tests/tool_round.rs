//! Verifies Tool dispatch, completion gating, and result continuation.
#[path = "support/fake_provider.rs"]
mod fake_provider;
#[path = "support/fixtures.rs"]
mod fixtures;

use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

use cursor_server::{
    cursor::prompting::{PromptAssets, PromptCompiler},
    cursor::{
        protocol::{connect, proto::agent::v1 as pb},
        tools::{
            codec,
            runtime::{CursorToolRuntime, ExecContext},
            ClientToolEvent, ToolBatchState, ToolDispatcher,
        },
    },
    cursor::{TransportCommand, TransportRegistry},
    model::{
        ContentPart, MessageContent, ModelConfigInput, ModelType, ProjectedContent, ToolCall,
        ToolResultContent, OPENAI_CHAT_ENDPOINT,
    },
    provider::{FinishReason, ModelEvent},
    run::consume_model_cycle,
    store::BlobId,
};
use prost::Message;
use serde_json::json;
use tokio_util::sync::CancellationToken;

fn call(id: &str, name: &str) -> ToolCall {
    ToolCall {
        index: 0,
        call_id: id.into(),
        model_call_id: "model:0".into(),
        name: name.into(),
        arguments_text: "{}".into(),
        arguments: json!({}),
        argument_error: None,
    }
}

fn exec_context() -> ExecContext {
    ExecContext {
        conversation_id: "conversation".into(),
        root_conversation_id: "conversation".into(),
        default_subagent_model: "model".into(),
        subagent_model: None,
        terminals_folder: "/tmp/terminals".into(),
        project_folder: "/tmp/project".into(),
        artifacts_folder: None,
        workspace_paths: vec!["/tmp/workspace".into()],
        admin_command_denylist: Vec::new(),
        allow_subagents: true,
        subagents_disabled: false,
        mcp_routes: std::collections::HashMap::new(),
    }
}

fn mcp_context(server: &str, provider: &str, tool: &str) -> ExecContext {
    let mut context = exec_context();
    context.mcp_routes.insert(
        (server.into(), tool.into()),
        cursor_server::cursor::tools::runtime::McpRoute {
            name: format!("{server}-{tool}"),
            provider_identifier: provider.into(),
            tool_name: tool.into(),
            description: "fixture MCP tool".into(),
        },
    );
    context
}

#[tokio::test]
async fn malformed_provider_tool_json_is_kept_as_a_tool_validation_error() {
    let stream = Box::pin(futures_util::stream::iter(vec![
        Ok(ModelEvent::Start {
            model_call_id: "model-call".into(),
        }),
        Ok(ModelEvent::ToolCallStart {
            index: 0,
            call_id: "call-malformed".into(),
            name: "Read".into(),
        }),
        Ok(ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: "{\"path\":".into(),
        }),
        Ok(ModelEvent::ToolCallEnd { index: 0 }),
        Ok(ModelEvent::Done(FinishReason::ToolUse)),
    ]));
    let (events, _receiver) = tokio::sync::mpsc::channel(16);
    let result = consume_model_cycle(stream, &events, &CancellationToken::new())
        .await
        .expect("malformed tool JSON must not fail the model cycle");

    assert_eq!(result.calls.len(), 1);
    assert!(result.calls[0]
        .argument_error
        .as_deref()
        .is_some_and(|message| message.contains("not valid JSON")));
    assert_eq!(result.calls[0].arguments, json!({}));
}

#[test]
fn dynamic_mcp_call_routes_to_the_captured_exec_message() {
    let call = ToolCall {
        index: 0,
        call_id: "mcp-call".into(),
        model_call_id: "model:0".into(),
        name: "mcp_repo_lookup".into(),
        arguments_text: "{\"query\":\"x\"}".into(),
        arguments: json!({"query": "x"}),
        argument_error: None,
    };
    let definition = pb::McpToolDefinition {
        name: "mcp_repo_lookup".into(),
        provider_identifier: "repo".into(),
        tool_name: "lookup".into(),
        description: "lookup".into(),
        input_schema: None,
        input_schema_json: None,
    };
    let message = codec::mcp_request(7, &call, &definition).unwrap();
    let Some(pb::agent_server_message::Message::ExecServerMessage(exec)) = message.message else {
        panic!("expected ExecServerMessage")
    };
    let Some(pb::exec_server_message::Message::McpArgs(args)) = exec.message else {
        panic!("expected McpArgs")
    };
    assert_eq!(exec.exec_id, "mcp-call");
    assert_eq!(args.provider_identifier, "repo");
    assert_eq!(args.tool_name, "lookup");
    assert_eq!(
        args.args["query"].kind,
        Some(prost_types::value::Kind::StringValue("x".into()))
    );
}

#[tokio::test]
async fn dynamic_mcp_uses_one_definition_for_stream_ui_exec_and_result() {
    let definition = pb::McpToolDefinition {
        name: "cursor-ide-browser-browser_navigate".into(),
        provider_identifier: "cursor-ide-browser".into(),
        tool_name: "browser_navigate".into(),
        description: "Navigate the browser".into(),
        ..Default::default()
    };
    let definitions = BTreeMap::from([(definition.name.clone(), definition.clone())]);
    let event = cursor_server::provider::ModelEvent::ToolCallStart {
        index: 0,
        call_id: "browser-call".into(),
        name: definition.name.clone(),
    };
    let partial =
        cursor_server::cursor::protocol::events::response_event(&event, "model:0", &definitions)
            .unwrap()
            .unwrap();
    let Some(pb::agent_server_message::Message::InteractionUpdate(update)) = partial.message else {
        panic!("expected interaction update")
    };
    let Some(pb::interaction_update::Message::PartialToolCall(partial)) = update.message else {
        panic!("expected partial tool call")
    };
    let partial = partial.tool_call.unwrap();
    assert_eq!(partial.started_at_ms, None);
    let Some(pb::tool_call::Tool::McpToolCall(tool)) = partial.tool else {
        panic!("expected MCP placeholder")
    };
    assert_eq!(tool.args.unwrap().tool_name, "browser_navigate");

    let runtime = CursorToolRuntime::default();
    let dispatcher = ToolDispatcher::new(runtime.clone());
    let mut invocation = call("browser-call", &definition.name);
    invocation.arguments = json!({"url": "https://example.com"});
    let dispatched = dispatcher
        .start_batch(
            &[invocation],
            ToolBatchState {
                completed: &HashSet::new(),
                started: &HashSet::new(),
                response_text: "",
                response_thinking: "",
            },
            &[],
            &definitions,
            &exec_context(),
        )
        .await
        .unwrap();
    assert_eq!(dispatched[0].messages.len(), 2);
    let Some(pb::agent_server_message::Message::InteractionUpdate(update)) =
        dispatched[0].messages[0].message.as_ref()
    else {
        panic!("expected tool-start interaction")
    };
    let Some(pb::interaction_update::Message::ToolCallStarted(started)) = update.message.as_ref()
    else {
        panic!("expected tool-start message")
    };
    assert!(started.tool_call.as_ref().unwrap().started_at_ms.is_some());
    let Some(pb::agent_server_message::Message::ExecServerMessage(exec)) =
        dispatched[0].messages[1].message.as_ref()
    else {
        panic!("expected MCP Exec")
    };
    let event = codec::client_event(
        &pb::ExecClientMessage {
            id: exec.id,
            message: Some(pb::exec_client_message::Message::McpResult(pb::McpResult {
                result: Some(pb::mcp_result::Result::Success(pb::McpSuccess {
                    content: vec![pb::McpToolResultContentItem {
                        content: Some(pb::mcp_tool_result_content_item::Content::Text(
                            pb::McpTextContent {
                                text: "navigated".into(),
                                output_location: None,
                            },
                        )),
                    }],
                    is_error: false,
                    structured_content: None,
                })),
            })),
            ..Default::default()
        },
        &runtime,
    )
    .await
    .unwrap();
    let codec::ClientExecEvent::Completed(completion) = event else {
        panic!("expected completed MCP result")
    };
    let Some(pb::tool_call::Tool::McpToolCall(tool)) = &completion.tool_call().tool else {
        panic!("expected rendered MCP result")
    };
    assert_eq!(tool.args.as_ref().unwrap().name, definition.name);
    assert!(tool.result.is_some());
}

#[tokio::test]
async fn call_mcp_tool_uses_the_request_descriptor_and_returns_client_errors_to_the_model() {
    let runtime = CursorToolRuntime::default();
    let dispatcher = ToolDispatcher::new(runtime.clone());
    let completed = HashSet::new();
    let started = HashSet::new();
    let mut invocation = call("call-mcp", "CallMcpTool");
    invocation.arguments = json!({
        "server": "plugin-browser-use-browser-use",
        "toolName": "browser_exec",
        "description": "run browser code",
        "arguments": {"code": "print('ok')"}
    });
    let requests = dispatcher
        .start_batch(
            &[invocation],
            ToolBatchState {
                completed: &completed,
                started: &started,
                response_text: "",
                response_thinking: "",
            },
            &[],
            &BTreeMap::new(),
            &mcp_context(
                "plugin-browser-use-browser-use",
                "browser-use",
                "browser_exec",
            ),
        )
        .await
        .unwrap();
    let Some(pb::agent_server_message::Message::ExecServerMessage(exec)) =
        requests[0].messages[1].message.as_ref()
    else {
        panic!("expected MCP Exec")
    };
    let Some(pb::exec_server_message::Message::McpArgs(args)) = exec.message.as_ref() else {
        panic!("expected McpArgs")
    };
    assert_eq!(args.name, "plugin-browser-use-browser-use-browser_exec");
    assert_eq!(args.provider_identifier, "browser-use");
    assert_eq!(args.tool_name, "browser_exec");
    assert_eq!(args.server_identifier, "plugin-browser-use-browser-use");
    assert_eq!(
        args.args["code"].kind,
        Some(prost_types::value::Kind::StringValue("print('ok')".into()))
    );

    let event = codec::client_event(
        &pb::ExecClientMessage {
            id: exec.id,
            message: Some(pb::exec_client_message::Message::McpResult(pb::McpResult {
                result: Some(pb::mcp_result::Result::Error(pb::McpError {
                    error: "invalid browser arguments".into(),
                })),
            })),
            ..Default::default()
        },
        &runtime,
    )
    .await
    .unwrap();
    let codec::ClientExecEvent::Completed(completion) = event else {
        panic!("expected MCP completion")
    };
    assert_eq!(completion.result().content, "invalid browser arguments");
    assert!(completion.result().is_error);
}

#[tokio::test]
async fn mcp_auth_uses_the_cursor_auth_interaction_without_a_tool_definition() {
    let runtime = CursorToolRuntime::default();
    let dispatcher = ToolDispatcher::new(runtime.clone());
    let completed = HashSet::new();
    let started = HashSet::new();
    let mut auth = call("auth-gmail", "CallMcpTool");
    auth.arguments = json!({
        "server": "plugin-gmail-gmail",
        "toolName": "mcp_auth",
        "arguments": {}
    });
    let request = dispatcher
        .start_batch(
            &[auth],
            ToolBatchState {
                completed: &completed,
                started: &started,
                response_text: "",
                response_thinking: "",
            },
            &[],
            &BTreeMap::new(),
            &exec_context(),
        )
        .await
        .unwrap();
    let Some(pb::agent_server_message::Message::InteractionQuery(query)) =
        request[0].messages[1].message.as_ref()
    else {
        panic!("expected MCP auth interaction")
    };
    let Some(pb::interaction_query::Query::McpAuthRequestQuery(auth)) = query.query.as_ref() else {
        panic!("expected MCP auth query")
    };
    let args = auth.args.as_ref().unwrap();
    assert_eq!(args.server_identifier, "plugin-gmail-gmail");
    assert_eq!(args.tool_call_id, "auth-gmail");

    let event = dispatcher
        .interaction_response(&pb::InteractionResponse {
            id: query.id,
            result: Some(pb::interaction_response::Result::McpAuthRequestResponse(
                pb::McpAuthRequestResponse {
                    result: Some(pb::mcp_auth_request_response::Result::Approved(
                        pb::mcp_auth_request_response::Approved {},
                    )),
                },
            )),
        })
        .await
        .unwrap();
    let ClientToolEvent::Completed(completion) = event else {
        panic!("expected MCP auth completion")
    };
    let Some(pb::tool_call::Tool::McpAuthToolCall(auth)) = &completion.tool_call().tool else {
        panic!("expected MCP auth tool call")
    };
    assert!(matches!(
        auth.result.as_ref().and_then(|result| result.result.as_ref()),
        Some(pb::mcp_auth_result::Result::Success(success))
            if success.server_identifier == "plugin-gmail-gmail"
    ));
}

#[tokio::test]
async fn unknown_mcp_descriptor_returns_a_tool_error_without_client_discovery() {
    let dispatcher = ToolDispatcher::new(CursorToolRuntime::default());
    let completed = HashSet::new();
    let started = HashSet::new();
    let mut invocation = call("call-fast-context", "CallMcpTool");
    invocation.arguments = json!({
        "server": "fast-context",
        "toolName": "fast_context_search",
        "arguments": {"query": "MCP dispatch"}
    });
    let dispatched = dispatcher
        .start_batch(
            &[invocation],
            ToolBatchState {
                completed: &completed,
                started: &started,
                response_text: "",
                response_thinking: "",
            },
            &[],
            &BTreeMap::new(),
            &exec_context(),
        )
        .await
        .unwrap();
    assert_eq!(dispatched[0].messages.len(), 1);
    let completion = dispatched[0]
        .completion
        .as_ref()
        .expect("missing descriptor should complete as a tool error");
    assert!(completion.result().is_error);
    assert!(completion.result().content.contains("descriptor not found"));
}

#[tokio::test]
async fn invalid_tool_arguments_complete_as_tool_errors() {
    let dispatcher = ToolDispatcher::new(CursorToolRuntime::default());
    let completed = HashSet::new();
    let started = HashSet::new();
    let state = || ToolBatchState {
        completed: &completed,
        started: &started,
        response_text: "",
        response_thinking: "",
    };

    let mut malformed = call("call-malformed", "Read");
    malformed.argument_error = Some("Read arguments are not valid JSON".into());
    let mut missing = call("call-missing", "Shell");
    missing.arguments = json!({"description": "missing command"});
    let mut wrong_type = call("call-type", "Shell");
    wrong_type.arguments = json!({"command": 42});
    let mut invalid_timeout = call("call-timeout", "Shell");
    invalid_timeout.arguments = json!({"command": "pwd", "block_until_ms": -1});

    for (invocation, expected) in [
        (malformed, "not valid JSON"),
        (missing, "missing command"),
        (wrong_type, "missing command"),
        (invalid_timeout, "out of range"),
    ] {
        let dispatched = dispatcher
            .start_batch(
                &[invocation],
                state(),
                &[],
                &BTreeMap::new(),
                &exec_context(),
            )
            .await
            .unwrap();
        let completion = dispatched[0]
            .completion
            .as_ref()
            .expect("invalid arguments must complete as a tool error");
        assert!(completion.result().is_error);
        assert!(completion.result().content.contains(expected));
    }
}

#[tokio::test]
async fn shell_uses_background_timeout_and_preserves_stream_identity() {
    let mut shell = call("call-shell", "Shell");
    shell.arguments = json!({
        "command": "python3 -m http.server 8000",
        "working_directory": "/tmp/project",
        "block_until_ms": 3000,
        "description": "Start HTTP server"
    });
    let context = exec_context();
    let request = codec::request(7, &shell, &context).unwrap();
    let Some(pb::agent_server_message::Message::ExecServerMessage(request)) = request.message
    else {
        panic!("expected ExecServerMessage")
    };
    assert_eq!(request.accept_hook_additional_contexts, Some(true));
    let Some(pb::exec_server_message::Message::ShellStreamArgs(args)) = request.message else {
        panic!("expected ShellArgs")
    };
    assert_eq!(args.timeout, 3000);
    assert_eq!(
        args.timeout_behavior,
        pb::TimeoutBehavior::Background as i32
    );
    assert_eq!(args.hard_timeout, Some(86_400_000));
    assert_eq!(args.description.as_deref(), Some("Start HTTP server"));
    assert!(args.close_stdin);
    assert_eq!(args.conversation_id.as_deref(), Some("conversation"));
    assert_eq!(args.file_output_threshold_bytes, Some(40_000));
    assert_eq!(args.simple_commands, ["python3 -m http.server 8000"]);
    let parsing = args.parsing_result.as_ref().unwrap();
    assert!(!parsing.parsing_failed);
    assert_eq!(parsing.executable_commands.len(), 1);
    let executable = &parsing.executable_commands[0];
    assert_eq!(executable.name, "python3");
    assert_eq!(executable.full_text, "python3 -m http.server 8000");
    assert_eq!(
        executable
            .args
            .iter()
            .map(|argument| (argument.r#type.as_str(), argument.value.as_str()))
            .collect::<Vec<_>>(),
        [("word", "-m"), ("word", "http.server"), ("word", "8000")]
    );

    let rendered = cursor_server::cursor::tools::codec::render_tool_call(&shell, false).unwrap();
    let Some(pb::tool_call::Tool::ShellToolCall(rendered)) = rendered.tool else {
        panic!("expected rendered ShellToolCall")
    };
    assert_eq!(rendered.description.as_deref(), Some("Start HTTP server"));
    assert_eq!(
        rendered.args.and_then(|args| args.description),
        Some("Start HTTP server".into())
    );

    let pending = CursorToolRuntime::default();
    let id = pending.reserve_exec(&shell, &context).await.unwrap();
    let delta = codec::client_event(
        &pb::ExecClientMessage {
            id,
            message: Some(pb::exec_client_message::Message::ShellStream(
                pb::ShellStream {
                    event: Some(pb::shell_stream::Event::Stdout(pb::ShellStreamStdout {
                        data: "Serving HTTP on port 8000\n".into(),
                    })),
                },
            )),
            ..Default::default()
        },
        &pending,
    )
    .await
    .unwrap();
    let codec::ClientExecEvent::Delta(delta) = delta else {
        panic!("expected Shell stdout delta")
    };
    let Some(pb::agent_server_message::Message::InteractionUpdate(delta)) = delta.message else {
        panic!("expected InteractionUpdate")
    };
    let Some(pb::interaction_update::Message::ToolCallDelta(delta)) = delta.message else {
        panic!("expected ToolCallDelta")
    };
    assert_eq!(delta.call_id, "call-shell");
    assert_eq!(delta.model_call_id, "model:0");
    let Some(pb::tool_call_delta::Delta::ShellToolCallDelta(shell_delta)) =
        delta.tool_call_delta.and_then(|delta| delta.delta)
    else {
        panic!("expected ShellToolCallDelta")
    };
    let Some(pb::shell_tool_call_delta::Delta::Stdout(stdout)) = shell_delta.delta else {
        panic!("expected stdout")
    };
    assert_eq!(stdout.content, "Serving HTTP on port 8000\n");

    let completion = codec::client_event(
        &pb::ExecClientMessage {
            id,
            message: Some(pb::exec_client_message::Message::ShellStream(
                pb::ShellStream {
                    event: Some(pb::shell_stream::Event::Backgrounded(
                        pb::ShellStreamBackgrounded {
                            shell_id: 42,
                            command: "python3 -m http.server 8000".into(),
                            working_directory: "/tmp/project".into(),
                            pid: Some(1234),
                            ms_to_wait: Some(3000),
                            reason: Some(pb::ShellBackgroundReason::Timeout as i32),
                        },
                    )),
                },
            )),
            ..Default::default()
        },
        &pending,
    )
    .await
    .unwrap();
    let codec::ClientExecEvent::Completed(completion) = completion else {
        panic!("expected background completion")
    };
    assert_eq!(
        completion.result().content,
        (
            "shell running in background shell_id=42 pid=1234 terminals_folder=/tmp/terminals\nServing HTTP on port 8000\n"
        )
    );
    let Some(pb::tool_call::Tool::ShellToolCall(tool)) = &completion.tool_call().tool else {
        panic!("expected ShellToolCall")
    };
    let result = tool.result.as_ref().expect("background ShellResult");
    assert_eq!(result.is_background, Some(true));
    assert_eq!(result.terminals_folder.as_deref(), Some("/tmp/terminals"));
    assert_eq!(result.pid, Some(1234));
    assert!(
        pending.drain_running().await.is_empty(),
        "a backgrounded Shell is no longer an abortable Run Exec"
    );
}

#[tokio::test]
async fn exec_ids_are_monotonic_and_released_ids_are_not_reused() {
    let pending = CursorToolRuntime::default();
    let first = pending
        .reserve_exec(&call("call-1", "Read"), &exec_context())
        .await
        .unwrap();
    assert_eq!(first, 1);
    assert_eq!(
        pending.exec_call(first).await.map(|call| call.call_id),
        Some("call-1".into())
    );
    pending.discard_exec(first).await;
    assert!(pending.exec_call(first).await.is_none());

    let second = pending
        .reserve_exec(&call("call-2", "Read"), &exec_context())
        .await
        .unwrap();
    assert_eq!(second, 2, "released Exec ids must not be reused in one Run");

    let interaction = pending
        .reserve_interaction(&call("call-3", "AskQuestion"), "")
        .await
        .unwrap();
    assert_eq!(
        interaction, 3,
        "Exec and Interaction share one wire-id space"
    );
}

#[tokio::test]
async fn empty_exec_client_message_is_not_a_terminal_result() {
    let pending = CursorToolRuntime::default();
    let id = pending
        .reserve_exec(&call("call-1", "Read"), &exec_context())
        .await
        .unwrap();
    let event = codec::client_event(
        &pb::ExecClientMessage {
            id,
            message: None,
            ..Default::default()
        },
        &pending,
    )
    .await
    .unwrap();
    assert!(matches!(event, codec::ClientExecEvent::Pending));
    assert_eq!(
        pending.exec_call(id).await.map(|call| call.call_id),
        Some("call-1".into())
    );
}

#[tokio::test]
async fn exec_stream_close_without_a_terminal_result_becomes_a_tool_error() {
    let pending = CursorToolRuntime::default();
    let mut shell = call("call-1", "Shell");
    shell.arguments = json!({"command": "git status"});
    let id = pending.reserve_exec(&shell, &exec_context()).await.unwrap();

    let completion = codec::stream_closed(id, &pending)
        .await
        .unwrap()
        .expect("a running Exec should complete when its stream closes");

    assert_eq!(completion.result().call_id, "call-1");
    assert!(completion.result().is_error);
    assert_eq!(
        completion.result().content,
        "Cursor Exec stream closed before returning a terminal result"
    );
    let Some(pb::tool_call::Tool::ShellToolCall(shell)) = &completion.tool_call().tool else {
        panic!("expected typed Shell completion")
    };
    assert!(matches!(
        shell.result.as_ref().and_then(|result| result.result.as_ref()),
        Some(pb::shell_result::Result::SpawnError(error))
            if error.error == "Cursor Exec stream closed before returning a terminal result"
    ));
    assert!(pending.exec_call(id).await.is_none());
    assert!(codec::stream_closed(id, &pending).await.unwrap().is_none());
}

#[tokio::test]
async fn tool_success_is_not_inferred_from_debug_text() {
    let pending = CursorToolRuntime::default();
    let mut write = call("call-1", "Write");
    write.arguments = json!({"path": "/tmp/a", "contents": "x"});
    let id = pending.reserve_exec(&write, &exec_context()).await.unwrap();
    let event = codec::client_event(
        &pb::ExecClientMessage {
            id,
            message: Some(pb::exec_client_message::Message::WriteResult(
                pb::WriteResult {
                    result: Some(pb::write_result::Result::Success(pb::WriteSuccess {
                        path: "/tmp/a".into(),
                        file_content_after_write: Some("enum Error { Example }".into()),
                        ..Default::default()
                    })),
                },
            )),
            ..Default::default()
        },
        &pending,
    )
    .await
    .unwrap();
    let codec::ClientExecEvent::Completed(completion) = event else {
        panic!("expected terminal write result")
    };
    assert!(!completion.result().is_error);
    assert!(matches!(
        completion.tool_call().tool,
        Some(pb::tool_call::Tool::EditToolCall(_))
    ));
}

#[tokio::test]
async fn new_task_result_exposes_the_subagent_name_and_id_to_the_model() {
    let pending = CursorToolRuntime::default();
    let mut task = call("call-task", "Task");
    task.arguments = json!({
        "description": "Analyze game logic",
        "prompt": "Inspect the game",
        "run_in_background": true,
        "subagent_type": "generalPurpose"
    });
    let id = pending.reserve_exec(&task, &exec_context()).await.unwrap();
    let event = codec::client_event(
        &pb::ExecClientMessage {
            id,
            message: Some(pb::exec_client_message::Message::SubagentResult(
                pb::SubagentResult {
                    result: Some(pb::subagent_result::Result::Success(pb::SubagentSuccess {
                        agent_id: "child-id".into(),
                        ..Default::default()
                    })),
                },
            )),
            ..Default::default()
        },
        &pending,
    )
    .await
    .unwrap();
    let codec::ClientExecEvent::Completed(completion) = event else {
        panic!("expected terminal Task result")
    };

    assert_eq!(
        completion.result().content,
        "Subagent name: Analyze game logic\nSubagent ID: child-id"
    );
    let Some(pb::tool_call::Tool::TaskToolCall(tool)) = &completion.tool_call().tool else {
        panic!("expected TaskToolCall")
    };
    let Some(pb::task_result::Result::Success(success)) = tool
        .result
        .as_ref()
        .and_then(|result| result.result.as_ref())
    else {
        panic!("expected typed Task success")
    };
    assert_eq!(success.agent_id.as_deref(), Some("child-id"));
}

#[tokio::test]
async fn an_exec_result_must_match_the_reserved_tool() {
    let pending = CursorToolRuntime::default();
    let id = pending
        .reserve_exec(&call("call-1", "Read"), &exec_context())
        .await
        .unwrap();
    let result = codec::client_event(
        &pb::ExecClientMessage {
            id,
            message: Some(pb::exec_client_message::Message::WriteResult(
                pb::WriteResult {
                    result: Some(pb::write_result::Result::Success(pb::WriteSuccess {
                        path: "/tmp/a".into(),
                        ..Default::default()
                    })),
                },
            )),
            ..Default::default()
        },
        &pending,
    )
    .await
    .unwrap();
    let codec::ClientExecEvent::Completed(completion) = result else {
        panic!("mismatched result must complete as a tool error")
    };
    assert!(completion.result().is_error);
    assert!(completion
        .result()
        .content
        .contains("unexpected Exec result for tool Read"));
    assert!(pending.exec_call(id).await.is_none());
    assert_eq!(pending.completed_call(id).await.as_deref(), Some("call-1"));
    let duplicate = codec::client_event(
        &pb::ExecClientMessage {
            id,
            message: None,
            ..Default::default()
        },
        &pending,
    )
    .await
    .unwrap();
    assert!(matches!(duplicate, codec::ClientExecEvent::Pending));
}

#[tokio::test]
async fn unknown_exec_id_is_ignored() {
    let result = codec::client_event(
        &pb::ExecClientMessage {
            id: 999,
            message: Some(pb::exec_client_message::Message::ReadResult(
                pb::ReadResult::default(),
            )),
            ..Default::default()
        },
        &CursorToolRuntime::default(),
    )
    .await
    .unwrap();
    assert!(matches!(result, codec::ClientExecEvent::Pending));
}

#[tokio::test]
async fn one_run_can_auto_compact_again_after_more_tool_output() {
    let (_directory, store) = fixtures::temp_store().await;
    let model = store
        .create_model(&ModelConfigInput {
            sort_order: 0,
            display_name: "Repeated compaction".into(),
            group_name: None,
            provider_id: None,
            model_type: ModelType::OpenAi,
            base_url: "https://example.com/v1/chat/completions".into(),
            use_full_url: true,
            api_key: "test-key".into(),
            tooltip_data: "Repeated compaction".into(),
            model_id: "repeated-compaction-model".into(),
            reasoning_effort: None,
            openai_endpoint: OPENAI_CHAT_ENDPOINT.into(),
            openai_extra_params_enabled: false,
            openai_extra_params: json!({}),
            custom_headers_enabled: false,
            custom_headers: json!({}),
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: json!({}),
            context_window_tokens: Some(25_000),
            max_completion_tokens: None,
            anthropic_max_tokens: None,
            anthropic_thinking_effort: None,
            thinking_budget_tokens: None,
        })
        .await
        .unwrap();
    let provider = fake_provider::FakeProvider::default();
    provider.push(tool_call_response("repeat-call-1"));
    provider.push(text_events("first summary"));
    provider.push(tool_call_response("repeat-call-2"));
    provider.push(text_events("second summary"));
    provider.push(text_events("done"));
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let registry = TransportRegistry::new(
        store,
        Arc::new(provider.clone()),
        PromptCompiler::new(assets),
    );
    let handle = registry
        .get_or_create("repeated-compaction-request")
        .await
        .unwrap();
    let mut output = handle.subscribe();
    handle
        .command(TransportCommand::Append {
            seqno: 0,
            message: Box::new(client_run_for_model(
                "repeated-compaction-conversation",
                "repeated-compaction-request",
                &model.model_hash,
            )),
        })
        .await
        .unwrap();
    let mut seqno = 1;
    let oversized = format!("HEAD{}TAIL", "x".repeat(4 * 1024 * 1024));
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(10), output.recv())
            .await
            .unwrap()
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            break;
        }
        let server = pb::AgentServerMessage::decode(payload).unwrap();
        match server.message {
            Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(kv_ack(kv.id)),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            }
            Some(pb::agent_server_message::Message::ExecServerMessage(exec)) => {
                let exec_id = exec.id;
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(pb::AgentClientMessage {
                            message: Some(pb::agent_client_message::Message::ExecClientMessage(
                                pb::ExecClientMessage {
                                    id: exec_id,
                                    exec_id: String::new(),
                                    message: Some(pb::exec_client_message::Message::ReadResult(
                                        pb::ReadResult {
                                            result: Some(pb::read_result::Result::Success(
                                                pb::ReadSuccess {
                                                    path: "/tmp/large.txt".into(),
                                                    total_lines: 1,
                                                    file_size: oversized.len() as i64,
                                                    output: Some(
                                                        pb::read_success::Output::Content(
                                                            oversized.clone(),
                                                        ),
                                                    ),
                                                    ..Default::default()
                                                },
                                            )),
                                        },
                                    )),
                                    ..Default::default()
                                },
                            )),
                        }),
                    })
                    .await
                    .unwrap();
                seqno += 1;
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(pb::AgentClientMessage {
                            message: Some(
                                pb::agent_client_message::Message::ExecClientControlMessage(
                                    pb::ExecClientControlMessage {
                                        message: Some(
                                            pb::exec_client_control_message::Message::StreamClose(
                                                pb::ExecClientStreamClose { id: exec_id },
                                            ),
                                        ),
                                    },
                                ),
                            ),
                        }),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            }
            _ => {}
        }
    }

    let requests = provider.requests();
    let shapes = requests
        .iter()
        .map(|request| {
            (
                request.prompt.tools.len(),
                request.history.len(),
                request
                    .history
                    .iter()
                    .filter_map(|message| match &message.content {
                        ProjectedContent::ToolResult(result) => Some(result.content.len()),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(requests.len(), 5, "provider requests: {shapes:?}");
    assert!(!requests[0].prompt.tools.is_empty());
    assert!(requests[1].prompt.tools.is_empty());
    assert!(!requests[2].prompt.tools.is_empty());
    assert!(requests[3].prompt.tools.is_empty());
    assert!(!requests[4].prompt.tools.is_empty());
}

#[tokio::test]
async fn provider_tool_use_waits_for_client_result_then_calls_provider_again() {
    let (directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "ignored".into(),
        },
        ModelEvent::ToolCallStart {
            index: 0,
            call_id: "call-1".into(),
            name: "Read".into(),
        },
        ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: "{\"path\":\"/tmp/a\"}".into(),
        },
        ModelEvent::ToolCallEnd { index: 0 },
        ModelEvent::Done(FinishReason::ToolUse),
    ]);
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "ignored".into(),
        },
        ModelEvent::TextStart,
        ModelEvent::TextDelta("done".into()),
        ModelEvent::TextEnd,
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let registry = TransportRegistry::new(
        store.clone(),
        Arc::new(provider.clone()),
        PromptCompiler::new(assets),
    );
    let handle = registry.get_or_create("tool-request").await.unwrap();
    let mut output = handle.subscribe();
    handle
        .command(TransportCommand::Append {
            seqno: 0,
            message: Box::new(client_run()),
        })
        .await
        .unwrap();
    let mut seqno = 1;
    let mut saw_exec = false;
    let mut saw_typed_completion = false;
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), output.recv())
            .await
            .unwrap()
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&payload).unwrap(),
                json!({})
            );
            break;
        }
        let server = pb::AgentServerMessage::decode(payload).unwrap();
        match server.message {
            Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(kv_ack(kv.id)),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            }
            Some(pb::agent_server_message::Message::ExecServerMessage(exec)) => {
                saw_exec = true;
                let exec_id = exec.id;
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(pb::AgentClientMessage {
                            message: Some(pb::agent_client_message::Message::ExecClientMessage(
                                pb::ExecClientMessage {
                                    id: exec_id,
                                    exec_id: String::new(),
                                    message: Some(pb::exec_client_message::Message::ReadResult(
                                        pb::ReadResult {
                                            result: Some(pb::read_result::Result::Success(
                                                pb::ReadSuccess {
                                                    path: "/tmp/a".into(),
                                                    total_lines: 1,
                                                    file_size: 1,
                                                    output: Some(
                                                        pb::read_success::Output::Content(
                                                            "x".into(),
                                                        ),
                                                    ),
                                                    ..Default::default()
                                                },
                                            )),
                                        },
                                    )),
                                    ..Default::default()
                                },
                            )),
                        }),
                    })
                    .await
                    .unwrap();
                seqno += 1;
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(pb::AgentClientMessage {
                            message: Some(
                                pb::agent_client_message::Message::ExecClientControlMessage(
                                    pb::ExecClientControlMessage {
                                        message: Some(
                                            pb::exec_client_control_message::Message::StreamClose(
                                                pb::ExecClientStreamClose { id: exec_id },
                                            ),
                                        ),
                                    },
                                ),
                            ),
                        }),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            }
            Some(pb::agent_server_message::Message::InteractionUpdate(update)) => {
                if let Some(pb::interaction_update::Message::ToolCallCompleted(completed)) =
                    update.message
                {
                    let tool_call = completed.tool_call.expect("completed ToolCall");
                    assert!(tool_call.started_at_ms.unwrap_or_default() > 1);
                    assert!(tool_call.completed_at_ms.unwrap_or_default() > 1);
                    assert!(tool_call.completed_at_ms >= tool_call.started_at_ms);
                    let Some(pb::tool_call::Tool::ReadToolCall(read)) = tool_call.tool else {
                        panic!("expected completed ReadToolCall")
                    };
                    let result = read.result.expect("typed ReadToolResult");
                    assert!(matches!(
                        result.result,
                        Some(pb::read_tool_result::Result::Success(_))
                    ));
                    saw_typed_completion = true;
                }
            }
            _ => {}
        }
    }
    assert!(saw_exec);
    assert!(saw_typed_completion);
    assert_eq!(provider.requests().len(), 2);
    let database = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        directory.path().join("test.db").display()
    ))
    .await
    .unwrap();
    let provider_call_index: i64 =
        sqlx::query_scalar("SELECT provider_call_index FROM runs WHERE cursor_request_id = ?")
            .bind("tool-request")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(provider_call_index, 1);
    let messages = store
        .load_current_messages(&cursor_server::model::ConversationId::new(
            "tool-conversation",
        ))
        .await
        .unwrap();
    let result_position = messages
        .iter()
        .position(|message| matches!(message.content, MessageContent::ToolResult(_)))
        .expect("tool result persisted");
    let MessageContent::Assistant { tool_calls, .. } = &messages[result_position - 1].content
    else {
        panic!("tool result must immediately follow its assistant tool call")
    };
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].call_id, "call-1");
}

fn large_test_png() -> Vec<u8> {
    let mut large = Vec::new();
    let mut seed = 42_u32;
    image::RgbaImage::from_fn(128, 128, |_, _| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        image::Rgba(seed.to_le_bytes())
    })
    .write_to(
        &mut std::io::Cursor::new(&mut large),
        image::ImageFormat::Png,
    )
    .unwrap();
    assert!(large.len() > 32 * 1024);
    large
}

#[tokio::test]
async fn read_image_thumbnails_have_client_data_before_completion_and_reuse_repeated_reads() {
    let (_dir, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    let images = [large_test_png(), sample_test_png(65, 43, 21)];
    for (index, name) in ["home", "model", "./home"].iter().enumerate() {
        let mut events = tool_call_response(&format!("read-{index}"));
        if let ModelEvent::ToolCallArgumentsDelta { delta, .. } = &mut events[2] {
            *delta = json!({"path":format!("/tmp/{name}.png")}).to_string();
        }
        provider.push(events);
    }
    provider.push(text_events(
        "![home](/tmp/home.png)\n\n![model](/tmp/model.png)",
    ));
    let registry = TransportRegistry::new(
        store,
        Arc::new(provider.clone()),
        PromptCompiler::new(PromptAssets::embedded().unwrap()),
    );
    let handle = registry.get_or_create("tool-request").await.unwrap();
    let mut output = handle.subscribe();
    handle
        .command(TransportCommand::Append {
            seqno: 0,
            message: Box::new(client_run()),
        })
        .await
        .unwrap();
    let mut seqno = 1;
    let mut received = BTreeMap::new();
    let mut completed = 0;
    let mut text = String::new();
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(10), output.recv())
            .await
            .unwrap()
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            assert_eq!(payload.as_ref(), b"{}");
            break;
        }
        let message = match pb::AgentServerMessage::decode(payload).unwrap().message {
            Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                if let Some(pb::kv_server_message::Message::SetBlobArgs(set)) = kv.message {
                    if images.contains(&set.blob_data) {
                        assert!(received.insert(set.blob_id, set.blob_data).is_none());
                    }
                }
                kv_ack(kv.id)
            }
            Some(pb::agent_server_message::Message::ExecServerMessage(exec)) => {
                let Some(pb::exec_server_message::Message::ReadArgs(args)) = exec.message else {
                    panic!("expected Read")
                };
                let data = images[completed % 2].clone();
                let success = pb::ReadSuccess {
                    path: args.path.replace("/./", "/"),
                    file_size: data.len() as i64,
                    output: Some(pb::read_success::Output::Data(data)),
                    ..Default::default()
                };
                pb::AgentClientMessage {
                    message: Some(pb::agent_client_message::Message::ExecClientMessage(
                        pb::ExecClientMessage {
                            id: exec.id,
                            message: Some(pb::exec_client_message::Message::ReadResult(
                                pb::ReadResult {
                                    result: Some(pb::read_result::Result::Success(success)),
                                },
                            )),
                            ..Default::default()
                        },
                    )),
                }
            }
            Some(pb::agent_server_message::Message::InteractionUpdate(update)) => {
                match update.message {
                    Some(pb::interaction_update::Message::ToolCallCompleted(done)) => {
                        let Some(pb::tool_call::Tool::ReadToolCall(read)) =
                            done.tool_call.and_then(|tool| tool.tool)
                        else {
                            panic!("expected completed Read")
                        };
                        let Some(pb::read_tool_result::Result::Success(success)) =
                            read.result.and_then(|result| result.result)
                        else {
                            panic!("expected successful Read")
                        };
                        let Some(pb::read_tool_success::Output::DataBlobId(id)) = success.output
                        else {
                            panic!("expected image reference")
                        };
                        assert!(!success.exceeded_limit);
                        assert_eq!(
                            read.args.unwrap().path,
                            ["/tmp/home.png", "/tmp/model.png"][completed % 2]
                        );
                        assert!(
                            received.get(&id) == Some(&images[completed % 2]),
                            "client must receive each image before the thumbnail refers to it"
                        );
                        completed += 1;
                    }
                    Some(pb::interaction_update::Message::TextDelta(delta)) => {
                        text.push_str(&delta.text)
                    }
                    _ => {}
                }
                continue;
            }
            _ => continue,
        };
        handle
            .command(TransportCommand::Append {
                seqno,
                message: Box::new(message),
            })
            .await
            .unwrap();
        seqno += 1;
    }
    assert_eq!(completed, 3);
    assert_eq!(received.len(), 2);
    assert_eq!(text, "![home](/tmp/home.png)\n\n![model](/tmp/model.png)");
    assert_eq!(provider.requests().len(), 4);
    registry.shutdown().await;
}

async fn run_image_tool(
    name: &str,
    arguments: serde_json::Value,
    reply: pb::exec_client_message::Message,
    expected_get: Option<(&[u8], Option<&[u8]>)>,
) -> (pb::tool_call::Tool, ToolResultContent) {
    use pb::{agent_server_message::Message as Server, kv_server_message::Message as Kv};
    let (_dir, store) = fixtures::temp_store().await;
    if let Some((cached, _)) = expected_get {
        store.put_blob(cached, &[]).await.unwrap();
    }
    let provider = fake_provider::FakeProvider::default();
    let mut events = tool_call_response("image-call");
    events[1] = ModelEvent::ToolCallStart {
        index: 0,
        call_id: "image-call".into(),
        name: name.into(),
    };
    events[2] = ModelEvent::ToolCallArgumentsDelta {
        index: 0,
        delta: arguments.to_string(),
    };
    provider.push(events);
    provider.push(text_events("done"));
    let registry = TransportRegistry::new(
        store,
        Arc::new(provider.clone()),
        PromptCompiler::new(PromptAssets::embedded().unwrap()),
    );
    let handle = registry.get_or_create("tool-request").await.unwrap();
    let mut output = handle.subscribe();
    let mut request = client_run();
    if let Some(pb::agent_client_message::Message::RunRequest(run)) = &mut request.message {
        run.mcp_tools = Some(pb::McpTools {
            mcp_tools: vec![pb::McpToolDefinition {
                name: "fixture_images".into(),
                provider_identifier: "fixture".into(),
                tool_name: "images".into(),
                input_schema_json: Some(json!({"type":"object"}).to_string()),
                ..Default::default()
            }],
        });
    }
    handle
        .command(TransportCommand::Append {
            seqno: 0,
            message: Box::new(request),
        })
        .await
        .unwrap();
    let mut reply = Some(reply);
    let mut expected_get = expected_get;
    let mut completed = None;
    let mut seqno = 1;
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(10), output.recv())
            .await
            .unwrap()
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            assert_eq!(payload.as_ref(), b"{}");
            break;
        }
        let message = match pb::AgentServerMessage::decode(payload).unwrap().message {
            Some(Server::KvServerMessage(kv)) => match kv.message.unwrap() {
                Kv::SetBlobArgs(_) => kv_ack(kv.id),
                Kv::GetBlobArgs(get) => {
                    let (cached, response) = expected_get.take().expect("unexpected blob request");
                    assert_eq!(get.blob_id, BlobId::digest(cached).as_bytes().as_slice());
                    pb::AgentClientMessage {
                        message: Some(pb::agent_client_message::Message::KvClientMessage(
                            pb::KvClientMessage {
                                id: kv.id,
                                message: Some(pb::kv_client_message::Message::GetBlobResult(
                                    pb::GetBlobResult {
                                        blob_data: response.map(<[u8]>::to_vec),
                                        error: None,
                                    },
                                )),
                            },
                        )),
                    }
                }
            },
            Some(Server::ExecServerMessage(exec)) => pb::AgentClientMessage {
                message: Some(pb::agent_client_message::Message::ExecClientMessage(
                    pb::ExecClientMessage {
                        id: exec.id,
                        message: Some(reply.take().expect("unexpected extra tool call")),
                        ..Default::default()
                    },
                )),
            },
            Some(Server::InteractionUpdate(update)) => {
                if let Some(pb::interaction_update::Message::ToolCallCompleted(done)) =
                    update.message
                {
                    completed = done.tool_call.and_then(|call| call.tool);
                }
                continue;
            }
            _ => continue,
        };
        handle
            .command(TransportCommand::Append {
                seqno,
                message: Box::new(message),
            })
            .await
            .unwrap();
        seqno += 1;
    }
    registry.shutdown().await;
    assert!(reply.is_none() && expected_get.is_none());
    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    let tool_result = requests[1]
        .history
        .iter()
        .find_map(|message| match &message.content {
            ProjectedContent::ToolResult(result) => Some(result.clone()),
            _ => None,
        })
        .expect("tool result in next provider request");
    (completed.expect("tool completed"), tool_result)
}

#[tokio::test]
async fn mcp_images_preserve_valid_bytes_and_order_only_on_success() {
    use pb::mcp_tool_result_content_item::Content;
    let png = large_test_png();
    let jpeg = sample_test_jpeg(8, 16, 32);
    let image = |data: &[u8]| pb::McpToolResultContentItem {
        content: Some(Content::Image(pb::McpImageContent {
            data: data.to_vec(),
            mime_type: "image/png".into(),
        })),
    };
    let items = vec![
        image(&png),
        pb::McpToolResultContentItem {
            content: Some(Content::Text(pb::McpTextContent {
                text: "caption".into(),
                output_location: None,
            })),
        },
        image(b"not an image"),
        image(&jpeg),
    ];
    for is_error in [false, true] {
        let reply = pb::exec_client_message::Message::McpResult(pb::McpResult {
            result: Some(pb::mcp_result::Result::Success(pb::McpSuccess {
                content: items.clone(),
                is_error,
                structured_content: None,
            })),
        });
        let (tool, result) = run_image_tool("fixture_images", json!({}), reply, None).await;
        let pb::tool_call::Tool::McpToolCall(call) = tool else {
            panic!("expected MCP tool")
        };
        let Some(pb::mcp_tool_result::Result::Success(success)) =
            call.result.and_then(|result| result.result)
        else {
            panic!("expected MCP result")
        };
        assert_eq!(success.content, items);
        assert_eq!(result.is_error, is_error);
        assert!(result.content.contains("caption"));
        if is_error {
            assert!(result.image.is_none());
            assert!(result.provider_parts.is_empty());
            continue;
        }
        let reference = result.image.unwrap();
        assert_eq!(reference.blob_id, BlobId::digest(&png).to_base64());
        assert_eq!(reference.additional.len(), 1);
        assert_eq!(
            reference.additional[0].blob_id,
            BlobId::digest(&jpeg).to_base64()
        );
        assert_eq!(
            result.provider_parts,
            [
                ContentPart::Text {
                    text: result.content
                },
                ContentPart::Image {
                    mime_type: "image/png".into(),
                    data: png.clone()
                },
                ContentPart::Image {
                    mime_type: "image/jpeg".into(),
                    data: jpeg.clone()
                },
            ]
        );
    }
}

#[tokio::test]
async fn mcp_resource_keeps_large_images_but_truncates_other_binary_data() {
    use pb::read_mcp_resource_success::Content;
    let png = large_test_png();
    for data in [png.clone(), vec![0; png.len()]] {
        let reply = pb::exec_client_message::Message::ReadMcpResourceExecResult(
            pb::ReadMcpResourceExecResult {
                result: Some(pb::read_mcp_resource_exec_result::Result::Success(
                    pb::ReadMcpResourceSuccess {
                        mime_type: Some("image/png".into()),
                        content: Some(Content::Blob(data.clone())),
                        ..Default::default()
                    },
                )),
            },
        );
        let (tool, result) = run_image_tool(
            "FetchMcpResource",
            json!({"server":"fixture","uri":"mcp://fixture/item"}),
            reply,
            None,
        )
        .await;
        let pb::tool_call::Tool::ReadMcpResourceToolCall(call) = tool else {
            panic!("expected MCP resource")
        };
        let Some(pb::read_mcp_resource_exec_result::Result::Success(success)) =
            call.result.and_then(|result| result.result)
        else {
            panic!("expected resource result")
        };
        if data == png {
            assert_eq!(success.content, Some(Content::Blob(data)));
            assert!(
                matches!(result.provider_parts.as_slice(), [ContentPart::Text { .. }, ContentPart::Image { mime_type, data }] if mime_type == "image/png" && data == &png)
            );
        } else {
            assert!(
                matches!(success.content, Some(Content::Text(text)) if text.contains("truncated"))
            );
            assert!(result.image.is_none());
        }
    }
}

#[tokio::test]
async fn read_blob_only_requires_verified_client_data_even_when_cached() {
    let data = sample_test_png(22, 33, 44);
    let id = BlobId::digest(&data);
    for response in [Some(data.as_slice()), None, Some(b"wrong".as_slice())] {
        let reply = pb::exec_client_message::Message::ReadResult(pb::ReadResult {
            result: Some(pb::read_result::Result::Success(pb::ReadSuccess {
                output_blob_id: Some(id.as_bytes().to_vec()),
                ..Default::default()
            })),
        });
        let (tool, result) = run_image_tool(
            "Read",
            json!({"path":"diagram.PNG"}),
            reply,
            Some((&data, response)),
        )
        .await;
        let pb::tool_call::Tool::ReadToolCall(read) = tool else {
            panic!("expected Read")
        };
        let Some(pb::read_tool_result::Result::Success(success)) =
            read.result.and_then(|result| result.result)
        else {
            panic!("expected successful Read")
        };
        assert!(!success.is_empty);
        if response == Some(data.as_slice()) {
            assert_eq!(
                success.output,
                Some(pb::read_tool_success::Output::DataBlobId(
                    id.as_bytes().to_vec()
                ))
            );
            assert_eq!(result.image.unwrap().path, "diagram.PNG");
            assert!(
                matches!(result.provider_parts.as_slice(), [ContentPart::Text { .. }, ContentPart::Image { mime_type, data: bytes }] if mime_type == "image/png" && bytes == &data)
            );
        } else {
            assert!(result.image.is_none());
            assert!(result.content.contains("not available"));
            assert_eq!(
                success.output,
                Some(pb::read_tool_success::Output::Content(result.content))
            );
        }
    }
}

#[tokio::test]
async fn redacted_and_partial_reads_never_expose_binary_data_or_blob_ids() {
    use pb::exec_client_message::Message;
    let data = sample_test_png(11, 22, 33);
    let runtime = CursorToolRuntime::default();
    for (redacted_message, redacted, truncated, range_applied) in [
        (true, None, false, false),
        (false, Some(true), false, false),
        (false, None, true, false),
        (false, Some(false), false, true),
    ] {
        for output in [
            None,
            Some(pb::read_success::Output::Data(data.clone())),
            Some(pb::read_success::Output::Content("filtered".into())),
        ] {
            let success = pb::ReadSuccess {
                path: "diagram.png".into(),
                redacted,
                truncated,
                range_applied,
                output_blob_id: Some(BlobId::digest(&data).as_bytes().to_vec()),
                output: output.clone(),
                ..Default::default()
            };
            let read = pb::ReadResult {
                result: Some(pb::read_result::Result::Success(success)),
            };
            let event = codec::client_event(
                &pb::ExecClientMessage {
                    id: runtime
                        .reserve_exec(&call("read", "Read"), &exec_context())
                        .await
                        .unwrap(),
                    message: Some(if redacted_message {
                        Message::RedactedReadResult(read)
                    } else {
                        Message::ReadResult(read)
                    }),
                    ..Default::default()
                },
                &runtime,
            )
            .await
            .unwrap();
            let codec::ClientExecEvent::Completed(completion) = event else {
                panic!("expected completed read")
            };
            assert!(!completion.result().content.starts_with("Read image file:"));
            let Some(pb::tool_call::Tool::ReadToolCall(call)) = &completion.tool_call().tool else {
                panic!("expected Read")
            };
            let Some(pb::read_tool_result::Result::Success(success)) = call
                .result
                .as_ref()
                .and_then(|result| result.result.as_ref())
            else {
                panic!("expected successful Read")
            };
            assert_eq!(success.exceeded_limit, truncated);
            if let Some(pb::read_success::Output::Content(text)) = output {
                assert_eq!(
                    success.output,
                    Some(pb::read_tool_success::Output::Content(text))
                );
            } else {
                assert!(success.output.is_none());
            }
        }
    }
}

fn tool_call_response(call_id: &str) -> Vec<ModelEvent> {
    vec![
        ModelEvent::Start {
            model_call_id: format!("model-{call_id}"),
        },
        ModelEvent::ToolCallStart {
            index: 0,
            call_id: call_id.into(),
            name: "Read".into(),
        },
        ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: "{\"path\":\"/tmp/large.txt\"}".into(),
        },
        ModelEvent::ToolCallEnd { index: 0 },
        ModelEvent::Done(FinishReason::ToolUse),
    ]
}

fn text_events(text: &str) -> Vec<ModelEvent> {
    vec![
        ModelEvent::Start {
            model_call_id: format!("model-{text}"),
        },
        ModelEvent::TextStart,
        ModelEvent::TextDelta(text.into()),
        ModelEvent::TextEnd,
        ModelEvent::Done(FinishReason::Stop),
    ]
}

fn client_run_for_model(
    conversation_id: &str,
    run_id: &str,
    model_id: &str,
) -> pb::AgentClientMessage {
    let user = pb::UserMessage {
        text: "read it".into(),
        message_id: "user".into(),
        mode: pb::AgentMode::Agent as i32,
        ..Default::default()
    };
    pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::RunRequest(
            pb::AgentRunRequest {
                action: Some(pb::ConversationAction {
                    action: Some(pb::conversation_action::Action::UserMessageAction(
                        pb::UserMessageAction {
                            user_message: Some(user),
                            request_context: Some(pb::RequestContext::default()),
                            ..Default::default()
                        },
                    )),
                    ..Default::default()
                }),
                conversation_id: Some(conversation_id.into()),
                run_id: Some(run_id.into()),
                requested_model: Some(pb::RequestedModel {
                    model_id: model_id.into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )),
    }
}

/// A provider that reuses a tool call id across two rounds of the same run
/// must not wedge the run. `ToolDispatcher::start_batch` skips any call whose
/// id is already in `ToolBatchState::completed`, and that set is never cleared
/// for the lifetime of the run, so the skipped call produced no completion and
/// `tool_round::execute` waited forever for a result that could never arrive.
#[tokio::test]
async fn duplicate_tool_call_id_across_rounds_does_not_wedge_the_run() {
    let (_directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    for _ in 0..2 {
        provider.push(vec![
            ModelEvent::Start {
                model_call_id: "ignored".into(),
            },
            ModelEvent::ToolCallStart {
                index: 0,
                call_id: "call-1".into(),
                name: "Read".into(),
            },
            ModelEvent::ToolCallArgumentsDelta {
                index: 0,
                delta: "{\"path\":\"/tmp/a\"}".into(),
            },
            ModelEvent::ToolCallEnd { index: 0 },
            ModelEvent::Done(FinishReason::ToolUse),
        ]);
    }
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "ignored".into(),
        },
        ModelEvent::TextStart,
        ModelEvent::TextDelta("done".into()),
        ModelEvent::TextEnd,
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let registry = TransportRegistry::new(
        store.clone(),
        Arc::new(provider.clone()),
        PromptCompiler::new(assets),
    );
    let handle = registry.get_or_create("tool-request").await.unwrap();
    let mut output = handle.subscribe();
    handle
        .command(TransportCommand::Append {
            seqno: 0,
            message: Box::new(client_run()),
        })
        .await
        .unwrap();
    let mut seqno = 1;
    let mut execs = 0;
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(10), output.recv())
            .await
            .expect("run must not hang on a reused tool call id")
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            break;
        }
        let server = pb::AgentServerMessage::decode(payload).unwrap();
        match server.message {
            Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(kv_ack(kv.id)),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            }
            Some(pb::agent_server_message::Message::ExecServerMessage(exec)) => {
                execs += 1;
                let exec_id = exec.id;
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(pb::AgentClientMessage {
                            message: Some(pb::agent_client_message::Message::ExecClientMessage(
                                pb::ExecClientMessage {
                                    id: exec_id,
                                    exec_id: String::new(),
                                    message: Some(pb::exec_client_message::Message::ReadResult(
                                        pb::ReadResult {
                                            result: Some(pb::read_result::Result::Success(
                                                pb::ReadSuccess {
                                                    path: "/tmp/a".into(),
                                                    total_lines: 1,
                                                    file_size: 1,
                                                    output: Some(
                                                        pb::read_success::Output::Content(
                                                            "x".into(),
                                                        ),
                                                    ),
                                                    ..Default::default()
                                                },
                                            )),
                                        },
                                    )),
                                    ..Default::default()
                                },
                            )),
                        }),
                    })
                    .await
                    .unwrap();
                seqno += 1;
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(pb::AgentClientMessage {
                            message: Some(
                                pb::agent_client_message::Message::ExecClientControlMessage(
                                    pb::ExecClientControlMessage {
                                        message: Some(
                                            pb::exec_client_control_message::Message::StreamClose(
                                                pb::ExecClientStreamClose { id: exec_id },
                                            ),
                                        ),
                                    },
                                ),
                            ),
                        }),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            }
            _ => {}
        }
    }
    // Both rounds have to reach the client, and the run has to get far enough
    // to ask the provider a third time and finish.
    assert_eq!(execs, 2);
    assert_eq!(provider.requests().len(), 3);
}

fn client_run() -> pb::AgentClientMessage {
    let user = pb::UserMessage {
        text: "read it".into(),
        message_id: "user".into(),
        mode: pb::AgentMode::Agent as i32,
        ..Default::default()
    };
    pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::RunRequest(
            pb::AgentRunRequest {
                action: Some(pb::ConversationAction {
                    action: Some(pb::conversation_action::Action::UserMessageAction(
                        pb::UserMessageAction {
                            user_message: Some(user),
                            ..Default::default()
                        },
                    )),
                    ..Default::default()
                }),
                conversation_id: Some("tool-conversation".into()),
                run_id: Some("tool-request".into()),
                requested_model: Some(pb::RequestedModel {
                    model_id: "test-model".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )),
    }
}

fn kv_ack(id: u32) -> pb::AgentClientMessage {
    pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::KvClientMessage(
            pb::KvClientMessage {
                id,
                message: Some(pb::kv_client_message::Message::SetBlobResult(
                    pb::SetBlobResult { error: None },
                )),
            },
        )),
    }
}

fn sample_test_png(r: u8, g: u8, b: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([r, g, b, 255]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn sample_test_jpeg(r: u8, g: u8, b: u8) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(2, 2, image::Rgb([r, g, b]));
    let mut out = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut out),
        image::ImageFormat::Jpeg,
    )
    .unwrap();
    out
}

fn client_run_with_env(
    conversation_id: &str,
    run_id: &str,
    project_folder: &str,
) -> pb::AgentClientMessage {
    let user = pb::UserMessage {
        text: "generate an image".into(),
        message_id: "user-img".into(),
        mode: pb::AgentMode::Agent as i32,
        ..Default::default()
    };
    pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::RunRequest(
            pb::AgentRunRequest {
                action: Some(pb::ConversationAction {
                    action: Some(pb::conversation_action::Action::UserMessageAction(
                        pb::UserMessageAction {
                            user_message: Some(user),
                            request_context: Some(pb::RequestContext {
                                env: Some(pb::RequestContextEnv {
                                    project_folder: project_folder.into(),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                    )),
                    ..Default::default()
                }),
                conversation_id: Some(conversation_id.into()),
                run_id: Some(run_id.into()),
                requested_model: Some(pb::RequestedModel {
                    model_id: "test-model".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )),
    }
}

#[tokio::test]
async fn generate_image_with_reference_images_reads_edits_writes_and_returns_saved_path() {
    use axum::{body::Bytes, routing::post, Router};
    use base64::{engine::general_purpose::STANDARD, Engine};
    use cursor_server::store::{ImageGenerationMode, ImageGenerationSettings};
    use tokio::{net::TcpListener, sync::Mutex};

    let (_directory, store) = fixtures::temp_store().await;
    let ref1_bytes = sample_test_png(12, 34, 56);
    let ref2_bytes = sample_test_jpeg(78, 90, 123);
    let generated_png = sample_test_png(36, 70, 167);
    let encoded_generated = STANDARD.encode(&generated_png);
    let edit_bodies = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));

    let app = Router::new().route(
        "/v1/images/edits",
        post({
            let edit_bodies = edit_bodies.clone();
            let encoded_generated = encoded_generated.clone();
            move |body: Bytes| {
                let edit_bodies = edit_bodies.clone();
                let encoded_generated = encoded_generated.clone();
                async move {
                    edit_bodies.lock().await.push(body.to_vec());
                    json!({"data": [{"b64_json": encoded_generated}]}).to_string()
                }
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mock_server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    store
        .set_image_generation_settings(ImageGenerationSettings {
            enabled: true,
            mode: ImageGenerationMode::Independent,
            connection_model_hash: String::new(),
            base_url: format!("http://{addr}"),
            use_full_url: false,
            image_model: "gpt-image-edit-test".into(),
            api_key: "sk-test-image".into(),
        })
        .await
        .unwrap();

    let project_folder = r"C:\Users\demo\.cursor\projects\app";
    let expected_write_path = r"C:\Users\demo\.cursor\projects\app\assets\badge.png";
    let reported_saved_path = r"C:\Users\demo\.cursor\projects\app\assets\badge-2.png";
    let tool_args = json!({
        "description": "combine both badges into a flat blue avatar",
        "filename": "badge.png",
        "reference_image_paths": ["ref1.png", r"C:\tmp\ref2.jpg"],
        "aspect_ratio": "1:1"
    })
    .to_string();

    let provider = fake_provider::FakeProvider::default();
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "img-model-1".into(),
        },
        ModelEvent::ToolCallStart {
            index: 0,
            call_id: "img-call-1".into(),
            name: "GenerateImage".into(),
        },
        ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: tool_args,
        },
        ModelEvent::ToolCallEnd { index: 0 },
        ModelEvent::Done(FinishReason::ToolUse),
    ]);
    provider.push(text_events("all done"));

    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let registry = TransportRegistry::new(
        store,
        Arc::new(provider.clone()),
        PromptCompiler::new(assets),
    );
    let handle = registry.get_or_create("generate-image-e2e").await.unwrap();
    let mut output = handle.subscribe();
    handle
        .command(TransportCommand::Append {
            seqno: 0,
            message: Box::new(client_run_with_env(
                "generate-image-conv",
                "generate-image-e2e",
                project_folder,
            )),
        })
        .await
        .unwrap();

    let mut seqno = 1;
    let mut read_paths = Vec::new();
    let mut saw_write = false;
    let mut completed_success: Option<pb::GenerateImageSuccess> = None;
    let mut assistant_text = String::new();

    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(10), output.recv())
            .await
            .unwrap()
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&payload).unwrap(),
                json!({})
            );
            break;
        }
        let server = pb::AgentServerMessage::decode(payload).unwrap();
        match server.message {
            Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(kv_ack(kv.id)),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            }
            Some(pb::agent_server_message::Message::InteractionQuery(query)) => {
                assert!(matches!(
                    query.query,
                    Some(pb::interaction_query::Query::GenerateImageRequestQuery(_))
                ));
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(pb::AgentClientMessage {
                            message: Some(
                                pb::agent_client_message::Message::InteractionResponse(
                                    pb::InteractionResponse {
                                        id: query.id,
                                        result: Some(
                                            pb::interaction_response::Result::GenerateImageRequestResponse(
                                                pb::GenerateImageRequestResponse {
                                                    result: Some(
                                                        pb::generate_image_request_response::Result::Approved(
                                                            pb::generate_image_request_response::Approved {
                                                                description: String::new(),
                                                            },
                                                        ),
                                                    ),
                                                },
                                            ),
                                        ),
                                    },
                                ),
                            ),
                        }),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            }
            Some(pb::agent_server_message::Message::ExecServerMessage(exec)) => {
                match exec.message {
                    Some(pb::exec_server_message::Message::ReadArgs(read)) => {
                        read_paths.push(read.path.clone());
                        let bytes = if read.path == "ref1.png" {
                            ref1_bytes.clone()
                        } else {
                            ref2_bytes.clone()
                        };
                        handle
                            .command(TransportCommand::Append {
                                seqno,
                                message: Box::new(pb::AgentClientMessage {
                                    message: Some(
                                        pb::agent_client_message::Message::ExecClientMessage(
                                            pb::ExecClientMessage {
                                                id: exec.id,
                                                exec_id: String::new(),
                                                message: Some(
                                                    pb::exec_client_message::Message::ReadResult(
                                                        pb::ReadResult {
                                                            result: Some(
                                                                pb::read_result::Result::Success(
                                                                    pb::ReadSuccess {
                                                                        path: read.path,
                                                                        file_size: bytes.len()
                                                                            as i64,
                                                                        output: Some(
                                                                            pb::read_success::Output::Data(
                                                                                bytes,
                                                                            ),
                                                                        ),
                                                                        ..Default::default()
                                                                    },
                                                                ),
                                                            ),
                                                        },
                                                    ),
                                                ),
                                                ..Default::default()
                                            },
                                        ),
                                    ),
                                }),
                            })
                            .await
                            .unwrap();
                        seqno += 1;
                    }
                    Some(pb::exec_server_message::Message::WriteArgs(write)) => {
                        saw_write = true;
                        assert_eq!(write.path, expected_write_path);
                        assert_eq!(write.tool_call_id, "");
                        assert_eq!(
                            write.part_of_another_tool_call,
                            pb::WriteStepOf::GenerateImage as i32
                        );
                        assert_eq!(write.file_bytes, generated_png);
                        handle
                            .command(TransportCommand::Append {
                                seqno,
                                message: Box::new(pb::AgentClientMessage {
                                    message: Some(
                                        pb::agent_client_message::Message::ExecClientMessage(
                                            pb::ExecClientMessage {
                                                id: exec.id,
                                                exec_id: String::new(),
                                                message: Some(
                                                    pb::exec_client_message::Message::WriteResult(
                                                        pb::WriteResult {
                                                            result: Some(
                                                                pb::write_result::Result::Success(
                                                                    pb::WriteSuccess {
                                                                        path: reported_saved_path
                                                                            .into(),
                                                                        file_size: generated_png
                                                                            .len()
                                                                            as i32,
                                                                        ..Default::default()
                                                                    },
                                                                ),
                                                            ),
                                                        },
                                                    ),
                                                ),
                                                ..Default::default()
                                            },
                                        ),
                                    ),
                                }),
                            })
                            .await
                            .unwrap();
                        seqno += 1;
                    }
                    other => panic!("unexpected ExecServerMessage: {other:?}"),
                }
            }
            Some(pb::agent_server_message::Message::InteractionUpdate(update)) => {
                if let Some(pb::interaction_update::Message::TextDelta(delta)) = &update.message {
                    assistant_text.push_str(&delta.text);
                }
                if let Some(pb::interaction_update::Message::ToolCallCompleted(completed)) =
                    update.message
                {
                    let Some(pb::tool_call::Tool::GenerateImageToolCall(tool)) =
                        completed.tool_call.and_then(|call| call.tool)
                    else {
                        panic!("expected GenerateImageToolCall")
                    };
                    let Some(pb::generate_image_result::Result::Success(success)) =
                        tool.result.and_then(|result| result.result)
                    else {
                        panic!("expected GenerateImageSuccess")
                    };
                    completed_success = Some(success);
                }
            }
            _ => {}
        }
    }

    assert_eq!(read_paths, vec!["ref1.png", r"C:\tmp\ref2.jpg"]);
    assert!(saw_write);
    let success = completed_success.expect("expected GenerateImageSuccess completion");
    assert_eq!(success.file_path, reported_saved_path);
    assert_eq!(
        assistant_text,
        "all done\n\n![Generated image](<C:/Users/demo/.cursor/projects/app/assets/badge-2.png>)"
    );
    assert_eq!(
        success.image_data,
        format!("data:image/png;base64,{encoded_generated}")
    );

    let bodies = edit_bodies.lock().await;
    assert_eq!(bodies.len(), 1);
    let body_text = String::from_utf8_lossy(&bodies[0]);
    assert!(body_text.contains("name=\"image[]\"; filename=\"ref1.png\""));
    assert!(body_text.contains("name=\"image[]\"; filename=\"ref2.jpg\""));
    assert!(bodies[0]
        .windows(ref1_bytes.len())
        .any(|window| window == ref1_bytes));
    assert!(bodies[0]
        .windows(ref2_bytes.len())
        .any(|window| window == ref2_bytes));

    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    let tool_result = requests[1]
        .history
        .iter()
        .find_map(|message| match &message.content {
            ProjectedContent::ToolResult(result) => Some(result),
            _ => None,
        })
        .expect("expected GenerateImage tool result in second provider request");
    assert!(!tool_result.is_error);
    assert!(tool_result.content.contains(&format!(
        "Successfully generated image at: {reported_saved_path}"
    )));
    assert_eq!(
        tool_result.image.as_ref().map(|item| item.path.as_str()),
        Some(reported_saved_path)
    );

    registry.shutdown().await;
    mock_server.abort();
}

#[tokio::test]
async fn generate_image_reference_read_failure_returns_native_generate_image_error() {
    use cursor_server::store::{ImageGenerationMode, ImageGenerationSettings};

    let (_directory, store) = fixtures::temp_store().await;
    store
        .set_image_generation_settings(ImageGenerationSettings {
            enabled: true,
            mode: ImageGenerationMode::Independent,
            connection_model_hash: String::new(),
            base_url: "http://127.0.0.1:9".into(),
            use_full_url: false,
            image_model: "gpt-image-edit-test".into(),
            api_key: "sk-test".into(),
        })
        .await
        .unwrap();

    let tool_args = json!({
        "description": "edit missing image",
        "reference_image_paths": ["missing.png"]
    })
    .to_string();

    let provider = fake_provider::FakeProvider::default();
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "img-err-1".into(),
        },
        ModelEvent::ToolCallStart {
            index: 0,
            call_id: "img-err-call".into(),
            name: "GenerateImage".into(),
        },
        ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: tool_args,
        },
        ModelEvent::ToolCallEnd { index: 0 },
        ModelEvent::Done(FinishReason::ToolUse),
    ]);
    provider.push(text_events("handled error"));

    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let registry = TransportRegistry::new(
        store,
        Arc::new(provider.clone()),
        PromptCompiler::new(assets),
    );
    let handle = registry.get_or_create("generate-image-err").await.unwrap();
    let mut output = handle.subscribe();
    handle
        .command(TransportCommand::Append {
            seqno: 0,
            message: Box::new(client_run_with_env(
                "generate-image-err-conv",
                "generate-image-err",
                "/tmp/project",
            )),
        })
        .await
        .unwrap();

    let mut seqno = 1;
    let mut saw_write = false;
    let mut completed_error: Option<String> = None;

    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(10), output.recv())
            .await
            .unwrap()
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            break;
        }
        let server = pb::AgentServerMessage::decode(payload).unwrap();
        match server.message {
            Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(kv_ack(kv.id)),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            }
            Some(pb::agent_server_message::Message::InteractionQuery(query)) => {
                handle
                    .command(TransportCommand::Append {
                        seqno,
                        message: Box::new(pb::AgentClientMessage {
                            message: Some(
                                pb::agent_client_message::Message::InteractionResponse(
                                    pb::InteractionResponse {
                                        id: query.id,
                                        result: Some(
                                            pb::interaction_response::Result::GenerateImageRequestResponse(
                                                pb::GenerateImageRequestResponse {
                                                    result: Some(
                                                        pb::generate_image_request_response::Result::Approved(
                                                            pb::generate_image_request_response::Approved {
                                                                description: String::new(),
                                                            },
                                                        ),
                                                    ),
                                                },
                                            ),
                                        ),
                                    },
                                ),
                            ),
                        }),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            }
            Some(pb::agent_server_message::Message::ExecServerMessage(exec)) => {
                match exec.message {
                    Some(pb::exec_server_message::Message::ReadArgs(read)) => {
                        handle
                            .command(TransportCommand::Append {
                                seqno,
                                message: Box::new(pb::AgentClientMessage {
                                    message: Some(
                                        pb::agent_client_message::Message::ExecClientMessage(
                                            pb::ExecClientMessage {
                                                id: exec.id,
                                                exec_id: String::new(),
                                                message: Some(
                                                    pb::exec_client_message::Message::ReadResult(
                                                        pb::ReadResult {
                                                            result: Some(
                                                                pb::read_result::Result::FileNotFound(
                                                                    pb::ReadFileNotFound {
                                                                        path: read.path,
                                                                    },
                                                                ),
                                                            ),
                                                        },
                                                    ),
                                                ),
                                                ..Default::default()
                                            },
                                        ),
                                    ),
                                }),
                            })
                            .await
                            .unwrap();
                        seqno += 1;
                    }
                    Some(pb::exec_server_message::Message::WriteArgs(_)) => {
                        saw_write = true;
                    }
                    other => panic!("unexpected ExecServerMessage: {other:?}"),
                }
            }
            Some(pb::agent_server_message::Message::InteractionUpdate(update)) => {
                if let Some(pb::interaction_update::Message::ToolCallCompleted(completed)) =
                    update.message
                {
                    let Some(pb::tool_call::Tool::GenerateImageToolCall(tool)) =
                        completed.tool_call.and_then(|call| call.tool)
                    else {
                        panic!("expected native GenerateImageToolCall error, not compat MCP error")
                    };
                    let Some(pb::generate_image_result::Result::Error(error)) =
                        tool.result.and_then(|result| result.result)
                    else {
                        panic!("expected GenerateImageError")
                    };
                    completed_error = Some(error.error);
                }
            }
            _ => {}
        }
    }

    assert!(!saw_write);
    assert_eq!(
        completed_error.as_deref(),
        Some("Could not find missing.png. No image was generated.")
    );
    registry.shutdown().await;
}
