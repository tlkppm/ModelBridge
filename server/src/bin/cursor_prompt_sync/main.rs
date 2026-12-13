mod extractor;
mod frames;
mod inference;
mod normalize;
mod proxy;
mod storage;

use std::{
    env,
    path::{Path, PathBuf},
    process::ExitCode,
};

use cursor_server::config::managed_data_dir;

use crate::{
    proxy::{run_capture, CaptureOptions, UpstreamProxyMode},
    storage::{
        apply_captures, extract_from_db, format_diff, format_status, ApplyOptions, ALL_MODES,
    },
};

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_help();
        return ExitCode::SUCCESS;
    }

    let result = match args[0].as_str() {
        "capture" => cmd_capture(&args[1..]).await,
        "extract-db" => cmd_extract_db(&args[1..]).await,
        "status" => cmd_status(&args[1..]),
        "diff" => cmd_diff(&args[1..]),
        "apply" => cmd_apply(&args[1..]),
        other => Err(format!(
            "未知子命令: {other}\n运行 cursor-prompt-sync --help 查看可用命令。"
        )),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("[ERR] {error}");
            ExitCode::FAILURE
        }
    }
}

async fn cmd_capture(args: &[String]) -> Result<(), String> {
    let mut requested_port: Option<u16> = None;
    let mut out_dir = default_out_dir();
    let mut prompt_dir = default_prompt_dir();
    let mut ca_dir: Option<PathBuf> = None;
    let mut upstream_proxy = UpstreamProxyMode::Auto;
    let mut manage_settings = true;
    let mut force_settings = false;
    let mut keep_http2 = false;

    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(());
            }
            "--port" => {
                let raw = next_value(args, &mut idx, "--port")?;
                requested_port = Some(
                    raw.parse::<u16>()
                        .map_err(|_| format!("无效端口号: {raw}"))?,
                );
            }
            "--out" => {
                out_dir = PathBuf::from(next_value(args, &mut idx, "--out")?);
            }
            "--prompt-dir" => {
                prompt_dir = PathBuf::from(next_value(args, &mut idx, "--prompt-dir")?);
            }
            "--ca-dir" => {
                ca_dir = Some(PathBuf::from(next_value(args, &mut idx, "--ca-dir")?));
            }
            "--upstream-proxy" => {
                upstream_proxy =
                    UpstreamProxyMode::Custom(next_value(args, &mut idx, "--upstream-proxy")?);
            }
            "--no-upstream-proxy" => {
                upstream_proxy = UpstreamProxyMode::Direct;
            }
            "--no-settings" => {
                manage_settings = false;
            }
            "--force-settings" => {
                force_settings = true;
            }
            "--keep-http2" => {
                keep_http2 = true;
            }
            other => return Err(format!("capture 未知参数: {other}")),
        }
        idx += 1;
    }

    run_capture(CaptureOptions {
        requested_port,
        out_dir,
        prompt_dir,
        ca_dir,
        upstream_proxy,
        manage_settings,
        force_settings,
        keep_http2,
    })
    .await
}

async fn cmd_extract_db(args: &[String]) -> Result<(), String> {
    let mut db_path = default_db_path()?;
    let mut out_dir = default_out_dir();
    let mut prompt_dir = default_prompt_dir();
    let mut route = "cursor_official".to_string();

    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(());
            }
            "--db" => {
                db_path = PathBuf::from(next_value(args, &mut idx, "--db")?);
            }
            "--out" => {
                out_dir = PathBuf::from(next_value(args, &mut idx, "--out")?);
            }
            "--prompt-dir" => {
                prompt_dir = PathBuf::from(next_value(args, &mut idx, "--prompt-dir")?);
            }
            "--route" => {
                route = next_value(args, &mut idx, "--route")?;
                if !matches!(route.as_str(), "all" | "cursor_official" | "local_byok") {
                    return Err(format!(
                        "无效 --route 值: {route}，可选: cursor_official, local_byok, all"
                    ));
                }
            }
            other => return Err(format!("extract-db 未知参数: {other}")),
        }
        idx += 1;
    }

    let summary = extract_from_db(&db_path, &out_dir, &prompt_dir, &route).await?;
    println!(
        "[OK] 已扫描数据库 {} (route={}): 轨迹 {} 条，提取保存 {} 条，覆盖模式 {:?}",
        db_path.display(),
        route,
        summary.traces_scanned,
        summary.captures_saved,
        summary.modes_captured
    );
    Ok(())
}

