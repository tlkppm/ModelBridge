use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::Utc;
use cursor_server::cursor::{prompting::Mode, protocol::proto::agent::v1 as pb};
use prost::Message;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::{
    inference::{
        agent_tool_to_json, core_message_redacted_json, core_message_role_name, core_message_text,
        decode_stream_request, provider_tool_to_json, InferenceStreamRequest,
        RunInferenceClientMessage, PURPOSE_CONTEXT_SUMMARIZATION, PURPOSE_UNSPECIFIED, ROLE_SYSTEM,
        ROLE_USER,
    },
    normalize::{
        ensure_trailing_newline, extract_xml_tags, normalize_line_endings,
        normalize_runtime_template, normalize_system_prompt, redact_message_json,
        DebugConfigSnapshot, RuntimeNormalization, SystemNormalization,
    },
};

const MAX_BLOBS: usize = 32_768;
const MAX_INVOCATION_BASES: usize = 256;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DecodedRootMessage {
    pub index: usize,
    pub blob_id_hex: String,
    pub role: String,
    pub id: String,
    pub text_len: usize,
    pub payload: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExtractedCapture {
    pub request_id: String,
    pub conversation_id: Option<String>,
    pub source: String,
    pub captured_at: String,
    pub mode: String,
    pub mode_inferred: bool,
    pub agent_mode_raw: Option<i32>,
    pub subagent_type_name: Option<String>,
    pub action_kind: Option<String>,
    pub model_id: Option<String>,
    pub display_name: Option<String>,
    pub harness: Option<String>,
    pub system_raw: String,
    pub system_norm: SystemNormalization,
    pub system_sha256: String,
    pub request_context_raw: Option<String>,
    pub request_context_xml_tags: Vec<String>,
    pub runtime_raw: Option<String>,
    pub runtime_norm: Option<RuntimeNormalization>,
    pub runtime_sha256: Option<String>,
    pub root_messages: Vec<DecodedRootMessage>,
    pub missing_blob_ids: Vec<String>,
    pub allowed_tool_names: Vec<String>,
    pub observed_exec_tools: Vec<String>,
    pub pending_tool_contracts: Value,
    pub tools_full: Vec<Value>,
    pub provider_defined_tools: Vec<Value>,
    pub accepted_unadvertised_tool_names: Vec<String>,
    pub context_usage: Option<Value>,
    pub fingerprint: String,
}

#[derive(Default)]
struct SessionState {
    request_id: String,
    conversation_id: Option<String>,
    model_id: Option<String>,
    display_name: Option<String>,
    agent_mode_raw: Option<i32>,
    inference_mode_name: Option<String>,
    is_inference: bool,
    subagent_type_name: Option<String>,
    action_kind: Option<String>,
    user_text: Option<String>,
    debug_config: Option<DebugConfigSnapshot>,
    harness: Option<String>,
    root_message_refs: Vec<Vec<u8>>,
    snapshot_blob_id: Option<Vec<u8>>,
    context_usage_tree: Option<Value>,
    token_summary: Option<Value>,
    allowed_tool_names: BTreeSet<String>,
    observed_exec_tools: BTreeSet<String>,
    pending_tool_contracts: Map<String, Value>,
    last_fingerprint: Option<String>,
    capture_id: Option<String>,
}

pub struct CaptureEngine {
    source: String,
    blobs: HashMap<Vec<u8>, Vec<u8>>,
    sessions: HashMap<String, SessionState>,
    invocation_bases: HashMap<String, InferenceStreamRequest>,
}

impl CaptureEngine {
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            blobs: HashMap::new(),
            sessions: HashMap::new(),
            invocation_bases: HashMap::new(),
        }
    }

    pub fn mark_inference_session(&mut self, request_id: &str) {
        if request_id.is_empty() {
            return;
        }
        let session = self.session_mut(request_id);
        session.is_inference = true;
    }

    pub fn is_inference_session(&self, request_id: &str) -> bool {
        self.sessions
            .get(request_id)
            .is_some_and(|session| session.is_inference)
    }

    pub fn on_inference_client_message(
        &mut self,
        request_id: &str,
        msg: &RunInferenceClientMessage,
    ) -> Option<(String, ExtractedCapture)> {
        self.mark_inference_session(request_id);

        if let Some(run_req) = &msg.run_request {
            let session = self.session_mut(request_id);
            session.harness = Some("local_loop_run_inference".into());
            if !run_req.conversation_id.is_empty() {
                session.conversation_id = Some(run_req.conversation_id.clone());
            }
            if let Some(model) = &run_req.requested_model {
                if !model.model_id.is_empty() {
                    session.model_id = Some(model.model_id.clone());
                }
            }
            if let Some(mode) = run_req
                .turn_agent_mode
                .as_deref()
                .or(run_req.agent_mode.as_deref())
                .filter(|m| !m.trim().is_empty())
            {
                session.inference_mode_name = Some(mode.trim().to_string());
            }
            if let Some(sub) = &run_req.subagent_type_name {
                if !sub.trim().is_empty() {
                    session.subagent_type_name = Some(sub.trim().to_string());
                }
            }
            if run_req.is_summarize_action == Some(true) {
                session.action_kind = Some("summarize".into());
            }
        }

        if let Some(log) = &msg.run_request_log {
            if let Ok(agent_req) = pb::AgentRunRequest::decode(log.agent_run_request.as_slice()) {
                let wrapped = pb::AgentClientMessage {
                    message: Some(pb::agent_client_message::Message::RunRequest(agent_req)),
                };
                let _ = self.on_client_message(request_id, &wrapped);
            }
        }

        if let Some(seed) = &msg.delta_base_seed {
            if let Ok(Some(req)) =
                decode_stream_request(seed.request.as_ref(), seed.compressed_request.as_ref())
            {
                self.remember_invocation_base(&seed.invocation_id, req);
            }
        }

        let inv = msg.invoke_model.as_ref()?;
        if inv.purpose != PURPOSE_UNSPECIFIED && inv.purpose != PURPOSE_CONTEXT_SUMMARIZATION {
            return None;
        }
        let mut stream_req =
            match decode_stream_request(inv.request.as_ref(), inv.compressed_request.as_ref()) {
                Ok(Some(req)) => req,
                Ok(None) => return None,
                Err(error) => {
                    eprintln!("[WARN] 解码 RunInferenceInvokeModel 载荷失败: {error}");
                    return None;
                }
            };

        if let Some(delta) = &inv.delta_base {
            if let Some(base) = self.invocation_bases.get(&delta.invocation_id).cloned() {
                let prefix_len = (delta.message_count as usize).min(base.messages.len());
                let mut combined = base.messages[..prefix_len].to_vec();
                combined.extend(stream_req.messages);
                stream_req.messages = combined;
                if delta.reuse_tools && stream_req.tools.is_empty() {
                    stream_req.tools = base.tools;
                    if stream_req.provider_defined_tools.is_empty() {
                        stream_req.provider_defined_tools = base.provider_defined_tools;
                    }
                    if stream_req.accepted_unadvertised_tool_names.is_empty() {
                        stream_req.accepted_unadvertised_tool_names =
                            base.accepted_unadvertised_tool_names;
                    }
                }
            }
        }

        if !inv.invocation_id.is_empty() {
            self.remember_invocation_base(&inv.invocation_id, stream_req.clone());
        }

        self.extract_from_inference_request(request_id, &stream_req, inv.purpose)
    }

    pub fn on_inference_stream_request(
        &mut self,
        request_id: &str,
        req: &InferenceStreamRequest,
    ) -> Option<(String, ExtractedCapture)> {
        self.mark_inference_session(request_id);
        self.extract_from_inference_request(request_id, req, PURPOSE_UNSPECIFIED)
    }

    fn remember_invocation_base(&mut self, invocation_id: &str, req: InferenceStreamRequest) {
        if invocation_id.is_empty() {
            return;
        }
        if self.invocation_bases.len() >= MAX_INVOCATION_BASES
            && !self.invocation_bases.contains_key(invocation_id)
        {
            self.invocation_bases.clear();
        }
        self.invocation_bases.insert(invocation_id.to_string(), req);
    }

    fn extract_from_inference_request(
        &mut self,
        request_id: &str,
        req: &InferenceStreamRequest,
        purpose: i32,
    ) -> Option<(String, ExtractedCapture)> {
        {
            let session = self.session_mut(request_id);
            if session.harness.is_none() {
                session.harness = Some("local_loop_run_inference".into());
            }
            if let Some(conv) = &req.conversation_id {
                if !conv.is_empty() {
                    session.conversation_id = Some(conv.clone());
                }
            }
            if let Some(rm) = &req.requested_model {
                if !rm.model_id.is_empty() {
                    session.model_id = Some(rm.model_id.clone());
                }
            }
            if let Some(mid) = &req.model_id {
                if !mid.is_empty() && session.model_id.is_none() {
                    session.model_id = Some(mid.clone());
                }
            }
        }

        let mut system_texts = Vec::new();
        let mut request_context_raw: Option<String> = None;
        let mut runtime_candidates = Vec::new();
        let mut root_messages = Vec::new();

        for (index, msg) in req.messages.iter().enumerate() {
            let role_str = core_message_role_name(msg.role).to_string();
            let text = core_message_text(msg);
            let payload = core_message_redacted_json(msg);
            let hash_hex = hex::encode(sha256_bytes(text.as_bytes()));

            if msg.role == ROLE_SYSTEM && !text.trim().is_empty() {
                system_texts.push(text.clone());
            } else if msg.role == ROLE_USER && !text.trim().is_empty() {
                let looks_like_ctx = (text.contains("<user_info>")
                    || text.contains("<git_status>")
                    || text.contains("<rules>")
                    || text.contains("<agent_skills>")
                    || text.contains("<mcp_meta_tools>"))
                    && !text.contains("<user_query>");
                if looks_like_ctx {
                    if request_context_raw.is_none() {
                        request_context_raw = Some(text.clone());
                    }
                } else {
                    runtime_candidates.push(text.clone());
                }
            }

            if index < 16 || msg.role == ROLE_SYSTEM {
                root_messages.push(DecodedRootMessage {
                    index,
                    blob_id_hex: hash_hex,
                    role: role_str,
                    id: msg
                        .cursor_feature_type
                        .clone()
                        .or_else(|| msg.cursor_inference_reason.clone())
                        .unwrap_or_else(|| format!("msg-{index}")),
                    text_len: text.len(),
                    payload,
                });
            }
        }

        if system_texts.is_empty() {
            return None;
        }

        let system_raw =
            ensure_trailing_newline(&normalize_line_endings(&system_texts.join("\n\n")));
        let runtime_raw = runtime_candidates
            .iter()
            .find(|text| {
                text.contains("<user_query>")
                    || text.contains("<timestamp>")
                    || text.contains("<system_reminder>")
            })
            .or_else(|| runtime_candidates.first())
            .map(|text| ensure_trailing_newline(&normalize_line_endings(text)));
        let request_context_raw =
            request_context_raw.map(|text| ensure_trailing_newline(&normalize_line_endings(&text)));
        let request_context_xml_tags = request_context_raw
            .as_deref()
            .map(extract_xml_tags)
            .unwrap_or_default();

        let tools_full: Vec<Value> = req.tools.iter().map(agent_tool_to_json).collect();
        let provider_defined_tools: Vec<Value> = req
            .provider_defined_tools
            .iter()
            .map(provider_tool_to_json)
            .collect();
        let mut allowed_set = BTreeSet::new();
        for tool in &req.tools {
            if !tool.name.is_empty() {
                allowed_set.insert(tool.name.clone());
            }
        }
        let allowed_tool_names: Vec<String> = allowed_set.into_iter().collect();

        let session = self.sessions.get(request_id)?;
        let (mode, mode_inferred) = if purpose == PURPOSE_CONTEXT_SUMMARIZATION {
            (Mode::Compaction, false)
        } else if let Some(explicit) = session
            .inference_mode_name
            .as_deref()
            .and_then(parse_mode_label)
        {
            if session
                .subagent_type_name
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            {
                (Mode::Subagent, false)
            } else {
                (explicit, false)
            }
        } else {
            classify_mode(
                session.agent_mode_raw,
                session.subagent_type_name.as_deref(),
                session.action_kind.as_deref(),
                session.user_text.as_deref(),
                &system_raw,
                runtime_raw.as_deref(),
            )
        };

        let system_norm = normalize_system_prompt(&system_raw);
        let runtime_norm = runtime_raw
            .as_deref()
            .map(|raw| normalize_runtime_template(raw, session.debug_config.as_ref()));
        let system_sha256 = hex::encode(sha256_bytes(system_raw.as_bytes()));
        let runtime_sha256 = runtime_raw
            .as_deref()
            .map(|raw| hex::encode(sha256_bytes(raw.as_bytes())));
        let mode_label = mode_name(mode);

        let fingerprint_source = serde_json::json!({
            "mode": mode_label,
            "model_id": session.model_id,
            "system_sha256": system_sha256,
            "runtime_sha256": runtime_sha256,
            "request_context_len": request_context_raw.as_ref().map_or(0, String::len),
            "allowed_tool_names": allowed_tool_names,
            "tools_full_count": tools_full.len(),
        });
        let fingerprint = hex::encode(sha256_bytes(fingerprint_source.to_string().as_bytes()));

        let session = self.sessions.get_mut(request_id)?;
        if session.last_fingerprint.as_deref() == Some(fingerprint.as_str()) {
            return None;
        }
        session.last_fingerprint = Some(fingerprint.clone());

        let captured_at = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let capture_id = session.capture_id.clone().unwrap_or_else(|| {
            let ts = Utc::now().format("%Y%m%d_%H%M%S");
            let model_slug = sanitize_slug(
                session
                    .model_id
                    .as_deref()
                    .or(session.display_name.as_deref())
                    .unwrap_or("unknown"),
            );
            let short_req = sanitize_slug(request_id);
            let short_req = &short_req[..short_req.len().min(8)];
            format!("{ts}_{mode_label}_{model_slug}_{short_req}")
        });
        session.capture_id = Some(capture_id.clone());

        let extracted = ExtractedCapture {
            request_id: request_id.to_string(),
            conversation_id: session.conversation_id.clone(),
            source: self.source.clone(),
            captured_at,
            mode: mode_label.to_string(),
            mode_inferred,
            agent_mode_raw: session.agent_mode_raw,
            subagent_type_name: session.subagent_type_name.clone(),
            action_kind: session.action_kind.clone(),
            model_id: session.model_id.clone(),
            display_name: session.display_name.clone(),
            harness: session.harness.clone(),
            system_raw,
            system_norm,
            system_sha256,
            request_context_raw,
            request_context_xml_tags,
            runtime_raw,
            runtime_norm,
            runtime_sha256,
            root_messages,
            missing_blob_ids: Vec::new(),
            allowed_tool_names,
            observed_exec_tools: session.observed_exec_tools.iter().cloned().collect(),
            pending_tool_contracts: Value::Object(session.pending_tool_contracts.clone()),
            tools_full,
            provider_defined_tools,
            accepted_unadvertised_tool_names: req.accepted_unadvertised_tool_names.clone(),
            context_usage: None,
            fingerprint,
        };

        Some((capture_id, extracted))
    }

    pub fn insert_blob(&mut self, blob_id: Vec<u8>, data: Vec<u8>) {
        if self.blobs.len() >= MAX_BLOBS && !self.blobs.contains_key(&blob_id) {
            return;
        }
        let digest = sha256_bytes(&data);
        if !blob_id.is_empty() {
            self.blobs.insert(blob_id, data.clone());
        }
        self.blobs.entry(digest).or_insert(data);
    }

    pub fn on_run_sse_request(&mut self, request_id: &str) {
        if request_id.is_empty() {
            return;
        }
        let session = self.session_mut(request_id);
        if session.request_id.is_empty() {
            session.request_id = request_id.to_string();
        }
    }

    pub fn on_client_message(
        &mut self,
        request_id: &str,
        message: &pb::AgentClientMessage,
    ) -> Option<(String, ExtractedCapture)> {
        let inner = message.message.as_ref()?;
        match inner {
            pb::agent_client_message::Message::RunRequest(req) => {
                for blob in &req.pre_fetched_blobs {
                    self.insert_blob(blob.id.clone(), blob.value.clone());
                }
                let state_root_refs = req
                    .conversation_state
                    .as_ref()
                    .map(|state| state.root_prompt_messages_json.clone())
                    .unwrap_or_default();
                let state_mode = req.conversation_state.as_ref().and_then(|state| state.mode);
                let state_pending = req
                    .conversation_state
                    .as_ref()
                    .map(|state| state.pending_tool_calls.clone())
                    .unwrap_or_default();
                let state_tokens = req
                    .conversation_state
                    .as_ref()
                    .and_then(|state| state.token_details.clone());

                let session = self.session_mut(request_id);
                if let Some(conv_id) = &req.conversation_id {
                    if !conv_id.is_empty() {
                        session.conversation_id = Some(conv_id.clone());
                    }
                }
                if let Some(requested) = &req.requested_model {
                    if !requested.model_id.is_empty() {
                        session.model_id = Some(requested.model_id.clone());
                    }
                }
                if let Some(details) = &req.model_details {
                    if !details.model_id.is_empty() && session.model_id.is_none() {
                        session.model_id = Some(details.model_id.clone());
                    }
                    if !details.display_name.is_empty() {
                        session.display_name = Some(details.display_name.clone());
                    }
                }
                if let Some(subagent) = &req.subagent_type_name {
                    if !subagent.is_empty() {
                        session.subagent_type_name = Some(subagent.clone());
                    }
                }
                if let Some(harness) = &req.harness {
                    if !harness.is_empty() {
                        session.harness = Some(harness.clone());
                    }
                }
                if let Some(mode) = state_mode {
                    if mode != 0 && session.agent_mode_raw.is_none() {
                        session.agent_mode_raw = Some(mode);
                    }
                }
                if let Some(action) = &req.action {
                    apply_action_to_session(session, action);
                }
                if !state_root_refs.is_empty() && session.root_message_refs.is_empty() {
                    session.root_message_refs = state_root_refs;
                }
                ingest_pending_tool_calls(session, &state_pending);
                if let Some(tokens) = state_tokens {
                    ingest_token_details(session, &tokens);
                }
            }
            pb::agent_client_message::Message::ConversationAction(action) => {
                let session = self.session_mut(request_id);
                apply_action_to_session(session, action);
            }
            pb::agent_client_message::Message::KvClientMessage(kv) => {
                if let Some(pb::kv_client_message::Message::GetBlobResult(result)) = &kv.message {
                    if let Some(data) = &result.blob_data {
                        if !data.is_empty() {
                            self.insert_blob(Vec::new(), data.clone());
                        }
                    }
                }
            }
            _ => {}
        }
        self.try_extract(request_id)
    }

    pub fn on_server_message(
        &mut self,
        request_id: &str,
        message: &pb::AgentServerMessage,
    ) -> Option<(String, ExtractedCapture)> {
        let inner = message.message.as_ref()?;
        match inner {
            pb::agent_server_message::Message::KvServerMessage(kv) => {
                if let Some(pb::kv_server_message::Message::SetBlobArgs(args)) = &kv.message {
                    self.insert_blob(args.blob_id.clone(), args.blob_data.clone());
                }
            }
            pb::agent_server_message::Message::ConversationCheckpointUpdate(state) => {
                let session = self.session_mut(request_id);
                if let Some(mode) = state.mode {
                    if mode != 0 {
                        session.agent_mode_raw = Some(mode);
                    }
                }
                if !state.root_prompt_messages_json.is_empty() {
                    session.root_message_refs = state.root_prompt_messages_json.clone();
                }
                ingest_pending_tool_calls(session, &state.pending_tool_calls);
                if let Some(tokens) = &state.token_details {
                    ingest_token_details(session, tokens);
                }
            }
            pb::agent_server_message::Message::ExecServerMessage(exec) => {
                if let Some(kind) = exec.message.as_ref().map(enum_variant_name) {
                    let session = self.session_mut(request_id);
                    session.observed_exec_tools.insert(kind);
                }
            }
            _ => {}
        }
        self.try_extract(request_id)
    }

    pub fn try_extract(&mut self, request_id: &str) -> Option<(String, ExtractedCapture)> {
        let session = self.sessions.get(request_id)?;
        let mut root_refs = session.root_message_refs.clone();
        let mut snapshot_tree = session.context_usage_tree.clone();

        if let Some(snapshot_id) = &session.snapshot_blob_id {
            if let Some(raw_snapshot) = self.blobs.get(snapshot_id) {
                if let Ok(snapshot) =
                    pb::PromptContextUsageSnapshot::decode(raw_snapshot.as_slice())
                {
                    if root_refs.is_empty() && !snapshot.root_prompt_messages_json.is_empty() {
                        root_refs = snapshot.root_prompt_messages_json;
                    }
                    if snapshot_tree.is_none() {
                        if let Some(tree) = snapshot.prompt_context_usage_tree {
                            snapshot_tree = Some(prompt_context_tree_to_json(&tree));
                        }
                    }
                }
            }
        }

        if root_refs.is_empty() {
            return None;
        }

        let mut root_messages = Vec::new();
        let mut missing_blob_ids = Vec::new();
        let mut system_texts = Vec::new();
        let mut request_context_raw: Option<String> = None;
        let mut runtime_candidates: Vec<String> = Vec::new();

        for (index, item) in root_refs.iter().enumerate() {
            let (blob_id_hex, resolved) = if item.starts_with(b"{") {
                (hex::encode(sha256_bytes(item)), Some(item.as_slice()))
            } else {
                (hex::encode(item), self.blobs.get(item).map(Vec::as_slice))
            };
            let Some(bytes) = resolved else {
                missing_blob_ids.push(blob_id_hex);
                continue;
            };
            let Ok(json) = serde_json::from_slice::<Value>(bytes) else {
                continue;
            };
            let role = json
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let id = json
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let text = extract_message_text(&json);
            match role.as_str() {
                "system" => {
                    if !text.trim().is_empty() {
                        system_texts.push(text.clone());
                    }
                }
                "user" => {
                    if id.starts_with("request-context:") {
                        request_context_raw = Some(text.clone());
                    } else if !id.starts_with("selected-context:") && !text.trim().is_empty() {
                        runtime_candidates.push(text.clone());
                    }
                }
                _ => {}
            }
            root_messages.push(DecodedRootMessage {
                index,
                blob_id_hex,
                role,
                id,
                text_len: text.len(),
                payload: redact_message_json(&json),
            });
        }

        if system_texts.is_empty() {
            return None;
        }

        let system_raw =
            ensure_trailing_newline(&normalize_line_endings(&system_texts.join("\n\n")));
        let runtime_raw = runtime_candidates
            .iter()
            .rev()
            .find(|text| {
                text.contains("<user_query>")
                    || text.contains("<timestamp>")
                    || text.contains("<system_reminder>")
            })
            .or_else(|| runtime_candidates.last())
            .map(|text| ensure_trailing_newline(&normalize_line_endings(text)));
        let request_context_raw =
            request_context_raw.map(|text| ensure_trailing_newline(&normalize_line_endings(&text)));
        let request_context_xml_tags = request_context_raw
            .as_deref()
            .map(extract_xml_tags)
            .unwrap_or_default();

        let (mode, mode_inferred) = classify_mode(
            session.agent_mode_raw,
            session.subagent_type_name.as_deref(),
            session.action_kind.as_deref(),
            session.user_text.as_deref(),
            &system_raw,
            runtime_raw.as_deref(),
        );

        let system_norm = normalize_system_prompt(&system_raw);
        let runtime_norm = runtime_raw
            .as_deref()
            .map(|raw| normalize_runtime_template(raw, session.debug_config.as_ref()));

        let system_sha256 = hex::encode(sha256_bytes(system_raw.as_bytes()));
        let runtime_sha256 = runtime_raw
            .as_deref()
            .map(|raw| hex::encode(sha256_bytes(raw.as_bytes())));
        let allowed_tool_names: Vec<String> = session.allowed_tool_names.iter().cloned().collect();
        let observed_exec_tools: Vec<String> =
            session.observed_exec_tools.iter().cloned().collect();
        let context_usage =
            build_context_usage_json(session.token_summary.as_ref(), snapshot_tree.as_ref());

        let mode_label = mode_name(mode);
        let fingerprint_source = serde_json::json!({
            "mode": mode_label,
            "model_id": session.model_id,
            "system_sha256": system_sha256,
            "runtime_sha256": runtime_sha256,
            "request_context_len": request_context_raw.as_ref().map_or(0, String::len),
            "root_count": root_messages.len(),
            "missing_count": missing_blob_ids.len(),
            "allowed_tool_names": allowed_tool_names,
            "observed_exec_tools": observed_exec_tools,
            "has_context_usage": context_usage.is_some(),
        });
        let fingerprint = hex::encode(sha256_bytes(fingerprint_source.to_string().as_bytes()));

        let session = self.sessions.get_mut(request_id)?;
        if session.last_fingerprint.as_deref() == Some(fingerprint.as_str()) {
            return None;
        }
        session.last_fingerprint = Some(fingerprint.clone());

        let captured_at = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let capture_id = session.capture_id.clone().unwrap_or_else(|| {
            let ts = Utc::now().format("%Y%m%d_%H%M%S");
            let model_slug = sanitize_slug(
                session
                    .model_id
                    .as_deref()
                    .or(session.display_name.as_deref())
                    .unwrap_or("unknown"),
            );
            let short_req = sanitize_slug(request_id);
            let short_req = &short_req[..short_req.len().min(8)];
            format!("{ts}_{mode_label}_{model_slug}_{short_req}")
        });
        session.capture_id = Some(capture_id.clone());

        let extracted = ExtractedCapture {
            request_id: request_id.to_string(),
            conversation_id: session.conversation_id.clone(),
            source: self.source.clone(),
            captured_at,
            mode: mode_label.to_string(),
            mode_inferred,
            agent_mode_raw: session.agent_mode_raw,
            subagent_type_name: session.subagent_type_name.clone(),
            action_kind: session.action_kind.clone(),
            model_id: session.model_id.clone(),
            display_name: session.display_name.clone(),
            harness: session.harness.clone(),
            system_raw,
            system_norm,
            system_sha256,
            request_context_raw,
            request_context_xml_tags,
            runtime_raw,
            runtime_norm,
            runtime_sha256,
            root_messages,
            missing_blob_ids,
            allowed_tool_names,
            observed_exec_tools,
            pending_tool_contracts: Value::Object(session.pending_tool_contracts.clone()),
            tools_full: Vec::new(),
            provider_defined_tools: Vec::new(),
            accepted_unadvertised_tool_names: Vec::new(),
            context_usage,
            fingerprint,
        };

        Some((capture_id, extracted))
    }

    fn session_mut(&mut self, request_id: &str) -> &mut SessionState {
        self.sessions
            .entry(request_id.to_string())
            .or_insert_with(|| SessionState {
                request_id: request_id.to_string(),
                ..SessionState::default()
            })
    }
}

