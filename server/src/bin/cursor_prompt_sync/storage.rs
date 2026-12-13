use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use cursor_server::{
    api::cursor::bidi,
    cursor::{
        prompting::PromptAssets,
        protocol::proto::{agent::v1 as pb, aiserver::v1 as ai},
    },
};
use prost::Message;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use similar::TextDiff;
use sqlx::{sqlite::SqliteConnectOptions, Row, SqlitePool};

use crate::{
    extractor::{CaptureEngine, ExtractedCapture},
    frames::{decode_unary_message, gunzip_limited, ConnectFrameStream},
    inference::{
        bidi_append_payload, looks_like_inference_client_message, RunInferenceClientMessage,
    },
    normalize::{ensure_trailing_newline, normalize_line_endings},
};

pub const ALL_MODES: [&str; 7] = [
    "agent",
    "ask",
    "plan",
    "debug",
    "multitask",
    "subagent",
    "compaction",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CaptureMeta {
    pub capture_id: String,
    pub captured_at: String,
    pub source: String,
    pub request_id: String,
    pub conversation_id: Option<String>,
    pub mode: String,
    pub mode_inferred: bool,
    pub agent_mode_raw: Option<i32>,
    pub subagent_type_name: Option<String>,
    pub action_kind: Option<String>,
    pub model_id: Option<String>,
    pub display_name: Option<String>,
    pub harness: Option<String>,
    pub system_sha256: String,
    pub runtime_sha256: Option<String>,
    pub system_xml_tags: Vec<String>,
    pub request_context_xml_tags: Vec<String>,
    pub runtime_xml_tags: Vec<String>,
    pub model_placeholder_applied: bool,
    pub matched_model_phrase: Option<String>,
    pub has_request_context: bool,
    pub has_runtime: bool,
    pub runtime_valid: bool,
    pub runtime_errors: Vec<String>,
    pub runtime_warnings: Vec<String>,
    pub system_warnings: Vec<String>,
    pub allowed_tool_names: Vec<String>,
    pub observed_exec_tools: Vec<String>,
    #[serde(default)]
    pub tools_full_count: usize,
    pub root_message_count: usize,
    pub missing_blob_ids: Vec<String>,
    pub fingerprint: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CaptureIndex {
    pub captures: Vec<CaptureMeta>,
}

#[derive(Clone, Debug)]
pub struct PersistReport {
    pub capture_id: String,
    pub dir: PathBuf,
    pub meta: CaptureMeta,
    pub prompt_changed: bool,
    pub runtime_changed: Option<bool>,
    pub tools_added: Vec<String>,
    pub tools_removed: Vec<String>,
    pub unknown_catalog_tools: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ApplyOptions {
    pub mode_filter: Option<String>,
    pub capture_id: Option<String>,
    pub apply_runtime: bool,
    pub apply_modes: bool,
    pub dry_run: bool,
}

#[derive(Clone, Debug)]
pub struct ApplyOutcome {
    pub applied_modes: Vec<String>,
    pub written_files: Vec<PathBuf>,
    pub skipped_notes: Vec<String>,
    pub unknown_catalog_tools: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct DbExtractSummary {
    pub traces_scanned: usize,
    pub captures_saved: usize,
    pub modes_captured: BTreeSet<String>,
}

struct TempDirGuard {
    path: PathBuf,
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn persist_capture(
    out_dir: &Path,
    prompt_dir: &Path,
    capture_id: &str,
    extracted: &ExtractedCapture,
) -> Result<PersistReport, String> {
    fs::create_dir_all(out_dir).map_err(|e| format!("create output dir failed: {e}"))?;
    let dir = out_dir.join(capture_id);
    fs::create_dir_all(&dir).map_err(|e| format!("create capture dir failed: {e}"))?;

    write_atomic(&dir.join("system_raw.md"), extracted.system_raw.as_bytes())?;
    write_atomic(
        &dir.join("prompt.candidate.md"),
        extracted.system_norm.candidate.as_bytes(),
    )?;

    if let Some(ctx) = &extracted.request_context_raw {
        write_atomic(&dir.join("request_context_raw.md"), ctx.as_bytes())?;
    }

    if let Some(runtime_raw) = &extracted.runtime_raw {
        write_atomic(&dir.join("runtime_raw.md"), runtime_raw.as_bytes())?;
    }
    if let Some(runtime_norm) = &extracted.runtime_norm {
        write_atomic(
            &dir.join("runtime.candidate.md"),
            runtime_norm.candidate.as_bytes(),
        )?;
    }

    let root_messages_json = serde_json::to_vec_pretty(&extracted.root_messages)
        .map_err(|e| format!("serialize root_messages.json: {e}"))?;
    write_atomic(
        &dir.join("root_messages.json"),
        &with_newline(root_messages_json),
    )?;

    let (tools_added, tools_removed, unknown_catalog_tools) =
        compare_tools(prompt_dir, &extracted.mode, &extracted.allowed_tool_names);

    if !extracted.allowed_tool_names.is_empty()
        || !extracted.observed_exec_tools.is_empty()
        || !extracted.provider_defined_tools.is_empty()
    {
        let tools_doc = serde_json::json!({
            "mode": extracted.mode,
            "allowed_tool_names": extracted.allowed_tool_names,
            "observed_exec_tools": extracted.observed_exec_tools,
            "accepted_unadvertised_tool_names": extracted.accepted_unadvertised_tool_names,
            "provider_defined_tools": extracted.provider_defined_tools,
            "added_vs_local_mode": tools_added,
            "removed_vs_local_mode": tools_removed,
            "unknown_in_local_catalog": unknown_catalog_tools,
            "pending_tool_contracts": extracted.pending_tool_contracts,
        });
        let encoded = serde_json::to_vec_pretty(&tools_doc)
            .map_err(|e| format!("serialize allowed_tools.json: {e}"))?;
        write_atomic(&dir.join("allowed_tools.json"), &with_newline(encoded))?;
    }

    if !extracted.tools_full.is_empty() {
        let full_doc = serde_json::json!({ "tools": extracted.tools_full });
        let encoded = serde_json::to_vec_pretty(&full_doc)
            .map_err(|e| format!("serialize tools_full.json: {e}"))?;
        write_atomic(&dir.join("tools_full.json"), &with_newline(encoded))?;
    }

    if let Some(usage) = &extracted.context_usage {
        let encoded = serde_json::to_vec_pretty(usage)
            .map_err(|e| format!("serialize context_usage.json: {e}"))?;
        write_atomic(&dir.join("context_usage.json"), &with_newline(encoded))?;
    }

    let meta = CaptureMeta {
        capture_id: capture_id.to_string(),
        captured_at: extracted.captured_at.clone(),
        source: extracted.source.clone(),
        request_id: extracted.request_id.clone(),
        conversation_id: extracted.conversation_id.clone(),
        mode: extracted.mode.clone(),
        mode_inferred: extracted.mode_inferred,
        agent_mode_raw: extracted.agent_mode_raw,
        subagent_type_name: extracted.subagent_type_name.clone(),
        action_kind: extracted.action_kind.clone(),
        model_id: extracted.model_id.clone(),
        display_name: extracted.display_name.clone(),
        harness: extracted.harness.clone(),
        system_sha256: extracted.system_sha256.clone(),
        runtime_sha256: extracted.runtime_sha256.clone(),
        system_xml_tags: extracted.system_norm.top_level_tags.clone(),
        request_context_xml_tags: extracted.request_context_xml_tags.clone(),
        runtime_xml_tags: extracted
            .runtime_norm
            .as_ref()
            .map(|r| r.top_level_tags.clone())
            .unwrap_or_default(),
        model_placeholder_applied: extracted.system_norm.model_placeholder_applied,
        matched_model_phrase: extracted.system_norm.matched_model_phrase.clone(),
        has_request_context: extracted.request_context_raw.is_some(),
        has_runtime: extracted.runtime_raw.is_some(),
        runtime_valid: extracted.runtime_norm.as_ref().is_some_and(|r| r.valid),
        runtime_errors: extracted
            .runtime_norm
            .as_ref()
            .map(|r| r.errors.clone())
            .unwrap_or_default(),
        runtime_warnings: extracted
            .runtime_norm
            .as_ref()
            .map(|r| r.warnings.clone())
            .unwrap_or_default(),
        system_warnings: extracted.system_norm.warnings.clone(),
        allowed_tool_names: extracted.allowed_tool_names.clone(),
        observed_exec_tools: extracted.observed_exec_tools.clone(),
        tools_full_count: extracted.tools_full.len(),
        root_message_count: extracted.root_messages.len(),
        missing_blob_ids: extracted.missing_blob_ids.clone(),
        fingerprint: extracted.fingerprint.clone(),
    };

    let meta_bytes =
        serde_json::to_vec_pretty(&meta).map_err(|e| format!("serialize meta.json: {e}"))?;
    write_atomic(&dir.join("meta.json"), &with_newline(meta_bytes))?;
    upsert_index(out_dir, &meta)?;

    let local_prompt = read_local_text(&prompt_dir.join(&meta.mode).join("prompt.md"));
    let prompt_changed = local_prompt.as_deref() != Some(extracted.system_norm.candidate.as_str());

    let runtime_changed = extracted.runtime_norm.as_ref().map(|rt| {
        let local_rt = read_local_text(&prompt_dir.join(&meta.mode).join("runtime.md"));
        local_rt.as_deref() != Some(rt.candidate.as_str())
    });

    Ok(PersistReport {
        capture_id: capture_id.to_string(),
        dir,
        meta,
        prompt_changed,
        runtime_changed,
        tools_added,
        tools_removed,
        unknown_catalog_tools,
    })
}

pub fn load_index(out_dir: &Path) -> Result<CaptureIndex, String> {
    let index_path = out_dir.join("index.json");
    if index_path.exists() {
        let raw =
            fs::read_to_string(&index_path).map_err(|e| format!("read index.json failed: {e}"))?;
        let parsed: CaptureIndex =
            serde_json::from_str(&raw).map_err(|e| format!("parse index.json failed: {e}"))?;
        return Ok(parsed);
    }
    if !out_dir.exists() {
        return Ok(CaptureIndex::default());
    }
    let mut captures = Vec::new();
    let entries = fs::read_dir(out_dir).map_err(|e| format!("read output dir failed: {e}"))?;
    for entry in entries.flatten() {
        let meta_path = entry.path().join("meta.json");
        if meta_path.is_file() {
            if let Ok(raw) = fs::read_to_string(&meta_path) {
                if let Ok(meta) = serde_json::from_str::<CaptureMeta>(&raw) {
                    captures.push(meta);
                }
            }
        }
    }
    captures.sort_by(|a, b| b.captured_at.cmp(&a.captured_at));
    Ok(CaptureIndex { captures })
}

fn upsert_index(out_dir: &Path, meta: &CaptureMeta) -> Result<(), String> {
    let mut index = load_index(out_dir).unwrap_or_default();
    index
        .captures
        .retain(|item| item.capture_id != meta.capture_id);
    index.captures.insert(0, meta.clone());
    let encoded =
        serde_json::to_vec_pretty(&index).map_err(|e| format!("serialize index.json: {e}"))?;
    write_atomic(&out_dir.join("index.json"), &with_newline(encoded))
}

pub fn latest_by_mode(index: &CaptureIndex) -> BTreeMap<String, CaptureMeta> {
    let mut map = BTreeMap::new();
    for item in &index.captures {
        map.entry(item.mode.clone()).or_insert_with(|| item.clone());
    }
    map
}

pub fn format_status(out_dir: &Path, prompt_dir: &Path) -> Result<String, String> {
    let index = load_index(out_dir)?;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for item in &index.captures {
        *counts.entry(item.mode.clone()).or_insert(0) += 1;
    }
    let latest = latest_by_mode(&index);

    let mut lines = Vec::new();
    lines.push(format!("捕获目录: {}", out_dir.display()));
    lines.push(format!("提示词目录: {}", prompt_dir.display()));
    lines.push(format!("累计捕获记录: {}", index.captures.len()));
    lines.push(String::new());
    lines.push(format!(
        "{:<12} {:<6} {:<20} {:<10} {:<12} {:<10} {}",
        "MODE", "COUNT", "MODEL", "PROMPT", "RUNTIME", "TOOLS", "LATEST CAPTURE"
    ));
    lines.push("-".repeat(96));

    for mode in ALL_MODES {
        let count = counts.get(mode).copied().unwrap_or(0);
        if let Some(meta) = latest.get(mode) {
            let cap_dir = out_dir.join(&meta.capture_id);
            let prompt_state = match (
                read_local_text(&prompt_dir.join(mode).join("prompt.md")),
                read_local_text(&cap_dir.join("prompt.candidate.md")),
            ) {
                (Some(local), Some(cand)) if local == cand => "SAME",
                (_, Some(_)) => "DIFF",
                _ => "MISSING",
            };
            let runtime_state = if !meta.has_runtime {
                "NONE"
            } else if !meta.runtime_valid {
                "INVALID"
            } else {
                match (
                    read_local_text(&prompt_dir.join(mode).join("runtime.md")),
                    read_local_text(&cap_dir.join("runtime.candidate.md")),
                ) {
                    (Some(local), Some(cand)) if local == cand => "SAME",
                    (_, Some(_)) => "DIFF",
                    _ => "MISSING",
                }
            };
            let tools_state = if meta.allowed_tool_names.is_empty() {
                "-".to_string()
            } else {
                let (added, removed, _) = compare_tools(prompt_dir, mode, &meta.allowed_tool_names);
                if added.is_empty() && removed.is_empty() {
                    format!("SAME({})", meta.allowed_tool_names.len())
                } else {
                    format!("+{} -{}", added.len(), removed.len())
                }
            };
            let model_label = meta
                .model_id
                .as_deref()
                .or(meta.display_name.as_deref())
                .unwrap_or("-");
            let model_short: String = model_label.chars().take(19).collect();
            lines.push(format!(
                "{:<12} {:<6} {:<20} {:<10} {:<12} {:<10} {}",
                mode, count, model_short, prompt_state, runtime_state, tools_state, meta.capture_id
            ));
        } else {
            lines.push(format!(
                "{:<12} {:<6} {:<20} {:<10} {:<12} {:<10} {}",
                mode, 0, "-", "UNCAPTURED", "UNCAPTURED", "-", "-"
            ));
        }
    }
    Ok(lines.join("\n"))
}

pub fn format_diff(
    out_dir: &Path,
    prompt_dir: &Path,
    mode_filter: Option<&str>,
    capture_id: Option<&str>,
    file_filter: &str,
    raw_mode: bool,
) -> Result<String, String> {
    let index = load_index(out_dir)?;
    let selected = select_captures(&index, mode_filter, capture_id)?;
    if selected.is_empty() {
        return Ok("未找到匹配的捕获记录。".into());
    }

    let mut sections = Vec::new();
    for meta in selected {
        let cap_dir = out_dir.join(&meta.capture_id);
        let mut block = Vec::new();
        block.push(format!(
            "=== mode={} capture={} model={} ===",
            meta.mode,
            meta.capture_id,
            meta.model_id.as_deref().unwrap_or("-")
        ));

        if file_filter == "all" || file_filter == "prompt" {
            let local_path = prompt_dir.join(&meta.mode).join("prompt.md");
            let cap_file = if raw_mode {
                "system_raw.md"
            } else {
                "prompt.candidate.md"
            };
            let local_text = read_local_text(&local_path).unwrap_or_default();
            let cap_text = read_local_text(&cap_dir.join(cap_file)).unwrap_or_default();
            if local_text == cap_text {
                block.push(format!("[OK] {}/prompt.md 无差异", meta.mode));
            } else {
                let diff = TextDiff::from_lines(&local_text, &cap_text)
                    .unified_diff()
                    .context_radius(3)
                    .header(
                        &format!("local/{}/prompt.md", meta.mode),
                        &format!("captured/{}/{cap_file}", meta.capture_id),
                    )
                    .to_string();
                block.push(diff);
            }
        }

        if file_filter == "all" || file_filter == "runtime" {
            let cap_file = if raw_mode {
                "runtime_raw.md"
            } else {
                "runtime.candidate.md"
            };
            if let Some(cap_text) = read_local_text(&cap_dir.join(cap_file)) {
                let local_path = prompt_dir.join(&meta.mode).join("runtime.md");
                let local_text = read_local_text(&local_path).unwrap_or_default();
                if !meta.runtime_valid && !raw_mode {
                    block.push(format!(
                        "[WARN] runtime.candidate.md 校验未通过: {}",
                        meta.runtime_errors.join("; ")
                    ));
                }
                if local_text == cap_text {
                    block.push(format!("[OK] {}/runtime.md 无差异", meta.mode));
                } else {
                    let diff = TextDiff::from_lines(&local_text, &cap_text)
                        .unified_diff()
                        .context_radius(3)
                        .header(
                            &format!("local/{}/runtime.md", meta.mode),
                            &format!("captured/{}/{cap_file}", meta.capture_id),
                        )
                        .to_string();
                    block.push(diff);
                }
            } else {
                block.push(format!("[INFO] {} 本次捕获未包含 runtime 模板", meta.mode));
            }
        }

        if file_filter == "all" || file_filter == "tools" {
            if meta.allowed_tool_names.is_empty() {
                block.push(format!(
                    "[INFO] {} 本次捕获未观测到 pendingToolExecutionContracts.allowedToolNames (需触发至少一次工具调用)",
                    meta.mode
                ));
            } else {
                let (added, removed, unknown) =
                    compare_tools(prompt_dir, &meta.mode, &meta.allowed_tool_names);
                if added.is_empty() && removed.is_empty() {
                    block.push(format!(
                        "[OK] modes/{}.json 工具清单一致 ({} 个)",
                        meta.mode,
                        meta.allowed_tool_names.len()
                    ));
                } else {
                    block.push(format!(
                        "[DIFF] modes/{}.json 工具清单变化: 新增 {:?} | 移除 {:?}",
                        meta.mode, added, removed
                    ));
                }
                if !unknown.is_empty() {
                    block.push(format!(
                        "[WARN] 以下工具尚未在 tools.json 中定义: {:?}",
                        unknown
                    ));
                }
            }
        }

        sections.push(block.join("\n"));
    }

    Ok(sections.join("\n\n"))
}

pub fn apply_captures(
    out_dir: &Path,
    prompt_dir: &Path,
    options: &ApplyOptions,
) -> Result<ApplyOutcome, String> {
    let index = load_index(out_dir)?;
    let selected = select_captures(
        &index,
        options.mode_filter.as_deref(),
        options.capture_id.as_deref(),
    )?;
    if selected.is_empty() {
        return Err("未找到可应用的捕获记录".into());
    }

    let staging_path =
        std::env::temp_dir().join(format!("cursor-prompt-sync-stage-{}", uuid::Uuid::new_v4()));
    copy_dir_recursive(prompt_dir, &staging_path)?;
    let _guard = TempDirGuard {
        path: staging_path.clone(),
    };

    let catalog_tools = load_catalog_tool_names(prompt_dir)?;
    let mut staged_writes: Vec<(PathBuf, String)> = Vec::new();
    let mut applied_modes = Vec::new();
    let mut skipped_notes = Vec::new();
    let mut unknown_catalog_tools = BTreeMap::new();

    for meta in &selected {
        let cap_dir = out_dir.join(&meta.capture_id);
        let prompt_cand_path = cap_dir.join("prompt.candidate.md");
        let prompt_cand = read_local_text(&prompt_cand_path)
            .ok_or_else(|| format!("missing {}", prompt_cand_path.display()))?;

        let rel_prompt = PathBuf::from(&meta.mode).join("prompt.md");
        write_atomic(&staging_path.join(&rel_prompt), prompt_cand.as_bytes())?;
        staged_writes.push((rel_prompt, prompt_cand));

        if options.apply_runtime {
            if meta.has_runtime && meta.runtime_valid {
                let rt_cand_path = cap_dir.join("runtime.candidate.md");
                if let Some(rt_cand) = read_local_text(&rt_cand_path) {
                    let rel_rt = PathBuf::from(&meta.mode).join("runtime.md");
                    write_atomic(&staging_path.join(&rel_rt), rt_cand.as_bytes())?;
                    staged_writes.push((rel_rt, rt_cand));
                }
            } else if meta.has_runtime {
                skipped_notes.push(format!(
                    "{}/runtime.md 跳过: 候选模板校验失败 ({})",
                    meta.mode,
                    meta.runtime_errors.join("; ")
                ));
            } else {
                skipped_notes.push(format!(
                    "{}/runtime.md 跳过: 本次捕获无 runtime 文本",
                    meta.mode
                ));
            }
        }

        if options.apply_modes {
            if meta.allowed_tool_names.is_empty() {
                skipped_notes.push(format!(
                    "modes/{}.json 跳过: 本次捕获未包含 allowedToolNames",
                    meta.mode
                ));
            } else {
                let mut valid_tools = Vec::new();
                let mut unknown = Vec::new();
                for name in &meta.allowed_tool_names {
                    if catalog_tools.contains(name) {
                        valid_tools.push(name.clone());
                    } else {
                        unknown.push(name.clone());
                    }
                }
                if !unknown.is_empty() {
                    unknown_catalog_tools.insert(meta.mode.clone(), unknown);
                }
                if !valid_tools.is_empty() {
                    let doc = serde_json::json!({ "tools": valid_tools });
                    let rendered = format!(
                        "{}\n",
                        serde_json::to_string_pretty(&doc)
                            .map_err(|e| format!("serialize mode json: {e}"))?
                    );
                    let rel_mode = PathBuf::from("modes").join(format!("{}.json", meta.mode));
                    write_atomic(&staging_path.join(&rel_mode), rendered.as_bytes())?;
                    staged_writes.push((rel_mode, rendered));
                }
            }
        }

        applied_modes.push(meta.mode.clone());
    }

    PromptAssets::load(&staging_path)
        .map_err(|e| format!("PromptAssets::load 校验失败，已中止写入: {e}"))?;

    let mut written_files = Vec::new();
    for (rel, content) in staged_writes {
        let target = prompt_dir.join(&rel);
        let unchanged = read_local_text(&target).as_deref() == Some(content.as_str());
        if unchanged {
            continue;
        }
        if !options.dry_run {
            write_atomic(&target, content.as_bytes())?;
        }
        written_files.push(target);
    }

    if !options.dry_run {
        PromptAssets::load(prompt_dir)
            .map_err(|e| format!("写入后 PromptAssets::load 复验失败: {e}"))?;
    }

    Ok(ApplyOutcome {
        applied_modes,
        written_files,
        skipped_notes,
        unknown_catalog_tools,
    })
}

pub async fn extract_from_db(
    db_path: &Path,
    out_dir: &Path,
    prompt_dir: &Path,
    route_filter: &str,
) -> Result<DbExtractSummary, String> {
    if !db_path.is_file() {
        return Err(format!("数据库文件不存在: {}", db_path.display()));
    }
    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .read_only(true);
    let pool = SqlitePool::connect_with(options)
        .await
        .map_err(|e| format!("只读打开数据库失败: {e}"))?;

    let has_encoding = sqlite_table_has_column(&pool, "blobs", "encoding").await?;

    let traces: Vec<(String, String)> = if route_filter == "all" {
        sqlx::query("SELECT request_id, route FROM cursor_run_traces ORDER BY received_at_ms ASC")
            .fetch_all(&pool)
            .await
            .map_err(|e| format!("查询 cursor_run_traces 失败: {e}"))?
            .into_iter()
            .filter_map(|row| Some((row.try_get(0).ok()?, row.try_get(1).ok()?)))
            .collect()
    } else {
        sqlx::query(
            "SELECT request_id, route FROM cursor_run_traces WHERE route = ? ORDER BY received_at_ms ASC",
        )
        .bind(route_filter)
        .fetch_all(&pool)
        .await
        .map_err(|e| format!("查询 cursor_run_traces 失败: {e}"))?
        .into_iter()
        .filter_map(|row| Some((row.try_get(0).ok()?, row.try_get(1).ok()?)))
        .collect()
    };

    let mut engine = CaptureEngine::new("modelbridge_db");
    let mut saved_ids = BTreeSet::new();
    let mut modes_captured = BTreeSet::new();

    for (request_id, _) in &traces {
        let query = if has_encoding {
            "SELECT a.artifact_type, b.blob_id, b.data, b.encoding
             FROM cursor_run_trace_artifacts a
             JOIN blobs b ON a.blob_id = b.blob_id
             WHERE a.request_id = ?
             ORDER BY a.seq ASC"
        } else {
            "SELECT a.artifact_type, b.blob_id, b.data, 'identity' AS encoding
             FROM cursor_run_trace_artifacts a
             JOIN blobs b ON a.blob_id = b.blob_id
             WHERE a.request_id = ?
             ORDER BY a.seq ASC"
        };

        let rows = sqlx::query(query)
            .bind(request_id)
            .fetch_all(&pool)
            .await
            .map_err(|e| format!("查询 cursor_run_trace_artifacts 失败: {e}"))?;

        let mut frame_stream = ConnectFrameStream::new();
        for row in rows {
            let artifact_type: String = row.try_get(0).unwrap_or_default();
            let blob_id: Vec<u8> = row.try_get(1).unwrap_or_default();
            let raw_data: Vec<u8> = row.try_get(2).unwrap_or_default();
            let encoding: String = row.try_get(3).unwrap_or_else(|_| "identity".into());

            let data = if encoding == "gzip" {
                match gunzip_limited(&raw_data) {
                    Ok(decoded) => decoded,
                    Err(_) => continue,
                }
            } else {
                raw_data
            };

            let maybe_capture = match artifact_type.as_str() {
                "bidi_request" | "bidi_append" => {
                    if let Ok(req) = decode_unary_message::<ai::BidiAppendRequest>(&data, None) {
                        if let Ok((req_id, payload)) = bidi_append_payload(&req) {
                            let mut handled_inference = false;
                            let mut found = None;
                            if !payload.is_empty() {
                                if let Ok(inf_msg) =
                                    RunInferenceClientMessage::decode(payload.as_slice())
                                {
                                    if engine.is_inference_session(&req_id)
                                        || looks_like_inference_client_message(&inf_msg)
                                    {
                                        handled_inference = true;
                                        found =
                                            engine.on_inference_client_message(&req_id, &inf_msg);
                                    }
                                }
                            }
                            if handled_inference {
                                found
                            } else if let Ok(decoded) = bidi::decode(&req) {
                                engine.on_client_message(&decoded.request_id, &decoded.message)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else if let Ok(msg) =
                        decode_unary_message::<pb::AgentClientMessage>(&data, None)
                    {
                        engine.on_client_message(request_id, &msg)
                    } else {
                        None
                    }
                }
                "run_sse_request" => {
                    if let Ok(id_msg) = decode_unary_message::<pb::BidiRequestId>(&data, None) {
                        engine.on_run_sse_request(&id_msg.request_id);
                    }
                    None
                }
                "run_sse_chunk" | "response_chunk" | "upstream_response" => {
                    let mut latest = None;
                    for frame in frame_stream.push(&data).into_iter().flatten() {
                        if frame.is_end_stream() {
                            continue;
                        }
                        if let Ok(msg) = pb::AgentServerMessage::decode(frame.payload.as_slice()) {
                            if let Some(found) = engine.on_server_message(request_id, &msg) {
                                latest = Some(found);
                            }
                        }
                    }
                    latest
                }
                _ => {
                    engine.insert_blob(blob_id, data);
                    engine.try_extract(request_id)
                }
            };

            if let Some((capture_id, extracted)) = maybe_capture {
                let report = persist_capture(out_dir, prompt_dir, &capture_id, &extracted)?;
                modes_captured.insert(report.meta.mode);
                saved_ids.insert(report.capture_id);
            }
        }
    }

    pool.close().await;
    Ok(DbExtractSummary {
        traces_scanned: traces.len(),
        captures_saved: saved_ids.len(),
        modes_captured,
    })
}

async fn sqlite_table_has_column(
    pool: &SqlitePool,
    table: &str,
    column: &str,
) -> Result<bool, String> {
    let sql = format!("PRAGMA table_info({table})");
    let rows = sqlx::query(&sql)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("检查表结构 {table} 失败: {e}"))?;
    Ok(rows
        .into_iter()
        .any(|row| row.try_get::<String, _>(1).ok().as_deref() == Some(column)))
}

fn select_captures(
    index: &CaptureIndex,
    mode_filter: Option<&str>,
    capture_id: Option<&str>,
) -> Result<Vec<CaptureMeta>, String> {
    if let Some(id) = capture_id {
        let found = index
            .captures
            .iter()
            .find(|item| item.capture_id == id)
            .cloned()
            .ok_or_else(|| format!("未找到捕获 ID: {id}"))?;
        return Ok(vec![found]);
    }
    let latest = latest_by_mode(index);
    match mode_filter {
        Some("all") | None => {
            let mut ordered = Vec::new();
            for mode in ALL_MODES {
                if let Some(item) = latest.get(mode) {
                    ordered.push(item.clone());
                }
            }
            Ok(ordered)
        }
        Some(mode) => {
            if !ALL_MODES.contains(&mode) {
                return Err(format!("未知模式 {mode}，可选: {}", ALL_MODES.join(", ")));
            }
            Ok(latest.get(mode).cloned().into_iter().collect())
        }
    }
}

pub fn compare_tools(
    prompt_dir: &Path,
    mode: &str,
    captured: &[String],
) -> (Vec<String>, Vec<String>, Vec<String>) {
    if captured.is_empty() {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let local_mode = load_mode_tool_names(prompt_dir, mode).unwrap_or_default();
    let catalog = load_catalog_tool_names(prompt_dir).unwrap_or_default();
    let cap_set: BTreeSet<String> = captured.iter().cloned().collect();

    let added = cap_set.difference(&local_mode).cloned().collect();
    let removed = local_mode.difference(&cap_set).cloned().collect();
    let unknown = cap_set.difference(&catalog).cloned().collect();
    (added, removed, unknown)
}

fn load_mode_tool_names(prompt_dir: &Path, mode: &str) -> Result<BTreeSet<String>, String> {
    let path = prompt_dir.join("modes").join(format!("{mode}.json"));
    let raw = fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let val: Value =
        serde_json::from_str(&raw).map_err(|e| format!("parse {}: {e}", path.display()))?;
    let names = val
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    Ok(names)
}

fn load_catalog_tool_names(prompt_dir: &Path) -> Result<BTreeSet<String>, String> {
    let path = prompt_dir.join("tools.json");
    let raw = fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let val: Value =
        serde_json::from_str(&raw).map_err(|e| format!("parse {}: {e}", path.display()))?;
    let names = val
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            item.pointer("/function/name")
                .and_then(Value::as_str)
                .or_else(|| item.get("name").and_then(Value::as_str))
        })
        .map(str::to_string)
        .collect();
    Ok(names)
}

fn read_local_text(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    Some(ensure_trailing_newline(&normalize_line_endings(&raw)))
}

fn with_newline(mut bytes: Vec<u8>) -> Vec<u8> {
    if !bytes.ends_with(b"\n") {
        bytes.push(b'\n');
    }
    bytes
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("rename {}: {e}", path.display()))?;
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("create staging dir {}: {e}", dst.display()))?;
    for entry in fs::read_dir(src).map_err(|e| format!("read {}: {e}", src.display()))? {
        let entry = entry.map_err(|e| format!("read dir entry: {e}"))?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path).map_err(|e| {
                format!("copy {} -> {}: {e}", src_path.display(), dst_path.display())
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::normalize::{normalize_runtime_template, normalize_system_prompt};

    fn repo_prompt_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("prompt/cursor")
    }

    #[test]
    fn persist_diff_and_apply_validates_with_prompt_assets() {
        let work = tempfile::tempdir().unwrap();
        let out_dir = work.path().join("captures");
        let prompt_copy = work.path().join("prompt_cursor");
        copy_dir_recursive(&repo_prompt_dir(), &prompt_copy).unwrap();

        let sys_raw =
            "You are an AI coding assistant, powered by Claude 5. You operate in Cursor.\nUpdated line.\n";
        let rt_raw = "<system_reminder>\nYou are now in Ask mode.\n</system_reminder>\n<timestamp>2026-12-12 01:00:00</timestamp>\n<user_query>\nping\n</user_query>\n";
        let extracted = ExtractedCapture {
            request_id: "req-1".into(),
            conversation_id: Some("conv-1".into()),
            source: "test".into(),
            captured_at: "2026-12-12T18:00:00Z".into(),
            mode: "ask".into(),
            mode_inferred: false,
            agent_mode_raw: Some(2),
            subagent_type_name: None,
            action_kind: Some("user_message".into()),
            model_id: Some("claude-5".into()),
            display_name: Some("Claude 5".into()),
            harness: None,
            system_raw: sys_raw.into(),
            system_norm: normalize_system_prompt(sys_raw),
            system_sha256: "abc".into(),
            request_context_raw: Some("<user_info>\nOS: win\n</user_info>\n".into()),
            request_context_xml_tags: vec!["user_info".into()],
            runtime_raw: Some(rt_raw.into()),
            runtime_norm: Some(normalize_runtime_template(rt_raw, None)),
            runtime_sha256: Some("def".into()),
            root_messages: Vec::new(),
            missing_blob_ids: Vec::new(),
            allowed_tool_names: vec!["Read".into(), "Grep".into(), "BrandNewFutureTool".into()],
            observed_exec_tools: vec!["ReadArgs".into()],
            pending_tool_contracts: Value::Object(Default::default()),
            tools_full: Vec::new(),
            provider_defined_tools: Vec::new(),
            accepted_unadvertised_tool_names: Vec::new(),
            context_usage: None,
            fingerprint: "fp1".into(),
        };

        let report = persist_capture(&out_dir, &prompt_copy, "cap_ask_1", &extracted).unwrap();
        assert!(report.prompt_changed);
        assert_eq!(report.unknown_catalog_tools, vec!["BrandNewFutureTool"]);

        let status = format_status(&out_dir, &prompt_copy).unwrap();
        assert!(status.contains("ask"));
        assert!(status.contains("cap_ask_1"));

        let diff = format_diff(&out_dir, &prompt_copy, Some("ask"), None, "all", false).unwrap();
        assert!(diff.contains("Updated line."));

        let dry = apply_captures(
            &out_dir,
            &prompt_copy,
            &ApplyOptions {
                mode_filter: Some("ask".into()),
                capture_id: None,
                apply_runtime: true,
                apply_modes: true,
                dry_run: true,
            },
        )
        .unwrap();
        assert!(!dry.written_files.is_empty());
        assert_eq!(
            dry.unknown_catalog_tools.get("ask"),
            Some(&vec!["BrandNewFutureTool".to_string()])
        );

        let applied = apply_captures(
            &out_dir,
            &prompt_copy,
            &ApplyOptions {
                mode_filter: Some("ask".into()),
                capture_id: None,
                apply_runtime: true,
                apply_modes: true,
                dry_run: false,
            },
        )
        .unwrap();
        assert_eq!(applied.applied_modes, vec!["ask"]);
        let loaded = PromptAssets::load(&prompt_copy).unwrap();
        assert!(loaded
            .mode(cursor_server::cursor::prompting::Mode::Ask)
            .prompt
            .contains("Updated line."));
    }
}