fn cmd_status(args: &[String]) -> Result<(), String> {
    let mut out_dir = default_out_dir();
    let mut prompt_dir = default_prompt_dir();

    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(());
            }
            "--out" => {
                out_dir = PathBuf::from(next_value(args, &mut idx, "--out")?);
            }
            "--prompt-dir" => {
                prompt_dir = PathBuf::from(next_value(args, &mut idx, "--prompt-dir")?);
            }
            other => return Err(format!("status 未知参数: {other}")),
        }
        idx += 1;
    }

    let table = format_status(&out_dir, &prompt_dir)?;
    println!("{table}");
    Ok(())
}

fn cmd_diff(args: &[String]) -> Result<(), String> {
    let mut out_dir = default_out_dir();
    let mut prompt_dir = default_prompt_dir();
    let mut mode: Option<String> = None;
    let mut capture_id: Option<String> = None;
    let mut file_filter = "all".to_string();
    let mut raw_mode = false;

    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(());
            }
            "--out" => {
                out_dir = PathBuf::from(next_value(args, &mut idx, "--out")?);
            }
            "--prompt-dir" => {
                prompt_dir = PathBuf::from(next_value(args, &mut idx, "--prompt-dir")?);
            }
            "--mode" => {
                mode = Some(next_value(args, &mut idx, "--mode")?);
            }
            "--capture" => {
                capture_id = Some(next_value(args, &mut idx, "--capture")?);
            }
            "--file" => {
                file_filter = next_value(args, &mut idx, "--file")?;
                if !matches!(file_filter.as_str(), "all" | "prompt" | "runtime" | "tools") {
                    return Err(format!(
                        "无效 --file 值: {file_filter}，可选: all, prompt, runtime, tools"
                    ));
                }
            }
            "--raw" => {
                raw_mode = true;
            }
            other => return Err(format!("diff 未知参数: {other}")),
        }
        idx += 1;
    }

    let output = format_diff(
        &out_dir,
        &prompt_dir,
        mode.as_deref(),
        capture_id.as_deref(),
        &file_filter,
        raw_mode,
    )?;
    println!("{output}");
    Ok(())
}

fn cmd_apply(args: &[String]) -> Result<(), String> {
    let mut out_dir = default_out_dir();
    let mut prompt_dir = default_prompt_dir();
    let mut mode: Option<String> = None;
    let mut capture_id: Option<String> = None;
    let mut apply_runtime = true;
    let mut apply_modes = false;
    let mut dry_run = false;

    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(());
            }
            "--out" => {
                out_dir = PathBuf::from(next_value(args, &mut idx, "--out")?);
            }
            "--prompt-dir" => {
                prompt_dir = PathBuf::from(next_value(args, &mut idx, "--prompt-dir")?);
            }
            "--mode" => {
                mode = Some(next_value(args, &mut idx, "--mode")?);
            }
            "--capture" => {
                capture_id = Some(next_value(args, &mut idx, "--capture")?);
            }
            "--skip-runtime" => {
                apply_runtime = false;
            }
            "--apply-modes" => {
                apply_modes = true;
            }
            "--dry-run" => {
                dry_run = true;
            }
            other => return Err(format!("apply 未知参数: {other}")),
        }
        idx += 1;
    }

    if mode.is_none() && capture_id.is_none() {
        return Err(format!(
            "apply 需要显式指定 --mode <all|{}> 或 --capture <id>",
            ALL_MODES.join("|")
        ));
    }

    let outcome = apply_captures(
        &out_dir,
        &prompt_dir,
        &ApplyOptions {
            mode_filter: mode,
            capture_id,
            apply_runtime,
            apply_modes,
            dry_run,
        },
    )?;

    if dry_run {
        println!(
            "[OK] dry-run 校验通过 (模式: {}，PromptAssets::load 全部合法)，不会修改文件:",
            outcome.applied_modes.join(", ")
        );
    } else {
        println!(
            "[OK] 校验通过并已同步以下文件 (模式: {}):",
            outcome.applied_modes.join(", ")
        );
    }
    if outcome.written_files.is_empty() {
        println!("  (无文件内容变更)");
    } else {
        for path in &outcome.written_files {
            println!("  - {}", path.display());
        }
    }
    for note in &outcome.skipped_notes {
        println!("  [INFO] {note}");
    }
    for (mode_name, tools) in &outcome.unknown_catalog_tools {
        println!(
            "  [WARN] 模式 {mode_name} 捕获到尚未在 tools.json 中定义的工具，写回 modes/{mode_name}.json 时已跳过: {:?}",
            tools
        );
    }
    Ok(())
}