fn apply_action_to_session(session: &mut SessionState, action: &pb::ConversationAction) {
    let Some(inner) = action.action.as_ref() else {
        return;
    };
    match inner {
        pb::conversation_action::Action::UserMessageAction(user_action) => {
            session.action_kind = Some("user_message".into());
            if let Some(user) = &user_action.user_message {
                if user.mode != 0 {
                    session.agent_mode_raw = Some(user.mode);
                }
                if !user.text.is_empty() {
                    session.user_text = Some(user.text.clone());
                }
            }
            if let Some(debug) = user_action
                .request_context
                .as_ref()
                .and_then(|ctx| ctx.debug_mode_config.as_ref())
            {
                session.debug_config = Some(DebugConfigSnapshot {
                    log_path: debug.log_path.clone(),
                    server_endpoint: debug.server_endpoint.clone(),
                    session_id: debug.session_id.clone(),
                });
            }
        }
        pb::conversation_action::Action::SummarizeAction(_) => {
            session.action_kind = Some("summarize".into());
        }
        pb::conversation_action::Action::StartPlanAction(_) => {
            session.action_kind = Some("start_plan".into());
            session.agent_mode_raw = Some(pb::AgentMode::Plan as i32);
        }
        pb::conversation_action::Action::ExecutePlanAction(_) => {
            session.action_kind = Some("execute_plan".into());
        }
        pb::conversation_action::Action::ResumeAction(_) => {
            if session.action_kind.is_none() {
                session.action_kind = Some("resume".into());
            }
        }
        other => {
            if session.action_kind.is_none() {
                session.action_kind = Some(enum_variant_name(other));
            }
        }
    }
}

fn ingest_pending_tool_calls(session: &mut SessionState, pending_tool_calls: &[String]) {
    for raw in pending_tool_calls {
        let Ok(value) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        let Some(contracts) = value
            .pointer("/providerOptions/cursor/pendingToolExecutionContracts")
            .and_then(Value::as_object)
        else {
            continue;
        };
        for (call_id, contract) in contracts {
            if let Some(names) = contract.get("allowedToolNames").and_then(Value::as_array) {
                for name in names.iter().filter_map(Value::as_str) {
                    if !name.is_empty() {
                        session.allowed_tool_names.insert(name.to_string());
                    }
                }
            }
            let mut summary = Map::new();
            for field in ["toolName", "allowedToolNames", "argumentError"] {
                if let Some(val) = contract.get(field) {
                    summary.insert(field.to_string(), val.clone());
                }
            }
            if !summary.is_empty() {
                session
                    .pending_tool_contracts
                    .insert(call_id.clone(), Value::Object(summary));
            }
        }
    }
}

fn ingest_token_details(session: &mut SessionState, details: &pb::ConversationTokenDetails) {
    session.token_summary = Some(serde_json::json!({
        "used_tokens": details.used_tokens,
        "max_tokens": details.max_tokens,
    }));
    if let Some(tree) = &details.prompt_context_usage_tree {
        session.context_usage_tree = Some(prompt_context_tree_to_json(tree));
    }
    if let Some(blob_id) = &details.prompt_context_usage_snapshot_blob_id {
        if !blob_id.is_empty() {
            session.snapshot_blob_id = Some(blob_id.clone());
        }
    }
}