fn next_value(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| format!("参数 {flag} 缺少取值"))
}

fn default_out_dir() -> PathBuf {
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("server/prompt/cursor").is_dir() {
        return cwd.join("target/cursor-prompt-captures");
    }
    if cwd.join("prompt/cursor").is_dir() {
        return cwd.join("../target/cursor-prompt-captures");
    }
    cwd.join("target/cursor-prompt-captures")
}

fn default_prompt_dir() -> PathBuf {
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let candidates = [
        cwd.join("server/prompt/cursor"),
        cwd.join("prompt/cursor"),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("prompt/cursor"),
    ];
    for candidate in candidates {
        if candidate.is_dir() {
            return candidate;
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("prompt/cursor")
}

fn default_db_path() -> Result<PathBuf, String> {
    Ok(managed_data_dir()
        .map_err(|e| format!("无法解析数据目录: {e}"))?
        .join("cursor-byok.db"))
}

fn print_help() {
    println!("cursor-prompt-sync - Cursor 官方上游提示词抓包、对比与同步工具");
    println!();
    println!("用法:");
    println!("  cursor-prompt-sync capture [选项]      启动本地抓包代理并实时提取上游提示词");
    println!("  cursor-prompt-sync extract-db [选项]   只读扫描 PrismGate 数据库中的历史轨迹");
    println!("  cursor-prompt-sync status [选项]       查看 7 个模式的捕获进度与差异概览");
    println!(
        "  cursor-prompt-sync diff [选项]         查看捕获结果与本地 server/prompt/cursor 的 diff"
    );
    println!(
        "  cursor-prompt-sync apply [选项]        经 PromptAssets::load 校验后写回本地提示词目录"
    );
    println!();
    println!("capture 常用选项:");
    println!("  --port <PORT>            代理监听端口 (默认 15729，被占用则自动选随机端口)");
    println!("  --out <DIR>              捕获结果输出目录 (默认 target/cursor-prompt-captures)");
    println!("  --prompt-dir <DIR>       本地提示词目录 (默认自动定位 server/prompt/cursor)");
    println!("  --ca-dir <DIR>           CA 证书目录 (默认 ~/.cursor-byok-v3/ca)");
    println!("  --upstream-proxy <URL>   指定上游代理地址 (默认自动复用系统/环境/PrismGate 代理)");
    println!("  --no-upstream-proxy      强制直连上游，忽略系统代理");
    println!("  --no-settings            不自动修改 Cursor settings.json");
    println!("  --force-settings         强制覆盖 Cursor settings.json 中已有的本地代理配置");
    println!("  --keep-http2             不对 GetServerConfig 执行 http2_config=1 降级补丁");
    println!();
    println!("extract-db 常用选项:");
    println!(
        "  --db <PATH>              SQLite 数据库路径 (默认 ~/.cursor-byok-v3/cursor-byok.db)"
    );
    println!("  --route <MODE>           过滤路由: cursor_official (默认) | local_byok | all");
    println!();
    println!("diff 常用选项:");
    println!("  --mode <MODE>            指定模式 (agent|ask|plan|debug|multitask|subagent|compaction|all)");
    println!("  --capture <ID>           指定单次捕获 ID");
    println!("  --file <KIND>            查看范围: all (默认) | prompt | runtime | tools");
    println!("  --raw                    对比未归一化的原始 system_raw.md / runtime_raw.md");
    println!();
    println!("apply 常用选项:");
    println!("  --mode <MODE|all>        应用指定模式或全部已捕获模式的最新结果");
    println!("  --capture <ID>           应用指定捕获 ID");
    println!("  --skip-runtime           仅同步 prompt.md，跳过 runtime.md");
    println!("  --apply-modes            同时将 allowedToolNames 同步到 modes/<mode>.json");
    println!("  --dry-run                仅在临时目录运行 PromptAssets::load 校验，不改写本地文件");
}