fn prompt_context_tree_to_json(tree: &pb::PromptContextUsageTree) -> Value {
    let nodes: Vec<Value> = tree
        .nodes
        .iter()
        .map(|node| {
            serde_json::json!({
                "id": node.id,
                "parent_id": node.parent_id,
                "kind": node.kind,
                "label": node.label,
                "category_id": node.category_id,
                "estimated_tokens": node.estimated_tokens,
                "character_count": node.character_count,
                "content_available": node.content_available,
            })
        })
        .collect();
    serde_json::json!({
        "schema_version": tree.schema_version,
        "nodes": nodes,
    })
}

fn build_context_usage_json(token_summary: Option<&Value>, tree: Option<&Value>) -> Option<Value> {
    if token_summary.is_none() && tree.is_none() {
        return None;
    }
    let mut map = BTreeMap::<&str, Value>::new();
    if let Some(summary) = token_summary {
        map.insert("tokens", summary.clone());
    }
    if let Some(tree) = tree {
        map.insert("prompt_context_usage_tree", tree.clone());
    }
    serde_json::to_value(map).ok()
}

pub fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Agent => "agent",
        Mode::Ask => "ask",
        Mode::Plan => "plan",
        Mode::Debug => "debug",
        Mode::Multitask => "multitask",
        Mode::Subagent => "subagent",
        Mode::Compaction => "compaction",
    }
}

fn parse_mode_label(raw: &str) -> Option<Mode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "agent" | "agent_mode_agent" => Some(Mode::Agent),
        "ask" | "agent_mode_ask" => Some(Mode::Ask),
        "plan" | "agent_mode_plan" => Some(Mode::Plan),
        "debug" | "agent_mode_debug" => Some(Mode::Debug),
        "multitask" | "agent_mode_multitask" => Some(Mode::Multitask),
        "subagent" => Some(Mode::Subagent),
        "compaction" | "summarize" => Some(Mode::Compaction),
        _ => None,
    }
}

pub fn classify_mode(
    agent_mode_raw: Option<i32>,
    subagent_type_name: Option<&str>,
    action_kind: Option<&str>,
    user_text: Option<&str>,
    system_raw: &str,
    runtime_raw: Option<&str>,
) -> (Mode, bool) {
    if subagent_type_name.is_some_and(|name| !name.trim().is_empty()) {
        return (Mode::Subagent, false);
    }
    if action_kind == Some("summarize")
        || user_text.is_some_and(|text| text.trim().eq_ignore_ascii_case("/summarize"))
    {
        return (Mode::Compaction, false);
    }
    if let Some(raw_mode) = agent_mode_raw {
        match pb::AgentMode::try_from(raw_mode).ok() {
            Some(pb::AgentMode::Agent) => return (Mode::Agent, false),
            Some(pb::AgentMode::Ask) => return (Mode::Ask, false),
            Some(pb::AgentMode::Plan) => return (Mode::Plan, false),
            Some(pb::AgentMode::Debug) => return (Mode::Debug, false),
            Some(pb::AgentMode::Multitask) => return (Mode::Multitask, false),
            _ => {}
        }
    }
    let system_lower = system_raw.to_ascii_lowercase();
    let runtime_lower = runtime_raw.unwrap_or_default().to_ascii_lowercase();
    if system_lower.contains("compacting conversation history") {
        return (Mode::Compaction, true);
    }
    if runtime_lower.contains("ask mode is active") || runtime_lower.contains("**ask mode**") {
        return (Mode::Ask, true);
    }
    if runtime_lower.contains("plan mode is active") || runtime_lower.contains("**plan mode**") {
        return (Mode::Plan, true);
    }
    if runtime_lower.contains("**debug mode**") || runtime_lower.contains("debug session") {
        return (Mode::Debug, true);
    }
    if runtime_lower.contains("multitask mode") {
        return (Mode::Multitask, true);
    }
    if system_lower.contains("subagent") && !system_lower.contains("launch a subagent") {
        return (Mode::Subagent, true);
    }
    (Mode::Agent, true)
}

fn extract_message_text(value: &Value) -> String {
    match value.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => {
            let mut joined = String::new();
            for part in parts {
                if part.get("type").and_then(Value::as_str) == Some("text") {
                    if let Some(text) = part.get("text").and_then(Value::as_str) {
                        joined.push_str(text);
                    }
                }
            }
            joined
        }
        _ => String::new(),
    }
}

fn enum_variant_name<T: std::fmt::Debug>(value: &T) -> String {
    let text = format!("{value:?}");
    text.split('(').next().unwrap_or(&text).trim().to_string()
}

pub fn sha256_bytes(data: &[u8]) -> Vec<u8> {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().to_vec()
}

pub fn sanitize_slug(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 28 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "unknown".into()
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_system_runtime_context_and_allowed_tools() {
        let mut engine = CaptureEngine::new("test");
        let sys_json = serde_json::json!({
            "role": "system",
            "id": "sys-1",
            "content": "You are an AI coding assistant, powered by Claude 5. You operate in Cursor."
        })
        .to_string()
        .into_bytes();
        let ctx_json = serde_json::json!({
            "role": "user",
            "id": "request-context:evt1",
            "content": "<user_info>\nOS: win32\n</user_info>"
        })
        .to_string()
        .into_bytes();
        let rt_json = serde_json::json!({
            "role": "user",
            "id": "runtime:evt1",
            "content": "<system_reminder>\nAsk mode is active.\n</system_reminder>\n<timestamp>2026-12-12 00:00:00</timestamp>\n<user_query>\nhello\n</user_query>"
        })
        .to_string()
        .into_bytes();

        let sys_id = sha256_bytes(&sys_json);
        let ctx_id = sha256_bytes(&ctx_json);
        let rt_id = sha256_bytes(&rt_json);

        let run_req = pb::AgentClientMessage {
            message: Some(pb::agent_client_message::Message::RunRequest(
                pb::AgentRunRequest {
                    conversation_id: Some("conv-1".into()),
                    requested_model: Some(pb::RequestedModel {
                        model_id: "claude-4.5-sonnet".into(),
                        ..Default::default()
                    }),
                    action: Some(pb::ConversationAction {
                        action: Some(pb::conversation_action::Action::UserMessageAction(
                            pb::UserMessageAction {
                                user_message: Some(pb::UserMessage {
                                    text: "hello".into(),
                                    message_id: "m1".into(),
                                    mode: pb::AgentMode::Ask as i32,
                                    ..Default::default()
                                }),
                                ..Default::default()
                            },
                        )),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )),
        };
        assert!(engine.on_client_message("req-1", &run_req).is_none());

        for (blob_id, blob_data) in [
            (sys_id.clone(), sys_json),
            (ctx_id.clone(), ctx_json),
            (rt_id.clone(), rt_json),
        ] {
            let kv = pb::AgentServerMessage {
                message: Some(pb::agent_server_message::Message::KvServerMessage(
                    pb::KvServerMessage {
                        id: 1,
                        message: Some(pb::kv_server_message::Message::SetBlobArgs(
                            pb::SetBlobArgs { blob_id, blob_data },
                        )),
                        ..Default::default()
                    },
                )),
                ..Default::default()
            };
            let _ = engine.on_server_message("req-1", &kv);
        }

        let pending_json = serde_json::json!({
            "role": "assistant",
            "providerOptions": {
                "cursor": {
                    "pendingToolExecutionContracts": {
                        "call-1": {
                            "toolName": "Read",
                            "allowedToolNames": ["Read", "Grep", "Glob"]
                        }
                    }
                }
            }
        })
        .to_string();

        let checkpoint = pb::AgentServerMessage {
            message: Some(
                pb::agent_server_message::Message::ConversationCheckpointUpdate(
                    pb::ConversationStateStructure {
                        root_prompt_messages_json: vec![sys_id, ctx_id, rt_id],
                        pending_tool_calls: vec![pending_json],
                        mode: Some(pb::AgentMode::Ask as i32),
                        ..Default::default()
                    },
                ),
            ),
            ..Default::default()
        };

        let (_, extracted) = engine
            .on_server_message("req-1", &checkpoint)
            .expect("extracted capture");
        assert_eq!(extracted.mode, "ask");
        assert!(!extracted.mode_inferred);
        assert_eq!(extracted.model_id.as_deref(), Some("claude-4.5-sonnet"));
        assert!(extracted.system_norm.model_placeholder_applied);
        assert_eq!(extracted.request_context_xml_tags, vec!["user_info"]);
        assert!(extracted.runtime_norm.as_ref().unwrap().valid);
        assert_eq!(extracted.allowed_tool_names, vec!["Glob", "Grep", "Read"]);
    }

    #[test]
    fn extracts_run_inference_prompts_full_tools_and_filters_side_calls() {
        use crate::inference::{
            InferenceAgentTool, InferenceCoreMessage, InferenceRequestedModel,
            RunInferenceCompressedRequest, RunInferenceDeltaBase, RunInferenceInvokeModel,
            RunInferenceRunRequest, ENCODING_ZSTD,
        };

        let mut engine = CaptureEngine::new("test");
        let run_req = RunInferenceClientMessage {
            run_request: Some(RunInferenceRunRequest {
                conversation_id: "11111111-1111-1111-1111-111111111111".into(),
                requested_model: Some(InferenceRequestedModel {
                    model_id: "claude-5".into(),
                    max_mode: false,
                }),
                agent_mode: Some("plan".into()),
                subagent_type_name: None,
                is_summarize_action: None,
                turn_agent_mode: Some("plan".into()),
            }),
            ..Default::default()
        };
        assert!(engine
            .on_inference_client_message("inf-1", &run_req)
            .is_none());

        let side_call = RunInferenceClientMessage {
            invoke_model: Some(RunInferenceInvokeModel {
                invocation_id: "inv-side".into(),
                purpose: 4,
                request: Some(InferenceStreamRequest {
                    messages: vec![InferenceCoreMessage {
                        role: ROLE_SYSTEM,
                        text: Some("Label this conversation.".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(engine
            .on_inference_client_message("inf-1", &side_call)
            .is_none());

        let stream_req = InferenceStreamRequest {
            messages: vec![
                InferenceCoreMessage {
                    role: ROLE_SYSTEM,
                    text: Some(
                        "You are an AI coding assistant, powered by Claude 5.2. You operate in Cursor."
                            .into(),
                    ),
                    ..Default::default()
                },
                InferenceCoreMessage {
                    role: ROLE_USER,
                    text: Some("<user_info>\nOS: win32\n</user_info>".into()),
                    ..Default::default()
                },
                InferenceCoreMessage {
                    role: ROLE_USER,
                    text: Some(
                        "<system_reminder>\nPlan mode is active.\n</system_reminder>\n<timestamp>2026-12-12 00:00:00</timestamp>\n<user_query>\nplan this\n</user_query>"
                            .into(),
                    ),
                    ..Default::default()
                },
            ],
            tools: vec![
                InferenceAgentTool {
                    name: "Read".into(),
                    description: "Read file".into(),
                    parameters: None,
                    custom_tool_format: None,
                },
                InferenceAgentTool {
                    name: "Grep".into(),
                    description: "Search files".into(),
                    parameters: None,
                    custom_tool_format: None,
                },
            ],
            model_id: Some("claude-5.2".into()),
            ..Default::default()
        };
        let encoded = stream_req.encode_to_vec();
        let compressed = zstd::stream::encode_all(encoded.as_slice(), 3).unwrap();
        let invoke = RunInferenceClientMessage {
            invoke_model: Some(RunInferenceInvokeModel {
                invocation_id: "inv-1".into(),
                purpose: PURPOSE_UNSPECIFIED,
                compressed_request: Some(RunInferenceCompressedRequest {
                    encoding: ENCODING_ZSTD,
                    decoded_size: encoded.len() as u32,
                    data: compressed,
                }),
                ..Default::default()
            }),
            ..Default::default()
        };

        let (_, extracted) = engine
            .on_inference_client_message("inf-1", &invoke)
            .expect("extracted inference capture");
        assert_eq!(extracted.mode, "plan");
        assert!(!extracted.mode_inferred);
        assert_eq!(extracted.tools_full.len(), 2);
        assert_eq!(extracted.allowed_tool_names, vec!["Grep", "Read"]);
        assert_eq!(extracted.request_context_xml_tags, vec!["user_info"]);
        assert!(extracted.runtime_norm.as_ref().unwrap().valid);

        let delta_invoke = RunInferenceClientMessage {
            invoke_model: Some(RunInferenceInvokeModel {
                invocation_id: "inv-2".into(),
                purpose: PURPOSE_UNSPECIFIED,
                delta_base: Some(RunInferenceDeltaBase {
                    invocation_id: "inv-1".into(),
                    message_count: 3,
                    reuse_tools: true,
                }),
                request: Some(InferenceStreamRequest {
                    messages: vec![InferenceCoreMessage {
                        role: ROLE_USER,
                        text: Some("follow up".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(engine
            .on_inference_client_message("inf-1", &delta_invoke)
            .is_none());
    }
}
