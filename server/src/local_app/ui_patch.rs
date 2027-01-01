use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    net::SocketAddr,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine};
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::{config::managed_data_dir, Error, Result};

const PATCH_MARKER: &str = "__PRISMGATE_UI_PATCH_V6__";
const LEGACY_PATCH_MARKERS: [&str; 5] = [
    "__PRISMGATE_UI_PATCH_V5__",
    "__PRISMGATE_UI_PATCH_V4__",
    "__PRISMGATE_UI_PATCH_V3__",
    "__PRISMGATE_UI_PATCH_V2__",
    "__PRISMGATE_UI_PATCH_V1__",
];
const WORKBENCH_REL_PATH: &str = "out/vs/workbench/workbench.desktop.main.js";
const GLASS_WORKBENCH_REL_PATH: &str = "out/vs/workbench/workbench.glass.main.js";
const AGENT_HOST_DAEMON_REL_PATH: &str =
    "extensions/cursor-agent-host/dist/agent-host-daemon/dist/bin/daemon.cjs";
const PRODUCT_JSON_NAME: &str = "product.json";
const CHECKSUM_KEY: &str = "vs/workbench/workbench.desktop.main.js";
const MANIFEST_NAME: &str = "manifest.json";
const TAIL_SCAN_BYTES: u64 = 65_536;

const MOLTEN_INDEX_HTML_REL: &str = "molten/dist/renderer/index.html";
const MOLTEN_POPOUT_HTML_REL: &str = "molten/dist/renderer/popout-chat-window.html";
const MOLTEN_ASSETS_REL: &str = "molten/dist/renderer/assets";

static PATCH_IO_LOCK: Mutex<Option<PathBuf>> = Mutex::new(None);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PatchManifest {
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    product_version: Option<String>,
    #[serde(default)]
    product_commit: Option<String>,
    #[serde(default)]
    patch_marker: Option<String>,
    #[serde(default)]
    patched_workbench_checksum: Option<String>,
    #[serde(default)]
    unmatched_workbenches: BTreeMap<String, (u64, std::time::SystemTime)>,
    #[serde(default)]
    api_base: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct ProductMeta {
    version: Option<String>,
    commit: Option<String>,
    workbench_checksum: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiPatchOutcome {
    pub app_dir: PathBuf,
    pub applied_hooks: usize,
}

#[derive(Clone, Debug, Default)]
struct PatchReport {
    matched: Vec<&'static str>,
    missed: Vec<&'static str>,
}

impl PatchReport {
    fn record(&mut self, name: &'static str, ok: bool) {
        if ok {
            self.matched.push(name);
        } else {
            self.missed.push(name);
        }
    }

    fn matched_count(&self) -> usize {
        self.matched.len()
    }
}

struct WorkbenchRegexes {
    split: Regex,
    cursor_only_bar: Regex,
    group: Regex,
    footer: Regex,
    about_card: Regex,
    about_copy: Regex,
    about_update: Regex,
    cmd_update: Regex,
    native_about: Regex,
}

struct MoltenRegexes {
    csp: Regex,
    react_call: Regex,
    jsx_call: Regex,
    sv_split_auto: Regex,
    sv_split_named: Regex,
    sv_cursor_only: Regex,
    sv_group: Regex,
    pu_chart: Regex,
    about_copy: Regex,
    about_ref: Regex,
    about_date: Regex,
    about_body: Regex,
    about_preload: Regex,
    about_update: Regex,
    global_update: Regex,
}

struct DaemonRegexes {
    bg_completion_context: Regex,
    missing_image_blob: Regex,
}

fn workbench_regexes() -> &'static WorkbenchRegexes {
    static RE: OnceLock<WorkbenchRegexes> = OnceLock::new();
    RE.get_or_init(|| {
        const ID: &str = r"[A-Za-z_$][A-Za-z0-9_$]*";
        WorkbenchRegexes {
            split: Regex::new(&format!(
                r#"(?P<lhs>{ID})=(?P<cond>{ID})&&(?P<mode>{ID})==="split"\?(?P<jsxs>{ID})\((?P<frag>{ID}),\{{children:\[(?P<jsx1>{ID})\((?P<bar1>{ID}),\{{description:(?P<d1>{ID}),footnote:(?P<f1>{ID}),percentage:(?P<p1>{ID}),title:(?P<t1>{ID})\}}\),(?P<jsx2>{ID})\((?P<bar2>{ID}),\{{(?P<d2>description:{ID},)?footnote:(?P<f2>{ID}),muted:!0,percentage:(?P<p2>{ID}),title:(?P<t2>{ID})\}}\)\]\}}\):null"#
            ))
            .expect("valid split regex"),
            cursor_only_bar: Regex::new(&format!(
                r#"==="cursorModelsOnly"\?(?P<jsx>{ID})\((?P<bar>{ID}),\{{description:{ID},(?:footnote:{ID},)?percentage:{ID},title:{ID}\}}\):null"#
            ))
            .expect("valid cursor_only_bar regex"),
            group: Regex::new(&format!(
                r#"(?P<out>{ID})=(?P<jsxs>{ID})\((?P<ns>{ID})\.Group,\{{accessibleLabel:(?P<label>{ID}),variant:"tinted",children:\[(?P<children>{ID}(?:,{ID})*)\]\}}\)"#
            ))
            .expect("valid group regex"),
            footer: Regex::new(&format!(
                r#"{ID}\("div",\{{className:"(?P<div_cls>[^"]*)",children:\["View more advanced analytics in the"," ",(?P<jsx>{ID})\("a",\{{className:"(?P<a_cls>[^"]*)",href:(?P<href>{ID}),onClick:(?P<on_open>{ID})\((?P<href2>{ID})\),children:"web dashboard"\}}\),"\."\]\}}\)"#
            ))
            .expect("valid footer regex"),
            about_card: Regex::new(&format!(
                r#"(?P<head>(?P<info>{ID})\.date\?(?P<jsx>{ID})\({ID},\{{clipboardService:(?P<clip>{ID}),[^{{}};]{{0,320}}?copyValue:(?P<info2>{ID})\.date,[^;]{{0,512}}?\}}\):null)(?P<tail>\]\}}\))"#
            ))
            .expect("valid about_card regex"),
            about_copy: Regex::new(&format!(
                r#"(?P<pre>{ID}={ID}\(\(\)=>\{{(?P<clip>{ID})\.writeText\()(?P<copy>(?P<info>{ID})\.copyText)(?P<post>\),(?P<close>{ID})\(\)\}},\[(?P<clip2>{ID}),(?P<info2>{ID})\.copyText,(?P<close2>{ID})\]\))"#
            ))
            .expect("valid about_copy regex"),
            about_update: Regex::new(&format!(
                r#"(?P<pre>const {ID}={ID}\(\(\)=>\{{)(?P<body>(?P<cmd>{ID})\.executeCommand\("update\.checkForUpdate"\)\.catch\({ID}\)\}},\[(?P<cmd2>{ID})\]\))"#
            ))
            .expect("valid about_update regex"),
            cmd_update: Regex::new(&format!(
                r#"(?P<pre>id:"update\.checkForUpdate",title:.{{0,260}}?\}}\)\}}async run\((?P<arg>{ID})\)\{{)(?P<body>return (?P<arg2>{ID})\.get\({ID}\)\.checkForUpdates\(!0\)\}})"#
            ))
            .expect("valid cmd_update regex"),
            native_about: Regex::new(&format!(
                r#"(?s)async showNativeAboutMessageBox\((?P<info>{ID}),(?P<detail>{ID})\)\{{const\{{response:(?P<resp>{ID})\}}=await this\.nativeHostService\.showMessageBox\(\{{(?P<before_detail>type:"info",message:(?P<info2>{ID})\.productName,detail:`\r?\n\$\{{)(?P<detail2>{ID})(?P<mid>\}}`[^}}]+?\}}\);(?P<resp2>{ID})===0&&await this\.clipboardService\.writeText\()(?P<copy>(?P<info3>{ID})\.copyText)(?P<end>\)\}})"#
            ))
            .expect("valid native_about regex"),
        }
    })
}

fn molten_regexes() -> &'static MoltenRegexes {
    static RE: OnceLock<MoltenRegexes> = OnceLock::new();
    RE.get_or_init(|| {
        const ID: &str = r"[A-Za-z_$][A-Za-z0-9_$]*";
        const Q: &str = r#"[`"']"#;
        MoltenRegexes {
            csp: Regex::new(r#"connect-src\s+(?P<dirs>[^";]+);"#).expect("valid csp regex"),
            react_call: Regex::new(&format!(
                r#"\(0,(?P<mod>{ID})\.(?:useState|useEffect|useRef|useId|useMemo|useCallback|useContext|createContext|memo|forwardRef)\)"#
            ))
            .expect("valid react_call regex"),
            jsx_call: Regex::new(&format!(r#"\(0,(?P<mod>{ID})\.(?:jsx|jsxs)\)"#))
                .expect("valid jsx_call regex"),
            sv_split_auto: Regex::new(&format!(
                r#"(?P<pre>case{Q}split{Q}:.{{0,260}}?\(0,(?P<jsx>{ID})\.jsx\)\((?P<bar>{ID}),\{{description:(?P<n>{ID})\.auto\.description,)footnote:(?P<n2>{ID})\.auto\.footnote(?P<post>,percentage:(?P<n3>{ID})\.auto\.percent,title:(?P<n4>{ID})\.auto\.label\}}\))"#
            ))
            .expect("valid sv_split_auto regex"),
            sv_split_named: Regex::new(&format!(
                r#"(?P<pre>\(0,{ID}\.jsx\)\({ID},\{{description:(?P<n>{ID})\.named\.description,)footnote:(?P<n2>{ID})\.named\.footnote(?P<post>,muted:!0,percentage:(?P<n3>{ID})\.named\.percent,title:(?P<n4>{ID})\.named\.label\}}\))"#
            ))
            .expect("valid sv_split_named regex"),
            sv_cursor_only: Regex::new(&format!(
                r#"(?P<pre>case{Q}cursorModelsOnly{Q}:.{{0,260}}?\(0,(?P<jsx>{ID})\.jsx\)\((?P<bar>{ID}),\{{description:(?P<n>{ID})\.auto\.description,)footnote:(?P<n2>{ID})\.auto\.footnote(?P<post>,percentage:(?P<n3>{ID})\.auto\.percent,title:(?P<n4>{ID})\.auto\.label\}}\))"#
            ))
            .expect("valid sv_cursor_only regex"),
            sv_group: Regex::new(&format!(
                r#"(?P<lhs>{ID})=\(0,(?P<jsx>{ID})\.jsx\)\((?P<body_ns>{ID})\.Body,\{{background:{Q}elevated{Q},children:\(0,(?P<jsx2>{ID})\.jsx\)\((?P<group_ns>{ID})\.Group,\{{accessibleLabel:(?P<label>{ID}),children:(?P<child>{ID})\}}\)\}}\)"#
            ))
            .expect("valid sv_group regex"),
            pu_chart: Regex::new(&format!(
                r#"\(0,(?P<jsx>{ID})\.jsx\)\({Q}div{Q},\{{\.\.\.(?P<props>{ID}),children:\(0,{ID}\.jsx\)\({ID},\{{components:\{{0:\(0,{ID}\.jsx\)\((?P<link>{ID}),\{{url:`\$\{{{ID}\}}/dashboard/analytics`\}}\)\}},id:{Q}View more advanced analytics in the <0>web dashboard</0>\.{Q}\}}\)\}}\)"#
            ))
            .expect("valid pu_chart regex"),
            about_copy: Regex::new(&format!(
                r#"(?P<pre>{ID}=\(\)=>\{{(?P<main>{ID})\.moltenShell\.writeClipboardText\(\{{text:)(?P<copy>{ID}\.copyText)(?P<post>\}}\),(?P<close>{ID})\(\)\}})"#
            ))
            .expect("valid about_copy regex"),
            about_ref: Regex::new(&format!(
                r#"ref:(?P<ref>{ID}),\.\.\.{ID},"aria-labelledby":{ID},"data-component":{Q}molten-about{Q}"#
            ))
            .expect("valid about_ref regex"),
            about_date: Regex::new(&format!(r#"copyValue:{ID}\.date,main:{ID},children:"#))
                .expect("valid about_date regex"),
            about_body: Regex::new(&format!(
                r#"(?P<lhs>{ID})=\(0,(?P<jsx>{ID})\.jsxs\)\({Q}div{Q},\{{\.\.\.(?P<props>{ID}),children:\[(?P<c1>{ID}),(?P<c2>{ID}),(?P<c3>{ID})\]\}}\)"#
            ))
            .expect("valid about_body regex"),
            about_preload: Regex::new(&format!(
                r#"let (?P<n>{ID})=await (?P<t>{ID})\.moltenAbout\.describeAbout\(\),(?P<r>{ID})=await (?P<t2>{ID})\.moltenAbout\.armAboutOpen\(\);"#
            ))
            .expect("valid about_preload regex"),
            about_update: Regex::new(&format!(
                r#"case{Q}check{Q}:(?P<upd>{ID})\.runUpdateAction\(\);return;"#
            ))
            .expect("valid about_update regex"),
            global_update: Regex::new(&format!(
                r#"(?P<pre>function {ID}\(\)\{{)(?P<body>window\.moltenUpdate\.runUpdateAction\(\)\}})"#
            ))
            .expect("valid global_update regex"),
        }
    })
}

fn daemon_regexes() -> &'static DaemonRegexes {
    static RE: OnceLock<DaemonRegexes> = OnceLock::new();
    RE.get_or_init(|| {
        const ID: &str = r"[A-Za-z_$][A-Za-z0-9_$]*";
        DaemonRegexes {
            bg_completion_context: Regex::new(&format!(
                r#"selectedContext\s*:\s*(?P<src>{ID})\s*\?\.\s*selectedContext\s*\?\s*(?P<fn>{ID})\s*\(\s*(?P<src2>{ID})\s*\.\s*selectedContext\s*,\s*(?P<cap>{ID})\s*\.\s*UNSAFE_ALWAYS_ALLOWED\s*\)\s*:\s*new\s+(?P<cls>{ID})\s*,\s*mode\s*:\s*(?P<mode>{ID})\s*,\s*isSimulatedMsg\s*:\s*true\s*,\s*simulatedMsgReason\s*:\s*(?P<reason>{ID})\s*\.\s*BACKGROUND_TASK_COMPLETION"#
            ))
            .expect("valid bg_completion_context regex"),
            missing_image_blob: Regex::new(&format!(
                r#"else\s+if\s*\(\s*(?P<img>{ID})\s*\.\s*dataOrBlobId\s*\?\.\s*case\s*===\s*"blobId"\s*\)\s*\{{\s*if\s*\(\s*(?P<bid>{ID})\s*=\s*(?P<img2>{ID})\s*\.\s*dataOrBlobId\s*\.\s*value\s*,\s*(?P<data>{ID})\s*=\s*await\s+(?P<store>{ID})\s*\.\s*getBlob\s*\(\s*(?P<ctx>{ID})\s*,\s*(?P<bid2>{ID})\s*\)\s*,\s*!\s*(?P<data2>{ID})\s*\)\s*throw\s+new\s+Error\s*\(\s*"Image not found"\s*\)\s*;\s*(?P<proc>{ID})\s*=\s*(?P<img3>{ID})\s*\}}"#
            ))
            .expect("valid missing_image_blob regex"),
        }
    })
}

pub fn ensure_applied(backend_addr: SocketAddr) -> Result<Option<UiPatchOutcome>> {
    apply_if_active(backend_addr, true, None)
}

pub fn ensure_applied_if_needed(backend_addr: SocketAddr) -> Result<Option<UiPatchOutcome>> {
    apply_if_active(backend_addr, false, None)
}

pub(super) fn apply_if_active(
    backend_addr: SocketAddr,
    force: bool,
    cancel: Option<&CancellationToken>,
) -> Result<Option<UiPatchOutcome>> {
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Ok(None);
    }
    let Some(app_dir) = resolve_app_dir(None, || candidate_cursor_app_dirs(false, cancel)) else {
        tracing::debug!("Cursor installation directory not found; skipping UI patch");
        return Ok(None);
    };
    let mut last_dir = PATCH_IO_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Ok(None);
    }
    *last_dir = Some(app_dir.clone());
    let api_base = format!("http://{backend_addr}/__byok-api__");
    if !force {
        if !needs_reapply(&app_dir, &api_base)? {
            return Ok(None);
        }
        tracing::info!(
            app_dir = %app_dir.display(),
            "detected Grok Build update or unpatched surface; re-applying PrismGate UI patch"
        );
    }
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Ok(None);
    }
    apply_to_app_dir(&app_dir, &api_base).map(Some)
}

pub fn restore_if_patched() -> Result<bool> {
    restore(false)
}

pub(super) fn restore(shutdown: bool) -> Result<bool> {
    let started = std::time::Instant::now();
    let last_dir = PATCH_IO_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let lock_ms = started.elapsed().as_millis();
    if !backup_dir()?.try_exists()? {
        return Ok(false);
    }
    let app_dir = resolve_app_dir(last_dir.as_deref(), || {
        candidate_cursor_app_dirs(shutdown, None)
    });
    tracing::info!(
        lock_ms,
        cached = app_dir.is_some() && app_dir.as_ref() == last_dir.as_ref(),
        found = app_dir.is_some(),
        elapsed_ms = started.elapsed().as_millis(),
        "UI patch restore lookup finished"
    );
    let Some(app_dir) = app_dir else {
        return Ok(false);
    };
    restore_app_dir(&app_dir)
}

fn backup_dir() -> Result<PathBuf> {
    Ok(managed_data_dir()?.join("ui-patch").join("backup"))
}

fn app_backup_root(app_dir: &Path) -> Result<PathBuf> {
    let digest = Sha256::digest(app_dir.to_string_lossy().as_bytes());
    let key = digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(backup_dir()?.join(key))
}

fn backup_file_path(root: &Path, rel_path: &str) -> PathBuf {
    if rel_path == WORKBENCH_REL_PATH {
        return root.join("workbench.desktop.main.js");
    }
    if rel_path == PRODUCT_JSON_NAME {
        return root.join(PRODUCT_JSON_NAME);
    }
    let mut path = root.join("files");
    for seg in rel_path.split('/') {
        if !seg.is_empty() {
            path.push(seg);
        }
    }
    path
}

fn has_any_marker(text: &str) -> bool {
    text.contains(PATCH_MARKER)
        || LEGACY_PATCH_MARKERS
            .iter()
            .any(|marker| text.contains(marker))
}

fn read_file_tail(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let start = meta.len().saturating_sub(TAIL_SCAN_BYTES);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn file_tail_contains(path: &Path, needle: &str) -> bool {
    read_file_tail(path).is_some_and(|tail| tail.contains(needle))
}

fn file_has_any_marker(path: &Path) -> bool {
    read_file_tail(path).is_some_and(|tail| has_any_marker(&tail))
}

fn extract_product_meta(product_json: &str) -> ProductMeta {
    let Ok(root) = serde_json::from_str::<Value>(product_json) else {
        return ProductMeta::default();
    };
    ProductMeta {
        version: root
            .get("version")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        commit: root
            .get("commit")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        workbench_checksum: root
            .get("checksums")
            .and_then(|value| value.get(CHECKSUM_KEY))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
    }
}

fn needs_reapply(app_dir: &Path, api_base: &str) -> Result<bool> {
    let backup_root = app_backup_root(app_dir)?;
    needs_reapply_with_backup(app_dir, &backup_root, api_base)
}

fn file_revision(path: &Path) -> Result<(u64, std::time::SystemTime)> {
    let metadata = fs::metadata(path)?;
    Ok((metadata.len(), metadata.modified()?))
}

fn needs_reapply_with_backup(app_dir: &Path, backup_root: &Path, api_base: &str) -> Result<bool> {
    let workbench_path = app_dir.join(WORKBENCH_REL_PATH);
    let product_path = app_dir.join(PRODUCT_JSON_NAME);
    if !workbench_path.is_file() || !product_path.is_file() {
        return Ok(false);
    }
    let manifest = read_manifest(backup_root);
    if manifest.patch_marker.as_deref() != Some(PATCH_MARKER)
        || manifest.api_base.as_deref() != Some(api_base)
    {
        return Ok(true);
    }

    let product_raw = fs::read_to_string(&product_path)?;
    let meta = extract_product_meta(&product_raw);
    if meta.version != manifest.product_version
        || meta.commit != manifest.product_commit
        || meta.workbench_checksum != manifest.patched_workbench_checksum
    {
        return Ok(true);
    }

    for rel in [WORKBENCH_REL_PATH, GLASS_WORKBENCH_REL_PATH] {
        let path = app_dir.join(rel);
        if let Some(revision) = manifest.unmatched_workbenches.get(rel) {
            if !path.is_file() || file_revision(&path)? != *revision {
                return Ok(true);
            }
        } else if path.is_file() && !file_tail_contains(&path, PATCH_MARKER) {
            return Ok(true);
        }
    }

    let daemon_path = app_dir.join(AGENT_HOST_DAEMON_REL_PATH);
    if daemon_path.is_file() && !file_tail_contains(&daemon_path, PATCH_MARKER) {
        return Ok(true);
    }

    let tracked: BTreeSet<&str> = manifest.files.iter().map(String::as_str).collect();
    for html_rel in [MOLTEN_INDEX_HTML_REL, MOLTEN_POPOUT_HTML_REL] {
        let html_path = app_dir.join(html_rel);
        if html_path.is_file() && !file_tail_contains(&html_path, PATCH_MARKER) {
            return Ok(true);
        }
    }

    for prefix in [
        "settings-view-",
        "personal-usage-",
        "about-window-",
        "startup-shared-",
    ] {
        if let Some(rel) = find_molten_asset(app_dir, prefix, None) {
            if !tracked.contains(rel.as_str())
                || !file_tail_contains(&app_dir.join(&rel), PATCH_MARKER)
            {
                return Ok(true);
            }
        }
    }

    Ok(false)
}

fn read_pristine(
    app_dir: &Path,
    backup_root: &Path,
    rel_path: &str,
) -> Result<Option<(String, bool)>> {
    let target_path = app_dir.join(rel_path);
    if !target_path.is_file() {
        return Ok(None);
    }
    let backup_path = backup_file_path(backup_root, rel_path);
    let current = fs::read_to_string(&target_path)?;
    if has_any_marker(&current) {
        if backup_path.is_file() {
            return Ok(Some((fs::read_to_string(&backup_path)?, false)));
        }
        return Err(Error::Config(format!(
            "patched file {rel_path} detected without original backup"
        )));
    }
    Ok(Some((current, true)))
}

fn read_pristine_and_ensure_backup(
    app_dir: &Path,
    backup_root: &Path,
    rel_path: &str,
) -> Result<Option<String>> {
    let Some((source, fresh)) = read_pristine(app_dir, backup_root, rel_path)? else {
        return Ok(None);
    };
    if fresh {
        write_if_changed(&backup_file_path(backup_root, rel_path), &source)?;
    }
    Ok(Some(source))
}

fn replace_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut file = File::create_new(&temporary)?;
    let result = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        if let Ok(metadata) = fs::metadata(path) {
            file.set_permissions(metadata.permissions())?;
        }
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(temporary);
        return Err(error.into());
    }
    Ok(())
}

fn write_if_changed(path: &Path, content: &str) -> Result<()> {
    match fs::read(path) {
        Ok(bytes) if bytes == content.as_bytes() => return Ok(()),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
        }
        Err(error) => return Err(error.into()),
    }
    replace_file(path, content.as_bytes())
}

fn list_molten_js_assets(app_dir: &Path) -> Vec<String> {
    let dir = app_dir.join(MOLTEN_ASSETS_REL);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut matches = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".js") {
            matches.push(format!("{MOLTEN_ASSETS_REL}/{name}"));
        }
    }
    matches.sort();
    matches
}

fn find_molten_asset(
    app_dir: &Path,
    prefix: &str,
    content_fingerprint: Option<&str>,
) -> Option<String> {
    let assets = list_molten_js_assets(app_dir);
    let prefix_path = format!("{MOLTEN_ASSETS_REL}/{prefix}");
    if let Some(found) = assets.iter().find(|rel| rel.starts_with(&prefix_path)) {
        return Some(found.clone());
    }
    let fingerprint = content_fingerprint?;
    for rel in assets {
        if let Ok(content) = fs::read_to_string(app_dir.join(&rel)) {
            if content.contains(fingerprint) {
                return Some(rel);
            }
        }
    }
    None
}

fn log_patch_report(surface: &str, rel_path: &str, report: &PatchReport) {
    if !report.missed.is_empty() {
        tracing::warn!(
            surface,
            file = rel_path,
            matched = ?report.matched,
            missed = ?report.missed,
            "partial PrismGate UI patch match on Grok Build surface"
        );
    }
}

fn apply_to_app_dir(app_dir: &Path, api_base: &str) -> Result<UiPatchOutcome> {
    let backup_root = app_backup_root(app_dir)?;
    apply_to_app_dir_with_backup(app_dir, &backup_root, api_base)
}

fn interrupted_workbench_restore(
    current: &str,
    backup_root: &Path,
    manifest: &PatchManifest,
    product: &ProductMeta,
) -> Result<Option<String>> {
    if product.version.is_none()
        || product.version != manifest.product_version
        || product.commit != manifest.product_commit
        || product.workbench_checksum.is_none()
        || product.workbench_checksum != manifest.patched_workbench_checksum
        || !manifest.files.iter().any(|rel| rel == WORKBENCH_REL_PATH)
    {
        return Ok(None);
    }
    let backup = backup_file_path(backup_root, WORKBENCH_REL_PATH);
    let metadata = backup_file_path(backup_root, PRODUCT_JSON_NAME);
    if !backup.is_file() || !metadata.is_file() || backup.metadata()?.len() <= current.len() as u64
    {
        return Ok(None);
    }
    let original = fs::read_to_string(backup)?;
    let base = extract_product_meta(&fs::read_to_string(metadata)?);
    if original.starts_with(current)
        && base.version == product.version
        && base.commit == product.commit
        && base.workbench_checksum
            == Some(STANDARD_NO_PAD.encode(Sha256::digest(original.as_bytes())))
    {
        return Ok(Some(original));
    }
    Ok(None)
}

fn apply_to_app_dir_with_backup(
    app_dir: &Path,
    backup_root: &Path,
    api_base: &str,
) -> Result<UiPatchOutcome> {
    let workbench_path = app_dir.join(WORKBENCH_REL_PATH);
    let product_path = app_dir.join(PRODUCT_JSON_NAME);
    if !workbench_path.is_file() || !product_path.is_file() {
        return Err(Error::Config(format!(
            "Cursor app directory missing workbench or product.json: {}",
            app_dir.display()
        )));
    }

    fs::create_dir_all(backup_root)?;

    let previous_manifest = read_manifest(backup_root);
    let mut manifest_files: BTreeSet<String> = BTreeSet::new();
    let mut total_hooks = 0_usize;

    let disk_product_raw = fs::read_to_string(&product_path)?;
    let disk_meta = extract_product_meta(&disk_product_raw);

    let mut unmatched_workbenches = BTreeMap::new();
    let mut patched_checksum = disk_meta.workbench_checksum.clone();
    for (surface, rel) in [
        ("ide", WORKBENCH_REL_PATH),
        ("glass", GLASS_WORKBENCH_REL_PATH),
    ] {
        let path = app_dir.join(rel);
        if !path.is_file() {
            continue;
        }
        let revision = file_revision(&path)?;
        let Some((mut source, mut fresh)) = read_pristine(app_dir, backup_root, rel)? else {
            continue;
        };
        if fresh && rel == WORKBENCH_REL_PATH {
            if let Some(original) =
                interrupted_workbench_restore(&source, backup_root, &previous_manifest, &disk_meta)?
            {
                tracing::warn!("resuming interrupted workbench restore from verified backup");
                source = original;
                fresh = false;
            }
        }
        let (patched, report) = apply_workbench_patch(&source, api_base)?;
        log_patch_report(surface, rel, &report);
        if report.matched_count() == 0 {
            unmatched_workbenches.insert(rel.to_owned(), revision);
            continue;
        }
        if file_revision(&path)? != revision {
            return Err(Error::Config(format!(
                "{surface} changed during UI patching"
            )));
        }
        if fresh {
            write_if_changed(&backup_file_path(backup_root, rel), &source)?;
        }
        if rel == WORKBENCH_REL_PATH {
            let product_backup = backup_file_path(backup_root, PRODUCT_JSON_NAME);
            if fresh
                || !product_backup.is_file()
                || disk_meta.version != previous_manifest.product_version
                || disk_meta.commit != previous_manifest.product_commit
            {
                write_if_changed(&product_backup, &disk_product_raw)?;
            }
            let base = fs::read_to_string(&product_backup)?;
            let (updated, _) = update_product_checksum(&base, patched.as_bytes())?;
            patched_checksum = extract_product_meta(&updated).workbench_checksum;
            write_if_changed(&path, &patched)?;
            write_if_changed(&product_path, &updated)?;
            manifest_files.insert(PRODUCT_JSON_NAME.to_owned());
        } else {
            write_if_changed(&path, &patched)?;
        }
        manifest_files.insert(rel.to_owned());
        total_hooks += report.matched_count();
    }

    if let Some(pristine_daemon) =
        read_pristine_and_ensure_backup(app_dir, backup_root, AGENT_HOST_DAEMON_REL_PATH)?
    {
        let (patched_daemon, daemon_report) = apply_agent_host_daemon_patch(&pristine_daemon);
        log_patch_report(
            "agent-host-daemon",
            AGENT_HOST_DAEMON_REL_PATH,
            &daemon_report,
        );
        if daemon_report.matched_count() > 0 {
            write_if_changed(&app_dir.join(AGENT_HOST_DAEMON_REL_PATH), &patched_daemon)?;
            manifest_files.insert(AGENT_HOST_DAEMON_REL_PATH.to_owned());
            total_hooks += daemon_report.matched_count();
        }
    }

    for html_rel in [MOLTEN_INDEX_HTML_REL, MOLTEN_POPOUT_HTML_REL] {
        if let Some(pristine_html) =
            read_pristine_and_ensure_backup(app_dir, backup_root, html_rel)?
        {
            let (patched_html, hooks) = apply_molten_html_csp(&pristine_html);
            if hooks > 0 {
                write_if_changed(&app_dir.join(html_rel), &patched_html)?;
                manifest_files.insert(html_rel.to_owned());
                total_hooks += hooks;
            }
        }
    }

    if let Some(rel) = find_molten_asset(app_dir, "settings-view-", Some("Included in {planName}"))
    {
        if let Some(pristine) = read_pristine_and_ensure_backup(app_dir, backup_root, &rel)? {
            let (patched, report) = apply_molten_settings_view_patch(&pristine, api_base);
            log_patch_report("molten-settings", &rel, &report);
            if report.matched_count() > 0 {
                write_if_changed(&app_dir.join(&rel), &patched)?;
                manifest_files.insert(rel);
                total_hooks += report.matched_count();
            }
        }
    }

    if let Some(rel) = find_molten_asset(
        app_dir,
        "personal-usage-",
        Some("View more advanced analytics in the <0>web dashboard</0>."),
    ) {
        if let Some(pristine) = read_pristine_and_ensure_backup(app_dir, backup_root, &rel)? {
            let (patched, report) = apply_molten_personal_usage_patch(&pristine, api_base);
            log_patch_report("molten-personal-usage", &rel, &report);
            if report.matched_count() > 0 {
                write_if_changed(&app_dir.join(&rel), &patched)?;
                manifest_files.insert(rel);
                total_hooks += report.matched_count();
            }
        }
    }

    if let Some(rel) = find_molten_asset(
        app_dir,
        "about-window-",
        Some("moltenAbout.describeAbout()"),
    ) {
        if let Some(pristine) = read_pristine_and_ensure_backup(app_dir, backup_root, &rel)? {
            let (patched, report) = apply_molten_about_patch(&pristine, api_base);
            log_patch_report("molten-about", &rel, &report);
            if report.matched_count() > 0 {
                write_if_changed(&app_dir.join(&rel), &patched)?;
                manifest_files.insert(rel);
                total_hooks += report.matched_count();
            }
        }
    }

    if let Some(rel) = find_molten_asset(
        app_dir,
        "startup-shared-",
        Some("window.moltenUpdate.runUpdateAction()"),
    ) {
        if let Some(pristine) = read_pristine_and_ensure_backup(app_dir, backup_root, &rel)? {
            let (patched, report) = apply_molten_startup_shared_patch(&pristine, api_base);
            log_patch_report("molten-startup", &rel, &report);
            if report.matched_count() > 0 {
                write_if_changed(&app_dir.join(&rel), &patched)?;
                manifest_files.insert(rel);
                total_hooks += report.matched_count();
            }
        }
    }

    if total_hooks == 0 {
        return Err(Error::Config(
            "no compatible Grok Build UI anchors matched; skipping UI patch".into(),
        ));
    }
    for stale_rel in &previous_manifest.files {
        if !manifest_files.contains(stale_rel) && !app_dir.join(stale_rel).is_file() {
            let _ = fs::remove_file(backup_file_path(backup_root, stale_rel));
        }
    }

    write_manifest(
        backup_root,
        &PatchManifest {
            files: manifest_files.into_iter().collect(),
            product_version: disk_meta.version,
            product_commit: disk_meta.commit,
            patch_marker: Some(PATCH_MARKER.to_owned()),
            patched_workbench_checksum: patched_checksum,
            unmatched_workbenches,
            api_base: Some(api_base.to_owned()),
        },
    )?;

    tracing::info!(
        app_dir = %app_dir.display(),
        applied_hooks = total_hooks,
        "applied reversible PrismGate UI patch to Grok Build IDE, Glass, and Agents Window"
    );
    Ok(UiPatchOutcome {
        app_dir: app_dir.to_path_buf(),
        applied_hooks: total_hooks,
    })
}

fn restore_app_dir(app_dir: &Path) -> Result<bool> {
    let backup_root = app_backup_root(app_dir)?;
    restore_app_dir_with_backup(app_dir, &backup_root)
}

fn restore_app_dir_with_backup(app_dir: &Path, backup_root: &Path) -> Result<bool> {
    if !backup_root.is_dir() {
        return Ok(false);
    }

    let manifest = read_manifest(backup_root);
    let product_path = app_dir.join(PRODUCT_JSON_NAME);
    let product = extract_product_meta(&fs::read_to_string(&product_path)?);
    if (product.version.is_none() && product.commit.is_none())
        || product.version != manifest.product_version
        || product.commit != manifest.product_commit
        || product.workbench_checksum != manifest.patched_workbench_checksum
    {
        tracing::debug!("skipping UI backup from a different Grok Build installation");
        return Ok(false);
    }
    let mut targets: BTreeSet<String> = manifest.files.into_iter().collect();
    targets.insert(WORKBENCH_REL_PATH.to_owned());
    targets.remove(PRODUCT_JSON_NAME);

    let mut restore = Vec::new();
    for rel_path in targets {
        if !matches!(
            rel_path.as_str(),
            WORKBENCH_REL_PATH
                | GLASS_WORKBENCH_REL_PATH
                | AGENT_HOST_DAEMON_REL_PATH
                | MOLTEN_INDEX_HTML_REL
                | MOLTEN_POPOUT_HTML_REL
        ) && !rel_path
            .strip_prefix(MOLTEN_ASSETS_REL)
            .and_then(|tail| tail.strip_prefix('/'))
            .is_some_and(|name| name.ends_with(".js") && !name.contains(['/', '\\', ':']))
        {
            return Err(Error::Config(
                "unexpected file in Grok Build UI backup".into(),
            ));
        }
        let backup_path = backup_file_path(backup_root, &rel_path);
        let target_path = app_dir.join(&rel_path);
        if !target_path.is_file() || !file_has_any_marker(&target_path) {
            continue;
        }
        if !backup_path.is_file() || file_has_any_marker(&backup_path) {
            return Err(Error::Config(format!(
                "missing original Grok Build backup for {rel_path}"
            )));
        }
        restore.push((target_path, backup_path));
        if rel_path == WORKBENCH_REL_PATH {
            let product_backup = backup_file_path(backup_root, PRODUCT_JSON_NAME);
            let original = extract_product_meta(&fs::read_to_string(&product_backup)?);
            if original.version != product.version || original.commit != product.commit {
                return Err(Error::Config(
                    "Grok Build product backup version mismatch".into(),
                ));
            }
            restore.push((product_path.clone(), product_backup));
        }
    }

    let restored_any = !restore.is_empty();
    for (target, backup) in restore {
        replace_file(&target, &fs::read(backup)?)?;
    }
    if restored_any {
        tracing::info!(
            app_dir = %app_dir.display(),
            "restored original Grok Build files from PrismGate backup"
        );
    }
    Ok(restored_any)
}

fn read_manifest(backup_root: &Path) -> PatchManifest {
    let path = backup_root.join(MANIFEST_NAME);
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn write_manifest(backup_root: &Path, manifest: &PatchManifest) -> Result<()> {
    let path = backup_root.join(MANIFEST_NAME);
    let content = serde_json::to_string_pretty(manifest)?;
    write_if_changed(&path, &content)
}

fn replace_unique_in_range<F>(
    source: &mut String,
    range: Range<usize>,
    regex: &Regex,
    mut build: F,
) -> Option<usize>
where
    F: FnMut(&Captures<'_>) -> Option<String>,
{
    let start_offset = range.start;
    let slice = source.get(range)?;
    let mut matched: Option<(usize, usize, String)> = None;
    let mut count = 0_usize;
    for caps in regex.captures_iter(slice) {
        if let Some(replacement) = build(&caps) {
            let full = caps.get(0)?;
            count += 1;
            if count > 1 {
                return None;
            }
            matched = Some((
                start_offset + full.start(),
                start_offset + full.end(),
                replacement,
            ));
        }
    }
    let (start, end, replacement) = matched?;
    let new_end = start + replacement.len();
    source.replace_range(start..end, &replacement);
    Some(new_end)
}

fn replace_unique<F>(source: &mut String, regex: &Regex, build: F) -> Option<usize>
where
    F: FnMut(&Captures<'_>) -> Option<String>,
{
    let len = source.len();
    replace_unique_in_range(source, 0..len, regex, build)
}

fn most_frequent_capture(source: &str, regex: &Regex, group: &str) -> Option<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for caps in regex.captures_iter(source) {
        if let Some(val) = caps.name(group) {
            *counts.entry(val.as_str().to_owned()).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|(name, _)| name)
}

fn extract_molten_react_bindings(source: &str) -> Option<(String, String)> {
    let re = molten_regexes();
    let react_mod = most_frequent_capture(source, &re.react_call, "mod")?;
    let jsx_mod = most_frequent_capture(source, &re.jsx_call, "mod")?;
    Some((react_mod, jsx_mod))
}

fn apply_workbench_patch(source: &str, api_base: &str) -> Result<(String, PatchReport)> {
    let re = workbench_regexes();
    let mut patched = source.to_owned();
    let mut report = PatchReport::default();

    let mut split_var: Option<String> = None;
    let mut bar_info: Option<(String, String)> = None;
    let split_end = replace_unique(&mut patched, &re.split, |caps| {
        let bar1 = caps.name("bar1")?.as_str();
        let bar2 = caps.name("bar2")?.as_str();
        if bar1 != bar2 {
            return None;
        }
        let lhs = caps.name("lhs")?.as_str();
        let cond = caps.name("cond")?.as_str();
        let mode = caps.name("mode")?.as_str();
        let jsxs = caps.name("jsxs")?.as_str();
        let frag = caps.name("frag")?.as_str();
        let jsx1 = caps.name("jsx1")?.as_str();
        let d1 = caps.name("d1")?.as_str();
        let p1 = caps.name("p1")?.as_str();
        let t1 = caps.name("t1")?.as_str();
        let jsx2 = caps.name("jsx2")?.as_str();
        let d2 = caps.name("d2").map(|m| m.as_str()).unwrap_or("");
        let p2 = caps.name("p2")?.as_str();
        let t2 = caps.name("t2")?.as_str();
        split_var = Some(lhs.to_owned());
        bar_info = Some((jsx1.to_owned(), bar1.to_owned()));
        Some(format!(
            r#"{lhs}={cond}&&{mode}==="split"?{jsxs}({frag},{{children:[{jsx1}({bar1},{{description:{d1},footnote:void 0,percentage:{p1},title:{t1}}}),{jsx2}({bar2},{{{d2}footnote:void 0,muted:!0,percentage:{p2},title:{t2}}})]}}):null"#
        ))
    });
    report.record("quota_split", split_end.is_some());

    let group_window = if let Some(end) = split_end {
        Some(end..(end + 12_000).min(patched.len()))
    } else if let Some(pos) = patched.find("Included in ${") {
        let win_end = (pos + 12_000).min(patched.len());
        if bar_info.is_none() {
            if let Some(caps) = re.cursor_only_bar.captures(&patched[pos..win_end]) {
                if let (Some(jsx), Some(bar)) = (caps.name("jsx"), caps.name("bar")) {
                    bar_info = Some((jsx.as_str().to_owned(), bar.as_str().to_owned()));
                }
            }
        }
        Some(pos..win_end)
    } else {
        None
    };

    let group_ok = if let (Some(window), Some((jsx_fn, bar_comp))) = (group_window, bar_info) {
        let expected_split = split_var.as_deref();
        replace_unique_in_range(&mut patched, window, &re.group, |caps| {
            let children = caps.name("children")?.as_str();
            if let Some(var) = expected_split {
                if !children.split(',').any(|item| item == var) {
                    return None;
                }
            }
            let out = caps.name("out")?.as_str();
            let jsxs = caps.name("jsxs")?.as_str();
            let ns = caps.name("ns")?.as_str();
            let label = caps.name("label")?.as_str();
            Some(format!(
                r#"{out}={jsxs}({ns}.Group,{{accessibleLabel:{label},variant:"tinted",children:[{children},{jsx_fn}(globalThis.__prismGateQuotaBars,{{xds:{bar_comp}}})]}})"#
            ))
        })
        .is_some()
    } else {
        false
    };
    report.record("quota_group", group_ok);

    let footer_ok = replace_unique(&mut patched, &re.footer, |caps| {
        if caps.name("href")?.as_str() != caps.name("href2")?.as_str() {
            return None;
        }
        let jsx = caps.name("jsx")?.as_str();
        let on_open = caps.name("on_open")?.as_str();
        let div_cls = serde_json::to_string(caps.name("div_cls")?.as_str()).ok()?;
        let a_cls = serde_json::to_string(caps.name("a_cls")?.as_str()).ok()?;
        Some(format!(
            r#"{jsx}(globalThis.__prismGatePersonalUsage,{{onOpenUrl:{on_open},footerClass:{div_cls},linkClass:{a_cls}}})"#
        ))
    })
    .is_some();
    report.record("personal_usage_footer", footer_ok);

    let about_card_ok = replace_unique(&mut patched, &re.about_card, |caps| {
        let info = caps.name("info")?.as_str();
        if caps.name("info2")?.as_str() != info {
            return None;
        }
        let head = caps.name("head")?.as_str();
        let jsx = caps.name("jsx")?.as_str();
        let clip = caps.name("clip")?.as_str();
        let tail = caps.name("tail")?.as_str();
        Some(format!(
            r#"{head},{jsx}(globalThis.__prismGateAboutCard,{{clipboardService:{clip}}}){tail}"#
        ))
    })
    .is_some();
    report.record("about_card", about_card_ok);

    let about_copy_ok = replace_unique(&mut patched, &re.about_copy, |caps| {
        if caps.name("clip")?.as_str() != caps.name("clip2")?.as_str()
            || caps.name("info")?.as_str() != caps.name("info2")?.as_str()
            || caps.name("close")?.as_str() != caps.name("close2")?.as_str()
        {
            return None;
        }
        let pre = caps.name("pre")?.as_str();
        let copy = caps.name("copy")?.as_str();
        let post = caps.name("post")?.as_str();
        Some(format!(
            r#"{pre}globalThis.__prismGateFormatAboutCopy({copy}){post}"#
        ))
    })
    .is_some();
    report.record("about_copy", about_copy_ok);

    let about_update_ok = replace_unique(&mut patched, &re.about_update, |caps| {
        if caps.name("cmd")?.as_str() != caps.name("cmd2")?.as_str() {
            return None;
        }
        let pre = caps.name("pre")?.as_str();
        let body = caps.name("body")?.as_str();
        Some(format!(
            r#"{pre}globalThis.__prismGateTriggerUpdateCheck(false);{body}"#
        ))
    })
    .is_some();
    report.record("about_update", about_update_ok);

    let cmd_update_ok = replace_unique(&mut patched, &re.cmd_update, |caps| {
        if caps.name("arg")?.as_str() != caps.name("arg2")?.as_str() {
            return None;
        }
        let pre = caps.name("pre")?.as_str();
        let body = caps.name("body")?.as_str();
        Some(format!(
            r#"{pre}globalThis.__prismGateTriggerUpdateCheck?.(true);{body}"#
        ))
    })
    .is_some();
    report.record("cmd_update", cmd_update_ok);

    let native_about_ok = replace_unique(&mut patched, &re.native_about, |caps| {
        let info = caps.name("info")?.as_str();
        let detail = caps.name("detail")?.as_str();
        let resp = caps.name("resp")?.as_str();
        if caps.name("info2")?.as_str() != info
            || caps.name("info3")?.as_str() != info
            || caps.name("detail2")?.as_str() != detail
            || caps.name("resp2")?.as_str() != resp
        {
            return None;
        }
        let before_detail = caps.name("before_detail")?.as_str();
        let mid = caps.name("mid")?.as_str();
        let copy = caps.name("copy")?.as_str();
        let end = caps.name("end")?.as_str();
        Some(format!(
            r#"async showNativeAboutMessageBox({info},{detail}){{const __pgDetail=globalThis.__prismGateFormatAboutCopy?globalThis.__prismGateFormatAboutCopy({detail}):{detail};const __pgCopy=globalThis.__prismGateFormatAboutCopy?globalThis.__prismGateFormatAboutCopy({copy}):{copy};const{{response:{resp}}}=await this.nativeHostService.showMessageBox({{{before_detail}__pgDetail{mid}__pgCopy{end}"#
        ))
    })
    .is_some();
    report.record("native_about", native_about_ok);

    if report.matched_count() > 0 {
        patched.push('\n');
        patched.push_str(&build_workbench_runtime_snippet(api_base));
    }
    Ok((patched, report))
}

fn apply_molten_html_csp(source: &str) -> (String, usize) {
    let re = molten_regexes();
    let mut patched = source.to_owned();
    let ok = replace_unique(&mut patched, &re.csp, |caps| {
        let dirs = caps.name("dirs")?.as_str();
        if dirs.contains("http://127.0.0.1:*") && dirs.contains("http://localhost:*") {
            return Some(caps.get(0)?.as_str().to_owned());
        }
        Some(format!(
            "connect-src {dirs} http://127.0.0.1:* http://localhost:*;"
        ))
    })
    .is_some();
    if ok {
        patched.push_str(&format!("\n<!-- {PATCH_MARKER} -->\n"));
        (patched, 1)
    } else {
        (patched, 0)
    }
}

fn apply_molten_settings_view_patch(source: &str, api_base: &str) -> (String, PatchReport) {
    let re = molten_regexes();
    let mut patched = source.to_owned();
    let mut report = PatchReport::default();

    let Some((react_mod, jsx_mod)) = extract_molten_react_bindings(source) else {
        report.record("molten_react_bindings", false);
        return (patched, report);
    };

    let mut bar_comp: Option<String> = None;

    let split_auto_ok = replace_unique(&mut patched, &re.sv_split_auto, |caps| {
        let n = caps.name("n")?.as_str();
        if caps.name("n2")?.as_str() != n
            || caps.name("n3")?.as_str() != n
            || caps.name("n4")?.as_str() != n
        {
            return None;
        }
        bar_comp = Some(caps.name("bar")?.as_str().to_owned());
        let pre = caps.name("pre")?.as_str();
        let post = caps.name("post")?.as_str();
        Some(format!("{pre}footnote:null{post}"))
    })
    .is_some();
    report.record("molten_split_auto", split_auto_ok);

    let split_named_ok = replace_unique(&mut patched, &re.sv_split_named, |caps| {
        let n = caps.name("n")?.as_str();
        if caps.name("n2")?.as_str() != n
            || caps.name("n3")?.as_str() != n
            || caps.name("n4")?.as_str() != n
        {
            return None;
        }
        let pre = caps.name("pre")?.as_str();
        let post = caps.name("post")?.as_str();
        Some(format!("{pre}footnote:null{post}"))
    })
    .is_some();
    report.record("molten_split_named", split_named_ok);

    let cursor_only_ok = replace_unique(&mut patched, &re.sv_cursor_only, |caps| {
        let n = caps.name("n")?.as_str();
        if caps.name("n2")?.as_str() != n
            || caps.name("n3")?.as_str() != n
            || caps.name("n4")?.as_str() != n
        {
            return None;
        }
        if bar_comp.is_none() {
            bar_comp = Some(caps.name("bar")?.as_str().to_owned());
        }
        let pre = caps.name("pre")?.as_str();
        let post = caps.name("post")?.as_str();
        Some(format!("{pre}footnote:null{post}"))
    })
    .is_some();
    report.record("molten_cursor_only", cursor_only_ok);

    let group_anchor = patched
        .find("Included in {planName}")
        .or_else(|| patched.find("Included Usage"));
    let group_ok = if let (Some(anchor), Some(bar)) = (group_anchor, bar_comp.as_deref()) {
        let end = (anchor + 3_500).min(patched.len());
        replace_unique_in_range(&mut patched, anchor..end, &re.sv_group, |caps| {
            let jsx = caps.name("jsx")?.as_str();
            if caps.name("jsx2")?.as_str() != jsx {
                return None;
            }
            let lhs = caps.name("lhs")?.as_str();
            let body_ns = caps.name("body_ns")?.as_str();
            let group_ns = caps.name("group_ns")?.as_str();
            let label = caps.name("label")?.as_str();
            let child = caps.name("child")?.as_str();
            Some(format!(
                r#"{lhs}=(0,{jsx}.jsx)({body_ns}.Body,{{background:`elevated`,children:(0,{jsx}.jsxs)({group_ns}.Group,{{accessibleLabel:{label},children:[{child},(0,{jsx}.jsx)(globalThis.__prismGateMoltenQuotaBars,{{Bar:{bar}}})]}})}})"#
            ))
        })
        .is_some()
    } else {
        false
    };
    report.record("molten_group", group_ok);

    if report.matched_count() > 0 {
        patched.push('\n');
        patched.push_str(&build_molten_quota_snippet(api_base, &react_mod, &jsx_mod));
    }
    (patched, report)
}

fn apply_molten_personal_usage_patch(source: &str, api_base: &str) -> (String, PatchReport) {
    let re = molten_regexes();
    let mut patched = source.to_owned();
    let mut report = PatchReport::default();

    let Some((react_mod, jsx_mod)) = extract_molten_react_bindings(source) else {
        report.record("molten_react_bindings", false);
        return (patched, report);
    };

    let chart_ok = replace_unique(&mut patched, &re.pu_chart, |caps| {
        let jsx = caps.name("jsx")?.as_str();
        let props = caps.name("props")?.as_str();
        let link = caps.name("link")?.as_str();
        Some(format!(
            r#"(0,{jsx}.jsx)(globalThis.__prismGateMoltenPersonalUsage,{{Link:{link},wrapperProps:{props}}})"#
        ))
    })
    .is_some();
    report.record("molten_personal_usage_chart", chart_ok);

    if report.matched_count() > 0 {
        patched.push('\n');
        patched.push_str(&build_molten_personal_usage_snippet(
            api_base, &react_mod, &jsx_mod,
        ));
    }
    (patched, report)
}

fn apply_molten_about_patch(source: &str, api_base: &str) -> (String, PatchReport) {
    let re = molten_regexes();
    let mut patched = source.to_owned();
    let mut report = PatchReport::default();

    let Some((react_mod, jsx_mod)) = extract_molten_react_bindings(source) else {
        report.record("molten_react_bindings", false);
        return (patched, report);
    };

    let mut main_var: Option<String> = None;
    let copy_ok = replace_unique(&mut patched, &re.about_copy, |caps| {
        let pre = caps.name("pre")?.as_str();
        let main = caps.name("main")?.as_str();
        let copy = caps.name("copy")?.as_str();
        let post = caps.name("post")?.as_str();
        main_var = Some(main.to_owned());
        Some(format!(
            r#"{pre}globalThis.__prismGateFormatAboutCopy?globalThis.__prismGateFormatAboutCopy({copy}):{copy}{post}"#
        ))
    })
    .is_some();
    report.record("molten_about_copy", copy_ok);

    let root_ref = re
        .about_ref
        .captures(&patched)
        .and_then(|caps| caps.name("ref").map(|m| m.as_str().to_owned()));
    let date_end = re.about_date.find(&patched).map(|m| m.end());

    let body_ok = if let (Some(main), Some(rref), Some(start)) =
        (main_var.as_deref(), root_ref.as_deref(), date_end)
    {
        let end = (start + 700).min(patched.len());
        replace_unique_in_range(&mut patched, start..end, &re.about_body, |caps| {
            let lhs = caps.name("lhs")?.as_str();
            let jsx = caps.name("jsx")?.as_str();
            let props = caps.name("props")?.as_str();
            let c1 = caps.name("c1")?.as_str();
            let c2 = caps.name("c2")?.as_str();
            let c3 = caps.name("c3")?.as_str();
            Some(format!(
                r#"{lhs}=(0,{jsx}.jsxs)(`div`,{{...{props},children:[{c1},{c2},{c3},(0,{jsx}.jsx)(globalThis.__prismGateMoltenAboutCard,{{main:{main},rootRef:{rref}}})]}})"#
            ))
        })
        .is_some()
    } else {
        false
    };
    report.record("molten_about_body", body_ok);

    let preload_ok = replace_unique(&mut patched, &re.about_preload, |caps| {
        let t = caps.name("t")?.as_str();
        if caps.name("t2")?.as_str() != t {
            return None;
        }
        let n = caps.name("n")?.as_str();
        let r = caps.name("r")?.as_str();
        Some(format!(
            r#"let {n}=await {t}.moltenAbout.describeAbout();await globalThis.__prismGatePreloadAbout?.();let {r}=await {t}.moltenAbout.armAboutOpen();"#
        ))
    })
    .is_some();
    report.record("molten_about_preload", preload_ok);

    let update_ok = replace_unique(&mut patched, &re.about_update, |caps| {
        let upd = caps.name("upd")?.as_str();
        Some(format!(
            r#"case`check`:globalThis.__prismGateMoltenUpdateCheck?.(false);{upd}.runUpdateAction();return;"#
        ))
    })
    .is_some();
    report.record("molten_about_update", update_ok);

    if report.matched_count() > 0 {
        patched.push('\n');
        patched.push_str(&build_molten_about_snippet(api_base, &react_mod, &jsx_mod));
    }
    (patched, report)
}

fn apply_molten_startup_shared_patch(source: &str, api_base: &str) -> (String, PatchReport) {
    let re = molten_regexes();
    let mut patched = source.to_owned();
    let mut report = PatchReport::default();

    let update_ok = replace_unique(&mut patched, &re.global_update, |caps| {
        let pre = caps.name("pre")?.as_str();
        let body = caps.name("body")?.as_str();
        Some(format!(
            r#"{pre}globalThis.__prismGateMoltenUpdateCheck?.(true);{body}"#
        ))
    })
    .is_some();
    report.record("molten_global_update", update_ok);

    if report.matched_count() > 0 {
        patched.push('\n');
        patched.push_str(&build_molten_update_snippet(api_base));
    }
    (patched, report)
}

fn apply_agent_host_daemon_patch(source: &str) -> (String, PatchReport) {
    let re = daemon_regexes();
    let mut patched = source.to_owned();
    let mut report = PatchReport::default();

    let bg_ok = replace_unique(&mut patched, &re.bg_completion_context, |caps| {
        let src = caps.name("src")?.as_str();
        if caps.name("src2")?.as_str() != src {
            return None;
        }
        let fn_name = caps.name("fn")?.as_str();
        let cap = caps.name("cap")?.as_str();
        let cls = caps.name("cls")?.as_str();
        let mode = caps.name("mode")?.as_str();
        let reason = caps.name("reason")?.as_str();
        Some(format!(
            r#"selectedContext:{src}?.selectedContext?globalThis.__prismGateDaemonSanitizeBgContext({fn_name}({src}.selectedContext,{cap}.UNSAFE_ALWAYS_ALLOWED)):new {cls},mode:{mode},isSimulatedMsg:true,simulatedMsgReason:{reason}.BACKGROUND_TASK_COMPLETION"#
        ))
    })
    .is_some();
    report.record("daemon_bg_completion_context", bg_ok);

    let img_ok = replace_unique(&mut patched, &re.missing_image_blob, |caps| {
        let img = caps.name("img")?.as_str();
        if caps.name("img2")?.as_str() != img || caps.name("img3")?.as_str() != img {
            return None;
        }
        let bid = caps.name("bid")?.as_str();
        if caps.name("bid2")?.as_str() != bid {
            return None;
        }
        let data = caps.name("data")?.as_str();
        if caps.name("data2")?.as_str() != data {
            return None;
        }
        let store = caps.name("store")?.as_str();
        let ctx = caps.name("ctx")?.as_str();
        let proc_var = caps.name("proc")?.as_str();
        Some(format!(
            r#"else if({img}.dataOrBlobId?.case==="blobId"){{if({bid}={img}.dataOrBlobId.value,{data}=await {store}.getBlob({ctx},{bid}),!{data}?.byteLength){data}=await globalThis.__prismGateDaemonRecoverImage({img},{bid},{store},{ctx});{proc_var}={img}}}"#
        ))
    })
    .is_some();
    report.record("daemon_missing_image_blob", img_ok);

    if report.matched_count() > 0 {
        let insert_at = if patched.starts_with("#!") {
            patched.find('\n').map_or(0, |idx| idx + 1)
        } else {
            0
        };
        patched.insert_str(insert_at, &build_daemon_runtime_snippet());
        patched.push_str(&build_daemon_tail_marker());
    }
    (patched, report)
}

fn build_daemon_runtime_snippet() -> String {
    let marker_json = serde_json::to_string(PATCH_MARKER).expect("valid JSON string");
    let template = r#"(()=>{
const __PG_MARKER=__MARKER__;
if(globalThis.__prismGateDaemonPatchLoaded===__PG_MARKER)return;
globalThis.__prismGateDaemonPatchLoaded=__PG_MARKER;
globalThis.__prismGateDaemonSanitizeBgContext=function(sc){
if(sc&&typeof sc==="object"){
if(Array.isArray(sc.selectedImages))sc.selectedImages=[];
if(Array.isArray(sc.selectedVideos))sc.selectedVideos=[];
if(Array.isArray(sc.selectedDocuments))sc.selectedDocuments=[];
}
return sc;
};
globalThis.__prismGateDaemonRecoverImage=async function(selectedImg,imgBlobId,blobStore,ctx){
const missing="Cannot read the attached image. Please attach it again.";
if(imgBlobId?.byteLength!==32||selectedImg?.dataOrBlobId?.case!=="blobId"||!globalThis.crypto?.subtle)throw new Error(missing);
await new Promise(resolve=>setTimeout(resolve,100));
const data=await blobStore.getBlob(ctx,imgBlobId);
if(!data?.byteLength||data.byteLength>67108864)throw new Error(missing);
const digest=new Uint8Array(await globalThis.crypto.subtle.digest("SHA-256",data));
if(!digest.every((byte,index)=>byte===imgBlobId[index]))throw new Error(missing);
return data;
};
})();
"#;
    template.replace("__MARKER__", &marker_json)
}

fn build_daemon_tail_marker() -> String {
    let marker_json = serde_json::to_string(PATCH_MARKER).expect("valid JSON string");
    format!("\nglobalThis.__prismGateDaemonPatchMarker={marker_json};\n")
}

fn update_product_checksum(product_json: &str, workbench_bytes: &[u8]) -> Result<(String, String)> {
    let mut root: Value = serde_json::from_str(product_json)?;
    let checksum = STANDARD_NO_PAD.encode(Sha256::digest(workbench_bytes));
    if let Some(checksums) = root.get_mut("checksums").and_then(Value::as_object_mut) {
        checksums.insert(CHECKSUM_KEY.to_owned(), Value::String(checksum.clone()));
    }
    Ok((serde_json::to_string_pretty(&root)?, checksum))
}

fn build_workbench_runtime_snippet(api_base: &str) -> String {
    let api_base_json = serde_json::to_string(api_base).expect("valid JSON string");
    let marker_json = serde_json::to_string(PATCH_MARKER).expect("valid JSON string");
    let template = r#"
import{useState as __pgUseState,useEffect as __pgUseEffect}from"./react-runtime/react/esm-index-production.js";
import{jsx as __pgJsx,jsxs as __pgJsxs,Fragment as __pgFrag}from"./react-runtime/react/esm-jsx-runtime-production.js";
(()=>{
const __PG_MARKER=__MARKER__;
if(globalThis.__prismGateUiPatchLoaded===__PG_MARKER)return;
globalThis.__prismGateUiPatchLoaded=__PG_MARKER;
const __PG_API=__API_BASE__;
const __PG_CONSOLE=__PG_API+"/";
let __pgPlanCache={ts:0,data:null,pending:null};
let __pgAboutCache={ts:0,data:null,pending:null};
globalThis.__prismGateAboutCopyBlock="";
const __pgAboutListeners=new Set();
const __pgPlanListeners=new Set();
function __pgIsZh(){
const lang=String(globalThis.document?.documentElement?.lang||globalThis.navigator?.language||"").toLowerCase();
return lang.startsWith("zh");
}
function __pgNotifyAbout(){for(const fn of __pgAboutListeners){try{fn(__pgAboutCache.data)}catch{}}}
function __pgNotifyPlan(){for(const fn of __pgPlanListeners){try{fn(__pgPlanCache.data)}catch{}}}
function __pgFetchPlan(force){
const now=Date.now();
if(!force&&__pgPlanCache.data&&now-__pgPlanCache.ts<20000)return Promise.resolve(__pgPlanCache.data);
if(__pgPlanCache.pending)return __pgPlanCache.pending;
__pgPlanCache.pending=fetch(__PG_API+"/api/bridge/plan-usage",{cache:"no-store"})
.then(r=>r.ok?r.json():null)
.then(data=>{__pgPlanCache.pending=null;if(data){__pgPlanCache.ts=Date.now();__pgPlanCache.data=data;__pgNotifyPlan();}return __pgPlanCache.data;})
.catch(()=>{__pgPlanCache.pending=null;return __pgPlanCache.data;});
return __pgPlanCache.pending;
}
function __pgFetchAbout(force){
const now=Date.now();
if(!force&&__pgAboutCache.data&&now-__pgAboutCache.ts<30000)return Promise.resolve(__pgAboutCache.data);
if(__pgAboutCache.pending)return __pgAboutCache.pending;
__pgAboutCache.pending=fetch(__PG_API+"/api/bridge/about",{cache:"no-store"})
.then(r=>r.ok?r.json():null)
.then(data=>{__pgAboutCache.pending=null;if(data){__pgAboutCache.ts=Date.now();__pgAboutCache.data=data;globalThis.__prismGateAboutCopyBlock=data.copy_block||"";__pgNotifyAbout();}return __pgAboutCache.data;})
.catch(()=>{__pgAboutCache.pending=null;return __pgAboutCache.data;});
return __pgAboutCache.pending;
}
function __pgFmtUsd(v){
const n=Number(v||0);
if(n>=100)return "$"+n.toFixed(0);
if(n>=1)return "$"+n.toFixed(2);
if(n>0)return "$"+n.toFixed(4);
return "$0.00";
}
function __pgFmtTokens(v){
const n=Number(v||0);
if(n>=1e9)return (n/1e9).toFixed(2)+"B";
if(n>=1e6)return (n/1e6).toFixed(2)+"M";
if(n>=1e3)return (n/1e3).toFixed(1)+"K";
return String(Math.round(n));
}
function __pgFmtReset(iso){
if(!iso)return null;
const t=Date.parse(iso);
if(Number.isNaN(t))return null;
const diff=t-Date.now();
if(diff<=0)return null;
const mins=Math.round(diff/60000);
if(mins<60)return mins+"m";
const h=Math.floor(mins/60),m=mins%60;
if(h<24)return m>0?h+"h "+m+"m":h+"h";
const d=Math.floor(h/24),rh=h%24;
return rh>0?d+"d "+rh+"h":d+"d";
}
function __pgShowUpdateToast(info){
try{
const doc=globalThis.document;
if(!doc||!doc.body||!info)return;
const prev=doc.getElementById("prismgate-update-toast");
if(prev)prev.remove();
const zh=__pgIsZh();
const u=info.update||{};
const wrap=doc.createElement("div");
wrap.id="prismgate-update-toast";
wrap.style.cssText="position:fixed;right:18px;bottom:34px;z-index:2147483646;max-width:340px;padding:12px 14px;border-radius:10px;border:1px solid var(--cursor-stroke-tertiary, rgba(255,255,255,0.14));background:var(--cursor-surface-200, #1f1f23);color:var(--cursor-text-primary, #ececec);box-shadow:0 12px 32px rgba(0,0,0,0.45);font-size:12px;line-height:1.45;display:flex;flex-direction:column;gap:6px;";
const head=doc.createElement("div");
head.style.cssText="display:flex;align-items:center;justify-content:space-between;gap:12px;font-weight:600;";
const title=doc.createElement("span");
title.textContent=u.available&&u.latest_version?(zh?"PrismGate 发现新版本 v"+u.latest_version:"PrismGate v"+u.latest_version+" available"):(zh?"PrismGate 已是最新版本":"PrismGate is up to date");
const closeBtn=doc.createElement("button");
closeBtn.type="button";
closeBtn.textContent="×";
closeBtn.style.cssText="border:none;background:transparent;color:inherit;opacity:0.7;cursor:pointer;font-size:15px;line-height:1;padding:0 2px;";
closeBtn.onclick=()=>wrap.remove();
head.appendChild(title);
head.appendChild(closeBtn);
const detail=doc.createElement("div");
detail.style.cssText="font-size:11px;opacity:0.78;";
const gws=Array.isArray(info.gateways)&&info.gateways.length?info.gateways.join(" · "):"Local";
detail.textContent=info.app_name+" v"+info.version+" · "+info.runtime_mode+" · "+gws;
wrap.appendChild(head);
wrap.appendChild(detail);
if(u.available&&u.release_url){
const link=doc.createElement("a");
link.href=u.release_url;
link.target="_blank";
link.rel="noreferrer";
link.textContent=zh?"查看新版本发布说明":"Open release page";
link.style.cssText="font-size:11px;color:var(--cursor-blue, #60a5fa);text-decoration:underline;";
wrap.appendChild(link);
}
doc.body.appendChild(wrap);
setTimeout(()=>{if(wrap.isConnected)wrap.remove();},6500);
}catch{}
}
globalThis.__prismGateQuotaBars=function PrismGateQuotaBars({xds}){
const[data,setData]=__pgUseState(__pgPlanCache.data);
__pgUseEffect(()=>{
let alive=true;
const listener=next=>{if(alive)setData(next)};
__pgPlanListeners.add(listener);
__pgFetchPlan(false).then(next=>{if(alive&&next)setData(next)});
const timer=setInterval(()=>{__pgFetchPlan(true)},45000);
return()=>{alive=false;__pgPlanListeners.delete(listener);clearInterval(timer)};
},[]);
const bars=data&&Array.isArray(data.quota_bars)?data.quota_bars:[];
if(!bars.length||typeof xds!=="function")return null;
const zh=__pgIsZh();
return __pgJsx(__pgFrag,{children:bars.map((bar,idx)=>{
const winLabel=bar.window_label||(Array.isArray(bar.windows)&&bar.windows[0]?bar.windows[0].label:null);
const title=winLabel?bar.provider+" · "+winLabel:bar.provider;
const parts=[];
if(bar.plan)parts.push(bar.plan);
if(bar.account_count>1)parts.push(zh?bar.account_count+" 个账号":bar.account_count+" accounts");
const resetText=__pgFmtReset(bar.resets_at||(Array.isArray(bar.windows)&&bar.windows[0]?bar.windows[0].resets_at:null));
if(resetText)parts.push(zh?"重置 "+resetText:"resets "+resetText);
if(bar.spend_usd!=null&&bar.limit_usd!=null)parts.push(__pgFmtUsd(bar.spend_usd)+" / "+__pgFmtUsd(bar.limit_usd));
if(Array.isArray(bar.gateway_sources)&&bar.gateway_sources.length)parts.push(bar.gateway_sources.join(" + "));
return __pgJsx(xds,{
title,
description:parts.length?parts.join(" · "):void 0,
footnote:void 0,
muted:false,
percentage:Math.min(100,Math.max(0,Number(bar.used_percent||0)))
},bar.id||idx);
})});
};
globalThis.__prismGatePersonalUsage=function PrismGatePersonalUsage({onOpenUrl,footerClass,linkClass}){
const[data,setData]=__pgUseState(__pgPlanCache.data);
const[syncing,setSyncing]=__pgUseState(false);
__pgUseEffect(()=>{
let alive=true;
const listener=next=>{if(alive)setData(next)};
__pgPlanListeners.add(listener);
__pgFetchPlan(false).then(next=>{if(alive&&next)setData(next)});
return()=>{alive=false;__pgPlanListeners.delete(listener)};
},[]);
const zh=__pgIsZh();
const consoleUrl=(data&&data.console_url)||__PG_CONSOLE;
const models=data&&Array.isArray(data.model_usage)?data.model_usage:[];
const totalCost=data?Number(data.total_cost_usd||0):0;
const pricingSource=(data&&data.pricing_source)||"models.dev";
const pricingCount=data?Number(data.pricing_model_count||0):0;
const triggerSync=()=>{
if(syncing)return;
setSyncing(true);
fetch(__PG_API+"/api/settings/pricing/sync",{method:"POST"})
.then(()=>__pgFetchPlan(true))
.finally(()=>setSyncing(false));
};
const cardStyle={
marginTop:"12px",
padding:"12px 14px",
borderRadius:"8px",
border:"1px solid var(--cursor-stroke-tertiary, rgba(255,255,255,0.09))",
background:"var(--cursor-surface-200, rgba(255,255,255,0.03))"
};
const headerStyle={display:"flex",alignItems:"center",justifyContent:"space-between",gap:"8px",marginBottom:"10px"};
const titleStyle={fontSize:"13px",fontWeight:"600",color:"var(--cursor-text-primary, inherit)"};
const metaStyle={fontSize:"11px",color:"var(--cursor-text-tertiary, rgba(255,255,255,0.55))"};
const btnStyle={
fontSize:"11px",
padding:"2px 8px",
borderRadius:"5px",
border:"1px solid var(--cursor-stroke-tertiary, rgba(255,255,255,0.14))",
background:"transparent",
color:"var(--cursor-text-secondary, inherit)",
cursor:syncing?"wait":"pointer",
opacity:syncing?0.6:1
};
const rows=models.slice(0,8).map((item,idx)=>{
const pct=Math.min(100,Math.max(2,Number(item.share_percent||0)));
const unit=item.unit_price||{};
const priceLabel="$"+(unit.input_per_million??0)+"/$"+(unit.output_per_million??0)+" /1M";
return __pgJsxs("div",{style:{display:"flex",flexDirection:"column",gap:"4px"},children:[
__pgJsxs("div",{style:{display:"flex",alignItems:"center",justifyContent:"space-between",gap:"8px",fontSize:"12px"},children:[
__pgJsxs("div",{style:{display:"flex",alignItems:"center",gap:"8px",minWidth:0,overflow:"hidden"},children:[
__pgJsx("span",{style:{fontWeight:"500",color:"var(--cursor-text-primary, inherit)",overflow:"hidden",textOverflow:"ellipsis",whiteSpace:"nowrap"},children:item.model}),
__pgJsx("span",{style:metaStyle,children:__pgFmtTokens(item.total_tokens)+" tok · "+item.calls+(zh?" 次":" calls")})
]}),
__pgJsxs("div",{style:{display:"flex",alignItems:"center",gap:"10px",flexShrink:0},children:[
__pgJsx("span",{style:metaStyle,children:priceLabel}),
__pgJsx("span",{style:metaStyle,children:Math.round(Number(item.share_percent||0))+"%"}),
__pgJsx("span",{style:{fontWeight:"600",minWidth:"52px",textAlign:"right",color:"var(--cursor-text-primary, inherit)"},children:__pgFmtUsd(item.cost_usd)})
]})
]}),
__pgJsx("div",{style:{height:"4px",width:"100%",borderRadius:"999px",background:"var(--cursor-surface-300, rgba(255,255,255,0.08))",overflow:"hidden"},children:__pgJsx("div",{style:{height:"100%",width:pct+"%",borderRadius:"999px",background:"var(--cursor-blue, #4c9aff)"}})})
]},item.model_id||item.model||idx);
});
return __pgJsxs(__pgFrag,{children:[
models.length?__pgJsxs("div",{style:cardStyle,children:[
__pgJsxs("div",{style:headerStyle,children:[
__pgJsxs("div",{style:{display:"flex",alignItems:"baseline",gap:"8px"},children:[
__pgJsx("span",{style:titleStyle,children:zh?"模型用量与官方定价":"Model Usage & Pricing"}),
__pgJsx("span",{style:metaStyle,children:pricingCount>0?pricingSource+" · "+pricingCount+(zh?" 个模型":" models"):pricingSource})
]}),
__pgJsxs("div",{style:{display:"flex",alignItems:"center",gap:"10px"},children:[
__pgJsx("button",{type:"button",onClick:triggerSync,disabled:syncing,style:btnStyle,children:syncing?(zh?"同步中...":"Syncing..."):(zh?"同步官方定价":"Sync Official Prices")}),
__pgJsx("span",{style:{fontSize:"13px",fontWeight:"600",color:"var(--cursor-text-primary, inherit)"},children:__pgFmtUsd(totalCost)})
]})
]}),
__pgJsx("div",{style:{display:"flex",flexDirection:"column",gap:"9px"},children:rows})
]}):null,
__pgJsxs("div",{className:footerClass||"glass-10cfkro glass-20eq2h glass-193t4r6 glass-fifm61 glass-19aaqeu",style:{marginTop:"8px"},children:[zh?"在 ":"View full analytics, logs and provider quotas in "," ",__pgJsx("a",{className:linkClass||"glass-l1v4ol glass-krqix3 glass-1sur9pj glass-1ypdohk",href:consoleUrl,onClick:onOpenUrl?onOpenUrl(consoleUrl):void 0,children:"PrismGate Console"}),zh?" 查看完整统计、日志与配额池。":"."]})
]});
};
globalThis.__prismGateAboutCard=function PrismGateAboutCard({clipboardService}){
const[info,setInfo]=__pgUseState(__pgAboutCache.data);
const[copied,setCopied]=__pgUseState(false);
const[checking,setChecking]=__pgUseState(false);
__pgUseEffect(()=>{
let alive=true;
const listener=next=>{if(alive){setInfo(next);setChecking(false)}};
__pgAboutListeners.add(listener);
__pgFetchAbout(true).then(next=>{if(alive&&next)setInfo(next)});
const onCheck=()=>{if(alive)setChecking(true)};
globalThis.addEventListener("prismgate-update-checking",onCheck);
return()=>{alive=false;__pgAboutListeners.delete(listener);globalThis.removeEventListener("prismgate-update-checking",onCheck)};
},[]);
if(!info)return null;
const zh=__pgIsZh();
const gateways=Array.isArray(info.gateways)&&info.gateways.length?info.gateways.join(" · "):"Local";
const update=info.update||{};
const onCopy=()=>{
if(clipboardService&&info.copy_block){
clipboardService.writeText(info.copy_block);
setCopied(true);
setTimeout(()=>setCopied(false),1400);
}
};
return __pgJsxs("div",{style:{marginTop:"10px",paddingTop:"10px",borderTop:"1px solid var(--cursor-stroke-tertiary, rgba(255,255,255,0.1))",display:"flex",flexDirection:"column",alignItems:"center",gap:"4px",width:"100%"},children:[
__pgJsxs("div",{style:{display:"flex",alignItems:"center",gap:"6px",fontSize:"12px",fontWeight:"600",color:"var(--cursor-text-primary, inherit)"},children:[
__pgJsx("span",{children:info.app_name+" v"+info.version}),
__pgJsx("button",{type:"button",onClick:onCopy,style:{fontSize:"10px",padding:"1px 6px",borderRadius:"4px",border:"1px solid var(--cursor-stroke-tertiary, rgba(255,255,255,0.16))",background:"transparent",color:"var(--cursor-text-secondary, inherit)",cursor:"pointer"},children:copied?(zh?"已复制":"Copied"):(zh?"复制":"Copy")})
]}),
__pgJsx("div",{style:{fontSize:"11px",color:"var(--cursor-text-tertiary, rgba(255,255,255,0.6))",textAlign:"center"},children:info.runtime_mode+" · "+gateways+" · "+info.enabled_models+(zh?" 个模型":" models")}),
checking?__pgJsx("div",{style:{fontSize:"11px",color:"var(--cursor-text-secondary, rgba(255,255,255,0.75))"},children:zh?"正在检查 PrismGate 更新...":"Checking PrismGate updates..."}):update.available&&update.latest_version?__pgJsx("a",{href:update.release_url||info.console_url,target:"_blank",rel:"noreferrer",style:{fontSize:"11px",fontWeight:"500",color:"var(--cursor-blue, #60a5fa)",textDecoration:"underline"},children:zh?"PrismGate v"+update.latest_version+" 可用":"PrismGate v"+update.latest_version+" available"}):update.checked?__pgJsx("div",{style:{fontSize:"11px",color:"var(--cursor-text-tertiary, rgba(255,255,255,0.55))"},children:zh?"PrismGate 已是最新版本":"PrismGate is up to date"}):null
]});
};
globalThis.__prismGateFormatAboutCopy=function(original){
const extra=globalThis.__prismGateAboutCopyBlock||"";
if(!extra)return original;
return String(original||"").trimEnd()+"\n\n"+extra;
};
globalThis.__prismGateTriggerUpdateCheck=function(showToast){
try{globalThis.dispatchEvent(new Event("prismgate-update-checking"))}catch{}
fetch(__PG_API+"/api/bridge/check-updates",{method:"POST"})
.then(r=>r.ok?r.json():null)
.then(data=>{if(data){__pgAboutCache={ts:Date.now(),data,pending:null};globalThis.__prismGateAboutCopyBlock=data.copy_block||"";__pgNotifyAbout();if(showToast)__pgShowUpdateToast(data);}})
.catch(()=>{__pgFetchAbout(true)});
};
__pgFetchAbout(false);
})();
"#;
    template
        .replace("__MARKER__", &marker_json)
        .replace("__API_BASE__", &api_base_json)
}

fn build_molten_quota_snippet(api_base: &str, react_mod: &str, jsx_mod: &str) -> String {
    let api_base_json = serde_json::to_string(api_base).expect("valid JSON string");
    let marker_json = serde_json::to_string(PATCH_MARKER).expect("valid JSON string");
    let template = r#"
(()=>{
const __PG_MARKER=__MARKER__;
if(globalThis.__prismGateMoltenQuotaLoaded===__PG_MARKER)return;
globalThis.__prismGateMoltenQuotaLoaded=__PG_MARKER;
const __PG_API=__API_BASE__;
function __pgIsZh(){
const lang=String(globalThis.document?.documentElement?.lang||globalThis.navigator?.language||"").toLowerCase();
return lang.startsWith("zh");
}
function __pgFmtUsd(v){
const n=Number(v||0);
if(n>=100)return "$"+n.toFixed(0);
if(n>=1)return "$"+n.toFixed(2);
if(n>0)return "$"+n.toFixed(4);
return "$0.00";
}
function __pgFmtReset(iso){
if(!iso)return null;
const t=Date.parse(iso);
if(Number.isNaN(t))return null;
const diff=t-Date.now();
if(diff<=0)return null;
const mins=Math.round(diff/60000);
if(mins<60)return mins+"m";
const h=Math.floor(mins/60),m=mins%60;
if(h<24)return m>0?h+"h "+m+"m":h+"h";
const d=Math.floor(h/24),rh=h%24;
return rh>0?d+"d "+rh+"h":d+"d";
}
function __pgFetchPlan(){
return fetch(__PG_API+"/api/bridge/plan-usage",{cache:"no-store"}).then(r=>r.ok?r.json():null).catch(()=>null);
}
globalThis.__prismGateMoltenQuotaBars=function PrismGateMoltenQuotaBars({Bar}){
const[data,setData]=(0,__PG_REACT__.useState)(null);
(0,__PG_REACT__.useEffect)(()=>{
let alive=true;
const load=()=>__pgFetchPlan().then(next=>{if(alive&&next)setData(next)});
load();
const timer=setInterval(load,45000);
return()=>{alive=false;clearInterval(timer)};
},[]);
const bars=data&&Array.isArray(data.quota_bars)?data.quota_bars:[];
if(!bars.length||typeof Bar!=="function")return null;
const zh=__pgIsZh();
return (0,__PG_JSX__.jsx)(__PG_JSX__.Fragment,{children:bars.map((bar,idx)=>{
const winLabel=bar.window_label||(Array.isArray(bar.windows)&&bar.windows[0]?bar.windows[0].label:null);
const title=winLabel?bar.provider+" · "+winLabel:bar.provider;
const parts=[];
if(bar.plan)parts.push(bar.plan);
if(bar.account_count>1)parts.push(zh?bar.account_count+" 个账号":bar.account_count+" accounts");
const resetText=__pgFmtReset(bar.resets_at||(Array.isArray(bar.windows)&&bar.windows[0]?bar.windows[0].resets_at:null));
if(resetText)parts.push(zh?"重置 "+resetText:"resets "+resetText);
if(bar.spend_usd!=null&&bar.limit_usd!=null)parts.push(__pgFmtUsd(bar.spend_usd)+" / "+__pgFmtUsd(bar.limit_usd));
if(Array.isArray(bar.gateway_sources)&&bar.gateway_sources.length)parts.push(bar.gateway_sources.join(" + "));
return (0,__PG_JSX__.jsx)(Bar,{
title,
description:parts.length?parts.join(" · "):null,
footnote:null,
muted:!1,
percentage:Math.min(100,Math.max(0,Number(bar.used_percent||0)))
},bar.id||idx);
})});
};
})();
"#;
    template
        .replace("__MARKER__", &marker_json)
        .replace("__API_BASE__", &api_base_json)
        .replace("__PG_REACT__", react_mod)
        .replace("__PG_JSX__", jsx_mod)
}

fn build_molten_personal_usage_snippet(api_base: &str, react_mod: &str, jsx_mod: &str) -> String {
    let api_base_json = serde_json::to_string(api_base).expect("valid JSON string");
    let marker_json = serde_json::to_string(PATCH_MARKER).expect("valid JSON string");
    let template = r#"
(()=>{
const __PG_MARKER=__MARKER__;
if(globalThis.__prismGateMoltenPuLoaded===__PG_MARKER)return;
globalThis.__prismGateMoltenPuLoaded=__PG_MARKER;
const __PG_API=__API_BASE__;
const __PG_CONSOLE=__PG_API+"/";
function __pgIsZh(){
const lang=String(globalThis.document?.documentElement?.lang||globalThis.navigator?.language||"").toLowerCase();
return lang.startsWith("zh");
}
function __pgFmtUsd(v){
const n=Number(v||0);
if(n>=100)return "$"+n.toFixed(0);
if(n>=1)return "$"+n.toFixed(2);
if(n>0)return "$"+n.toFixed(4);
return "$0.00";
}
function __pgFmtTokens(v){
const n=Number(v||0);
if(n>=1e9)return (n/1e9).toFixed(2)+"B";
if(n>=1e6)return (n/1e6).toFixed(2)+"M";
if(n>=1e3)return (n/1e3).toFixed(1)+"K";
return String(Math.round(n));
}
globalThis.__prismGateMoltenPersonalUsage=function PrismGateMoltenPersonalUsage({Link,wrapperProps}){
const[data,setData]=(0,__PG_REACT__.useState)(null);
const[syncing,setSyncing]=(0,__PG_REACT__.useState)(false);
const load=()=>fetch(__PG_API+"/api/bridge/plan-usage",{cache:"no-store"}).then(r=>r.ok?r.json():null).catch(()=>null);
(0,__PG_REACT__.useEffect)(()=>{
let alive=true;
load().then(next=>{if(alive&&next)setData(next)});
return()=>{alive=false};
},[]);
const zh=__pgIsZh();
const consoleUrl=(data&&data.console_url)||__PG_CONSOLE;
const models=data&&Array.isArray(data.model_usage)?data.model_usage:[];
const totalCost=data?Number(data.total_cost_usd||0):0;
const pricingSource=(data&&data.pricing_source)||"models.dev";
const pricingCount=data?Number(data.pricing_model_count||0):0;
const triggerSync=()=>{
if(syncing)return;
setSyncing(true);
fetch(__PG_API+"/api/settings/pricing/sync",{method:"POST"})
.then(()=>load())
.then(next=>{if(next)setData(next)})
.finally(()=>setSyncing(false));
};
const cardStyle={
marginTop:"12px",
padding:"12px 14px",
borderRadius:"8px",
border:"1px solid var(--cursor-stroke-tertiary, rgba(255,255,255,0.09))",
background:"var(--cursor-surface-200, rgba(255,255,255,0.03))"
};
const headerStyle={display:"flex",alignItems:"center",justifyContent:"space-between",gap:"8px",marginBottom:"10px"};
const titleStyle={fontSize:"13px",fontWeight:"600",color:"var(--cursor-text-primary, inherit)"};
const metaStyle={fontSize:"11px",color:"var(--cursor-text-tertiary, rgba(255,255,255,0.55))"};
const btnStyle={
fontSize:"11px",
padding:"2px 8px",
borderRadius:"5px",
border:"1px solid var(--cursor-stroke-tertiary, rgba(255,255,255,0.14))",
background:"transparent",
color:"var(--cursor-text-secondary, inherit)",
cursor:syncing?"wait":"pointer",
opacity:syncing?0.6:1
};
const rows=models.slice(0,8).map((item,idx)=>{
const pct=Math.min(100,Math.max(2,Number(item.share_percent||0)));
const unit=item.unit_price||{};
const priceLabel="$"+(unit.input_per_million??0)+"/$"+(unit.output_per_million??0)+" /1M";
return (0,__PG_JSX__.jsxs)("div",{style:{display:"flex",flexDirection:"column",gap:"4px"},children:[
(0,__PG_JSX__.jsxs)("div",{style:{display:"flex",alignItems:"center",justifyContent:"space-between",gap:"8px",fontSize:"12px"},children:[
(0,__PG_JSX__.jsxs)("div",{style:{display:"flex",alignItems:"center",gap:"8px",minWidth:0,overflow:"hidden"},children:[
(0,__PG_JSX__.jsx)("span",{style:{fontWeight:"500",color:"var(--cursor-text-primary, inherit)",overflow:"hidden",textOverflow:"ellipsis",whiteSpace:"nowrap"},children:item.model}),
(0,__PG_JSX__.jsx)("span",{style:metaStyle,children:__pgFmtTokens(item.total_tokens)+" tok · "+item.calls+(zh?" 次":" calls")})
]}),
(0,__PG_JSX__.jsxs)("div",{style:{display:"flex",alignItems:"center",gap:"10px",flexShrink:0},children:[
(0,__PG_JSX__.jsx)("span",{style:metaStyle,children:priceLabel}),
(0,__PG_JSX__.jsx)("span",{style:metaStyle,children:Math.round(Number(item.share_percent||0))+"%"}),
(0,__PG_JSX__.jsx)("span",{style:{fontWeight:"600",minWidth:"52px",textAlign:"right",color:"var(--cursor-text-primary, inherit)"},children:__pgFmtUsd(item.cost_usd)})
]})
]}),
(0,__PG_JSX__.jsx)("div",{style:{height:"4px",width:"100%",borderRadius:"999px",background:"var(--cursor-surface-300, rgba(255,255,255,0.08))",overflow:"hidden"},children:(0,__PG_JSX__.jsx)("div",{style:{height:"100%",width:pct+"%",borderRadius:"999px",background:"var(--cursor-blue, #4c9aff)"}})})
]},item.model_id||item.model||idx);
});
return (0,__PG_JSX__.jsxs)(__PG_JSX__.Fragment,{children:[
models.length?(0,__PG_JSX__.jsxs)("div",{style:cardStyle,children:[
(0,__PG_JSX__.jsxs)("div",{style:headerStyle,children:[
(0,__PG_JSX__.jsxs)("div",{style:{display:"flex",alignItems:"baseline",gap:"8px"},children:[
(0,__PG_JSX__.jsx)("span",{style:titleStyle,children:zh?"模型用量与官方定价":"Model Usage & Pricing"}),
(0,__PG_JSX__.jsx)("span",{style:metaStyle,children:pricingCount>0?pricingSource+" · "+pricingCount+(zh?" 个模型":" models"):pricingSource})
]}),
(0,__PG_JSX__.jsxs)("div",{style:{display:"flex",alignItems:"center",gap:"10px"},children:[
(0,__PG_JSX__.jsx)("button",{type:"button",onClick:triggerSync,disabled:syncing,style:btnStyle,children:syncing?(zh?"同步中...":"Syncing..."):(zh?"同步官方定价":"Sync Official Prices")}),
(0,__PG_JSX__.jsx)("span",{style:{fontSize:"13px",fontWeight:"600",color:"var(--cursor-text-primary, inherit)"},children:__pgFmtUsd(totalCost)})
]})
]}),
(0,__PG_JSX__.jsx)("div",{style:{display:"flex",flexDirection:"column",gap:"9px"},children:rows})
]}):null,
(0,__PG_JSX__.jsxs)("div",{...wrapperProps,style:{marginTop:"8px"},children:[zh?"在 ":"View full analytics, logs and provider quotas in "," ",(0,__PG_JSX__.jsx)(Link,{url:consoleUrl,children:"PrismGate Console"}),zh?" 查看完整统计、日志与配额池。":"."]})
]});
};
})();
"#;
    template
        .replace("__MARKER__", &marker_json)
        .replace("__API_BASE__", &api_base_json)
        .replace("__PG_REACT__", react_mod)
        .replace("__PG_JSX__", jsx_mod)
}

fn build_molten_about_snippet(api_base: &str, react_mod: &str, jsx_mod: &str) -> String {
    let api_base_json = serde_json::to_string(api_base).expect("valid JSON string");
    let marker_json = serde_json::to_string(PATCH_MARKER).expect("valid JSON string");
    let template = r#"
(()=>{
const __PG_MARKER=__MARKER__;
if(globalThis.__prismGateMoltenAboutLoaded===__PG_MARKER)return;
globalThis.__prismGateMoltenAboutLoaded=__PG_MARKER;
const __PG_API=__API_BASE__;
function __pgIsZh(){
const lang=String(globalThis.document?.documentElement?.lang||globalThis.navigator?.language||"").toLowerCase();
return lang.startsWith("zh");
}
globalThis.__prismGateAboutData=globalThis.__prismGateAboutData||null;
globalThis.__prismGateAboutCopyBlock=globalThis.__prismGateAboutCopyBlock||"";
globalThis.__prismGateFormatAboutCopy=function(original){
const extra=globalThis.__prismGateAboutCopyBlock||"";
if(!extra)return original;
return String(original||"").trimEnd()+"\n\n"+extra;
};
globalThis.__prismGatePreloadAbout=function(){
return fetch(__PG_API+"/api/bridge/about",{cache:"no-store"})
.then(r=>r.ok?r.json():null)
.then(data=>{
if(data){
globalThis.__prismGateAboutData=data;
globalThis.__prismGateAboutCopyBlock=data.copy_block||"";
}
return data;
})
.catch(()=>globalThis.__prismGateAboutData);
};
globalThis.__prismGateMoltenAboutCard=function PrismGateMoltenAboutCard({main,rootRef}){
const[info,setInfo]=(0,__PG_REACT__.useState)(globalThis.__prismGateAboutData);
const[copied,setCopied]=(0,__PG_REACT__.useState)(false);
const[checking,setChecking]=(0,__PG_REACT__.useState)(false);
const refit=()=>{
try{
const el=rootRef&&rootRef.current;
if(el&&main&&main.moltenAbout){
main.moltenAbout.revealAboutWindow({contentSize:{width:380,height:Math.ceil(el.scrollHeight)}}).catch(()=>{});
}
}catch{}
};
(0,__PG_REACT__.useEffect)(()=>{
let alive=true;
const onData=ev=>{
if(!alive)return;
const next=ev&&ev.detail?ev.detail:globalThis.__prismGateAboutData;
if(next){setInfo(next);setChecking(false);setTimeout(refit,30);}
};
const onChecking=()=>{if(alive)setChecking(true)};
globalThis.addEventListener("prismgate-about-updated",onData);
globalThis.addEventListener("prismgate-update-checking",onChecking);
globalThis.__prismGatePreloadAbout().then(next=>{if(alive&&next){setInfo(next);setTimeout(refit,30);}});
return()=>{
alive=false;
globalThis.removeEventListener("prismgate-about-updated",onData);
globalThis.removeEventListener("prismgate-update-checking",onChecking);
};
},[]);
if(!info)return null;
const zh=__pgIsZh();
const gateways=Array.isArray(info.gateways)&&info.gateways.length?info.gateways.join(" · "):"Local";
const update=info.update||{};
const onCopy=()=>{
if(main&&main.moltenShell&&info.copy_block){
main.moltenShell.writeClipboardText({text:info.copy_block});
setCopied(true);
setTimeout(()=>setCopied(false),1400);
}
};
const onOpenRelease=ev=>{
const target=update.release_url||info.console_url;
if(!target)return;
if(main&&main.moltenShell&&typeof main.moltenShell.openExternalUrl==="function"){
ev.preventDefault();
main.moltenShell.openExternalUrl({url:target});
}
};
return (0,__PG_JSX__.jsxs)("div",{style:{marginTop:"10px",paddingTop:"10px",borderTop:"1px solid var(--cursor-stroke-tertiary, rgba(255,255,255,0.1))",display:"flex",flexDirection:"column",alignItems:"center",gap:"4px",width:"100%"},children:[
(0,__PG_JSX__.jsxs)("div",{style:{display:"flex",alignItems:"center",gap:"6px",fontSize:"12px",fontWeight:"600",color:"var(--cursor-text-primary, inherit)"},children:[
(0,__PG_JSX__.jsx)("span",{children:info.app_name+" v"+info.version}),
(0,__PG_JSX__.jsx)("button",{type:"button",onClick:onCopy,style:{fontSize:"10px",padding:"1px 6px",borderRadius:"4px",border:"1px solid var(--cursor-stroke-tertiary, rgba(255,255,255,0.16))",background:"transparent",color:"var(--cursor-text-secondary, inherit)",cursor:"pointer"},children:copied?(zh?"已复制":"Copied"):(zh?"复制":"Copy")})
]}),
(0,__PG_JSX__.jsx)("div",{style:{fontSize:"11px",color:"var(--cursor-text-tertiary, rgba(255,255,255,0.6))",textAlign:"center"},children:info.runtime_mode+" · "+gateways+" · "+info.enabled_models+(zh?" 个模型":" models")}),
checking?(0,__PG_JSX__.jsx)("div",{style:{fontSize:"11px",color:"var(--cursor-text-secondary, rgba(255,255,255,0.75))"},children:zh?"正在检查 PrismGate 更新...":"Checking PrismGate updates..."}):update.available&&update.latest_version?(0,__PG_JSX__.jsx)("a",{href:update.release_url||info.console_url,target:"_blank",rel:"noreferrer",onClick:onOpenRelease,style:{fontSize:"11px",fontWeight:"500",color:"var(--cursor-blue, #60a5fa)",textDecoration:"underline"},children:zh?"PrismGate v"+update.latest_version+" 可用":"PrismGate v"+update.latest_version+" available"}):update.checked?(0,__PG_JSX__.jsx)("div",{style:{fontSize:"11px",color:"var(--cursor-text-tertiary, rgba(255,255,255,0.55))"},children:zh?"PrismGate 已是最新版本":"PrismGate is up to date"}):null
]});
};
})();
"#;
    template
        .replace("__MARKER__", &marker_json)
        .replace("__API_BASE__", &api_base_json)
        .replace("__PG_REACT__", react_mod)
        .replace("__PG_JSX__", jsx_mod)
}

fn build_molten_update_snippet(api_base: &str) -> String {
    let api_base_json = serde_json::to_string(api_base).expect("valid JSON string");
    let marker_json = serde_json::to_string(PATCH_MARKER).expect("valid JSON string");
    let template = r#"
(()=>{
const __PG_MARKER=__MARKER__;
if(globalThis.__prismGateMoltenUpdateLoaded===__PG_MARKER)return;
globalThis.__prismGateMoltenUpdateLoaded=__PG_MARKER;
const __PG_API=__API_BASE__;
function __pgIsZh(){
const lang=String(globalThis.document?.documentElement?.lang||globalThis.navigator?.language||"").toLowerCase();
return lang.startsWith("zh");
}
function __pgShowToast(info){
try{
const doc=globalThis.document;
if(!doc||!doc.body||!info)return;
const prev=doc.getElementById("prismgate-molten-update-toast");
if(prev)prev.remove();
const zh=__pgIsZh();
const u=info.update||{};
const wrap=doc.createElement("div");
wrap.id="prismgate-molten-update-toast";
wrap.style.cssText="position:fixed;right:18px;bottom:24px;z-index:2147483646;max-width:340px;padding:12px 14px;border-radius:10px;border:1px solid var(--cursor-stroke-tertiary, rgba(255,255,255,0.14));background:var(--cursor-surface-200, #1f1f23);color:var(--cursor-text-primary, #ececec);box-shadow:0 12px 32px rgba(0,0,0,0.45);font-size:12px;line-height:1.45;display:flex;flex-direction:column;gap:6px;";
const head=doc.createElement("div");
head.style.cssText="display:flex;align-items:center;justify-content:space-between;gap:12px;font-weight:600;";
const title=doc.createElement("span");
title.textContent=u.available&&u.latest_version?(zh?"PrismGate 发现新版本 v"+u.latest_version:"PrismGate v"+u.latest_version+" available"):(zh?"PrismGate 已是最新版本":"PrismGate is up to date");
const closeBtn=doc.createElement("button");
closeBtn.type="button";
closeBtn.textContent="×";
closeBtn.style.cssText="border:none;background:transparent;color:inherit;opacity:0.7;cursor:pointer;font-size:15px;line-height:1;padding:0 2px;";
closeBtn.onclick=()=>wrap.remove();
head.appendChild(title);
head.appendChild(closeBtn);
const detail=doc.createElement("div");
detail.style.cssText="font-size:11px;opacity:0.78;";
const gws=Array.isArray(info.gateways)&&info.gateways.length?info.gateways.join(" · "):"Local";
detail.textContent=info.app_name+" v"+info.version+" · "+info.runtime_mode+" · "+gws;
wrap.appendChild(head);
wrap.appendChild(detail);
if(u.available&&u.release_url){
const link=doc.createElement("a");
link.href=u.release_url;
link.target="_blank";
link.rel="noreferrer";
link.textContent=zh?"查看新版本发布说明":"Open release page";
link.style.cssText="font-size:11px;color:var(--cursor-blue, #60a5fa);text-decoration:underline;";
wrap.appendChild(link);
}
doc.body.appendChild(wrap);
setTimeout(()=>{if(wrap.isConnected)wrap.remove();},6500);
}catch{}
}
globalThis.__prismGateMoltenUpdateCheck=function(showToast){
try{globalThis.dispatchEvent(new Event("prismgate-update-checking"))}catch{}
fetch(__PG_API+"/api/bridge/check-updates",{method:"POST"})
.then(r=>r.ok?r.json():null)
.then(data=>{
if(!data)return;
globalThis.__prismGateAboutData=data;
globalThis.__prismGateAboutCopyBlock=data.copy_block||"";
try{globalThis.dispatchEvent(new CustomEvent("prismgate-about-updated",{detail:data}))}catch{}
if(showToast)__pgShowToast(data);
})
.catch(()=>{});
};
fetch(__PG_API+"/api/bridge/about",{cache:"no-store"})
.then(r=>r.ok?r.json():null)
.then(data=>{
if(data){
globalThis.__prismGateAboutData=data;
globalThis.__prismGateAboutCopyBlock=data.copy_block||"";
}
})
.catch(()=>{});
})();
"#;
    template
        .replace("__MARKER__", &marker_json)
        .replace("__API_BASE__", &api_base_json)
}

fn resolve_app_dir(cached: Option<&Path>, probe: impl FnOnce() -> Vec<PathBuf>) -> Option<PathBuf> {
    let valid = |dir: &Path| {
        dir.join(WORKBENCH_REL_PATH).is_file() && dir.join(PRODUCT_JSON_NAME).is_file()
    };
    cached
        .filter(|dir| valid(dir))
        .map(Path::to_path_buf)
        .or_else(|| probe().into_iter().find(|dir| valid(dir)))
}

pub fn detect_cursor_app_dir() -> Option<PathBuf> {
    resolve_app_dir(None, || candidate_cursor_app_dirs(false, None))
}

#[cfg(target_os = "windows")]
fn probe_output(
    mut command: std::process::Command,
    shutdown: bool,
    cancel: Option<&CancellationToken>,
) -> Option<std::process::Output> {
    if !shutdown && cancel.is_none() {
        return command.output().ok();
    }
    let probe = command.get_program().to_string_lossy().into_owned();
    let mut command = tokio::process::Command::from(command);
    tokio::runtime::Handle::current().block_on(async {
        let output = async { command.kill_on_drop(true).output().await };
        let result = if let Some(cancel) = cancel {
            cancel.run_until_cancelled(output).await?
        } else {
            let limit = std::time::Duration::from_millis(750);
            match tokio::time::timeout(limit, output).await {
                Ok(result) => result,
                Err(_) => {
                    tracing::warn!(
                        probe,
                        limit_ms = limit.as_millis(),
                        "UI restore probe timed out"
                    );
                    return None;
                }
            }
        };
        result
            .map_err(|error| tracing::warn!(probe, kind = ?error.kind(), "UI patch probe failed"))
            .ok()
    })
}

#[cfg(target_os = "windows")]
fn candidate_cursor_app_dirs(shutdown: bool, cancel: Option<&CancellationToken>) -> Vec<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let mut dirs = Vec::new();

    let mut ps = std::process::Command::new("powershell");
    ps.creation_flags(CREATE_NO_WINDOW);
    ps.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "(Get-CimInstance Win32_Process -Filter \"Name='Cursor.exe'\" | Select-Object -First 1 -ExpandProperty ExecutablePath)",
    ]);
    if let Some(output) = probe_output(ps, shutdown, cancel) {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if !text.is_empty() {
                if let Some(root) = PathBuf::from(text).parent() {
                    dirs.push(root.join("resources").join("app"));
                }
            }
        }
    }

    let mut where_cmd = std::process::Command::new("where");
    where_cmd.creation_flags(CREATE_NO_WINDOW);
    where_cmd.arg("cursor");
    if let Some(output) = probe_output(where_cmd, shutdown, cancel) {
        if output.status.success() {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                let p = PathBuf::from(line.trim());
                if let Some(app_dir) = p.parent().and_then(Path::parent) {
                    dirs.push(app_dir.to_path_buf());
                }
            }
        }
    }

    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        dirs.push(
            PathBuf::from(local_app_data)
                .join("Programs")
                .join("cursor")
                .join("resources")
                .join("app"),
        );
    }
    dirs.push(PathBuf::from(r"C:\Program Files\Cursor\resources\app"));
    dirs.push(PathBuf::from(r"D:\cursor\resources\app"));
    dirs.push(PathBuf::from(r"D:\Cursor\resources\app"));
    dirs
}

#[cfg(target_os = "macos")]
fn candidate_cursor_app_dirs(_shutdown: bool, _cancel: Option<&CancellationToken>) -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from(
        "/Applications/Cursor.app/Contents/Resources/app",
    )];
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join("Applications/Cursor.app/Contents/Resources/app"));
    }
    dirs
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn candidate_cursor_app_dirs(_shutdown: bool, _cancel: Option<&CancellationToken>) -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/cursor/resources/app"),
        PathBuf::from("/opt/cursor/resources/app"),
    ];
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".local/share/cursor/resources/app"));
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_reuses_only_a_valid_app_dir_before_probing() {
        let root = tempfile::tempdir().unwrap();
        let app = root.path().join("app");
        let workbench = app.join(WORKBENCH_REL_PATH);
        fs::create_dir_all(workbench.parent().unwrap()).unwrap();
        fs::write(&workbench, "workbench").unwrap();
        fs::write(app.join(PRODUCT_JSON_NAME), "{}").unwrap();
        let found = resolve_app_dir(Some(&app), || panic!("unexpected external probe"));
        assert_eq!(found.as_ref(), Some(&app));
        let stale = root.path().join("previous");
        let found = resolve_app_dir(Some(&stale), || vec![stale.clone(), app.clone()]);
        assert_eq!(found.as_ref(), Some(&app));
    }

    #[test]
    fn cancelled_watcher_skips_patch_and_discovery() {
        let shutdown = CancellationToken::new();
        let watcher = shutdown.child_token();
        shutdown.cancel();
        let backend = SocketAddr::from(([127, 0, 0, 1], 1));
        assert_eq!(
            apply_if_active(backend, false, Some(&watcher)).unwrap(),
            None
        );
        assert_eq!(
            apply_if_active(backend, true, Some(&shutdown)).unwrap(),
            None
        );
    }

    fn sample_workbench(names: [&str; 8]) -> String {
        let [split_lhs, frag, jsx, bar, footer_fn, about_item, about_date_fn, cmd_title] = names;
        format!(
            concat!(
                r#"before {split_lhs}=u&&k==="split"?KR({frag},{{children:[{jsx}({bar},{{description:o,footnote:s,percentage:a,title:l}}),{jsx}({bar},{{footnote:i,muted:!0,percentage:n,title:r}})]}}):null "#,
                r#"mid O=KR(zs.Group,{{accessibleLabel:M,variant:"tinted",children:[{split_lhs},L,N]}}) "#,
                r#"mid {footer_fn}("div",{{className:"glass-foo glass-bar",children:["View more advanced analytics in the"," ",RT("a",{{className:"glass-link",href:d,onClick:h(d),children:"web dashboard"}}),"."]}}) "#,
                r#"mid t.date?jR({about_item},{{clipboardService:e,copyAriaLabel:v(9999,null),copyValue:t.date,title:t.date,children:jR($r,{{as:"p",color:"tertiary",size:"sm",children:{about_date_fn}(t.date)}})}}):null]}})]}}}})}} "#,
                r#"mid T=Hie(()=>{{t.writeText(n.copyText),o()}},[t,n.copyText,o]) "#,
                r#"mid const d=Hie(()=>{{e.executeCommand("update.checkForUpdate").catch(Qi)}},[e]) "#,
                r#"mid id:"update.checkForUpdate",title:{cmd_title},category:{{value:vi(Bi),original:vi(Bi)}},f1:!0,precondition:q8.isEqualTo("idle")}})}}async run(e){{return e.get(hw).checkForUpdates(!0)}} "#,
                "mid async showNativeAboutMessageBox(e,t){{const{{response:i}}=await this.nativeHostService.showMessageBox({{type:\"info\",message:e.productName,detail:`\n${{t}}`,buttons:[v(13058,null),v(13059,null)],targetWindowId:gs().vscodeWindowId}});i===0&&await this.clipboardService.writeText(e.copyText)}} end"
            ),
            split_lhs = split_lhs,
            frag = frag,
            jsx = jsx,
            bar = bar,
            footer_fn = footer_fn,
            about_item = about_item,
            about_date_fn = about_date_fn,
            cmd_title = cmd_title,
        )
    }

    #[test]
    fn patches_workbench_across_minified_versions_and_updates_checksum() {
        let v14 = sample_workbench(["D", "GYi", "IC", "xds", "Umt", "x3d", "KCf", "Ols"]);
        let v23 = sample_workbench(["x", "KYi", "C2", "Hds", "Wmt", "r6d", "L1f", "zls"]);
        let future = sample_workbench(["q9", "Z_f", "$j", "Bar9", "Div2", "Abt8", "Fmt3", "Ttl7"]);

        for (label, sample, expected_bar) in [
            ("v14", v14, "xds"),
            ("v23", v23, "Hds"),
            ("future", future, "Bar9"),
        ] {
            let (patched, report) =
                apply_workbench_patch(&sample, "http://127.0.0.1:61017/__byok-api__").unwrap();
            assert_eq!(
                report.matched_count(),
                8,
                "failed for {label}: {:?}",
                report.missed
            );
            assert!(patched.contains(PATCH_MARKER));
            assert!(patched.contains(&format!("xds:{expected_bar}")));
            assert!(patched.contains("__prismGateQuotaBars"));
            assert!(patched.contains("__prismGatePersonalUsage"));
            assert!(patched.contains("__prismGateAboutCard"));
            assert!(patched.contains("__prismGateFormatAboutCopy"));
            assert!(patched.contains("__prismGateTriggerUpdateCheck"));
        }

        let product = r#"{"version":"3.34.23","commit":"abc","checksums":{"vs/workbench/workbench.desktop.main.js":"old"}}"#;
        let (updated, checksum) = update_product_checksum(product, b"patched").unwrap();
        let parsed: Value = serde_json::from_str(&updated).unwrap();
        let expected = STANDARD_NO_PAD.encode(Sha256::digest(b"patched"));
        assert_eq!(checksum, expected);
        assert_eq!(parsed["checksums"][CHECKSUM_KEY], expected);
    }

    #[test]
    fn patches_molten_targets_with_dynamic_react_and_jsx_bindings() {
        let (csp, csp_hooks) = apply_molten_html_csp(
            r#"<meta content="connect-src 'self' ws: https://example.com;">"#,
        );
        assert_eq!(csp_hooks, 1);
        assert!(csp.contains("http://127.0.0.1:*"));
        assert!(csp.contains("http://localhost:*"));
        assert!(csp.contains(PATCH_MARKER));

        let sv_src = concat!(
            r#"const[a]=(0,R9.useState)(null);"#,
            r#"case`split`:{let e;e=(0,$.jsx)(BarX,{description:n.auto.description,footnote:n.auto.footnote,percentage:n.auto.percent,title:n.auto.label});"#,
            r#"r=(0,$.jsx)(BarX,{description:n.named.description,footnote:n.named.footnote,muted:!0,percentage:n.named.percent,title:n.named.label})}"#,
            r#"case`cursorModelsOnly`:{e=(0,$.jsx)(BarX,{description:n.auto.description,footnote:n.auto.footnote,percentage:n.auto.percent,title:n.auto.label})}"#,
            r#"c._(`Included in {planName}`);"#,
            r#"_=(0,$.jsx)(l.Body,{background:`elevated`,children:(0,$.jsx)(Y.Group,{accessibleLabel:f,children:g})})"#,
        );
        let (sv, sv_report) =
            apply_molten_settings_view_patch(sv_src, "http://127.0.0.1:61017/__byok-api__");
        assert_eq!(sv_report.matched_count(), 4, "{:?}", sv_report.missed);
        assert!(sv.contains("{Bar:BarX}"));
        assert!(sv.contains("(0,R9.useState)"));
        assert!(sv.contains("(0,$.jsx)"));
        assert!(sv.contains(PATCH_MARKER));

        let pu_src = concat!(
            r#"const[x]=(0,j.useState)(null);"#,
            r#"(0,z.jsx)(`div`,{...K,children:(0,z.jsx)(a,{components:{0:(0,z.jsx)(J,{url:`${i}/dashboard/analytics`})},id:`View more advanced analytics in the <0>web dashboard</0>.`})})"#,
        );
        let (pu, pu_report) =
            apply_molten_personal_usage_patch(pu_src, "http://127.0.0.1:61017/__byok-api__");
        assert_eq!(pu_report.matched_count(), 1, "{:?}", pu_report.missed);
        assert!(pu.contains("{Link:J,wrapperProps:K}"));
        assert!(pu.contains("(0,j.useState)"));
        assert!(pu.contains("(0,z.jsxs)"));

        let ab_src = concat!(
            r#"let h=(0,N.useRef)(null);"#,
            r#"y=()=>{i.moltenShell.writeClipboardText({text:n.copyText}),c()};"#,
            r#"H=n.date===null?null:(0,F.jsx)(le,{copyLabel:m({id:`ltiG80`}),copyValue:n.date,main:i,children:null});"#,
            r#"U=(0,F.jsxs)(`div`,{...ie,children:[L,V,H]});"#,
            r#"ce=(0,F.jsxs)(`div`,{ref:h,...E,"aria-labelledby":_,"data-component":`molten-about`,role:`dialog`,children:[D,$]});"#,
            r#"let n=await t.moltenAbout.describeAbout(),r=await t.moltenAbout.armAboutOpen();"#,
            r#"case`check`:u.runUpdateAction();return;"#,
        );
        let (ab, ab_report) =
            apply_molten_about_patch(ab_src, "http://127.0.0.1:61017/__byok-api__");
        assert_eq!(ab_report.matched_count(), 4, "{:?}", ab_report.missed);
        assert!(ab.contains("{main:i,rootRef:h}"));
        assert!(ab.contains("(0,N.useState)"));
        assert!(ab.contains("(0,F.jsxs)"));

        let ss_src = r#"function b0t(){window.moltenUpdate.runUpdateAction()}"#;
        let (ss, ss_report) =
            apply_molten_startup_shared_patch(ss_src, "http://127.0.0.1:61017/__byok-api__");
        assert_eq!(ss_report.matched_count(), 1, "{:?}", ss_report.missed);
        assert!(ss.contains("__prismGateMoltenUpdateCheck"));
    }

    #[test]
    fn patches_agent_host_daemon_background_completion_and_missing_image_recovery() {
        let daemon_src = concat!(
            "#!/usr/bin/env node\n",
            "let syntheticUserMessage=new UserMessage({text:completionMessage,messageId,",
            "selectedContext:srcMsg?.selectedContext?unredactCtx(srcMsg.selectedContext,PrivCap.UNSAFE_ALWAYS_ALLOWED):new SelCtx,",
            "mode:nextMode,isSimulatedMsg:true,simulatedMsgReason:SimReason.BACKGROUND_TASK_COMPLETION});\n",
            "async function f(ctx,blobStore,selectedImg){let imgBlobId,imgData,processedSelectedImage;",
            "if(selectedImg.dataOrBlobId?.case===\"data\"){}else if(selectedImg.dataOrBlobId?.case===\"blobId\"){",
            "if(imgBlobId=selectedImg.dataOrBlobId.value,imgData=await blobStore.\n",
            "getBlob(ctx,imgBlobId),!imgData)throw new Error(\"Image not found\");processedSelectedImage=selectedImg}",
            "return{selectedImage:processedSelectedImage,imgData};}\n"
        );
        let (patched, report) = apply_agent_host_daemon_patch(daemon_src);
        assert_eq!(report.matched_count(), 2, "{:?}", report.missed);
        assert!(patched.starts_with("#!/usr/bin/env node\n"));
        assert!(patched.contains("__prismGateDaemonSanitizeBgContext(unredactCtx(srcMsg.selectedContext,PrivCap.UNSAFE_ALWAYS_ALLOWED))"));
        assert!(patched.contains(
            "globalThis.__prismGateDaemonRecoverImage(selectedImg,imgBlobId,blobStore,ctx)"
        ));
        assert!(!patched.contains(r#"throw new Error("Image not found")"#));
        assert!(!patched.contains("readFile("));
        assert!(!patched.contains("setBlobLocallyOnly("));
        assert!(patched.contains("Please attach it again."));
        assert!(patched.contains("blobStore.getBlob(ctx,imgBlobId)"));
        assert!(has_any_marker("__PRISMGATE_UI_PATCH_V5__"));
        assert!(patched.ends_with(&format!(
            "globalThis.__prismGateDaemonPatchMarker=\"{PATCH_MARKER}\";\n"
        )));
    }

    #[test]
    fn refreshes_product_backup_and_reapplies_after_cursor_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let app_dir = dir.path().join("app");
        let backup_root = dir.path().join("backup");
        let wb_dir = app_dir.join("out/vs/workbench");
        let molten_assets = app_dir.join(MOLTEN_ASSETS_REL);
        fs::create_dir_all(&wb_dir).unwrap();
        fs::create_dir_all(&molten_assets).unwrap();

        let api_base = "http://127.0.0.1:61017/__byok-api__";
        let wb_v14 = sample_workbench(["D", "GYi", "IC", "xds", "Umt", "x3d", "KCf", "Ols"]);
        fs::write(app_dir.join(WORKBENCH_REL_PATH), &wb_v14).unwrap();
        fs::write(
            app_dir.join(PRODUCT_JSON_NAME),
            r#"{"version":"3.34.14","commit":"c14","checksums":{"vs/workbench/workbench.desktop.main.js":"orig14"}}"#,
        )
        .unwrap();

        let first = apply_to_app_dir_with_backup(&app_dir, &backup_root, api_base).unwrap();
        assert_eq!(first.applied_hooks, 8);
        assert!(!needs_reapply_with_backup(&app_dir, &backup_root, api_base).unwrap());

        let wb_v23 = sample_workbench(["x", "KYi", "C2", "Hds", "Wmt", "r6d", "L1f", "zls"]);
        fs::write(app_dir.join(WORKBENCH_REL_PATH), &wb_v23).unwrap();
        fs::write(
            app_dir.join(PRODUCT_JSON_NAME),
            r#"{"version":"3.34.23","commit":"c23","checksums":{"vs/workbench/workbench.desktop.main.js":"orig23"}}"#,
        )
        .unwrap();

        assert!(needs_reapply_with_backup(&app_dir, &backup_root, api_base).unwrap());
        let second = apply_to_app_dir_with_backup(&app_dir, &backup_root, api_base).unwrap();
        assert_eq!(second.applied_hooks, 8);
        assert!(!needs_reapply_with_backup(&app_dir, &backup_root, api_base).unwrap());

        let patched_product: Value =
            serde_json::from_str(&fs::read_to_string(app_dir.join(PRODUCT_JSON_NAME)).unwrap())
                .unwrap();
        assert_eq!(patched_product["version"], "3.34.23");
        assert_eq!(patched_product["commit"], "c23");

        assert!(restore_app_dir_with_backup(&app_dir, &backup_root).unwrap());
        let restored_product: Value =
            serde_json::from_str(&fs::read_to_string(app_dir.join(PRODUCT_JSON_NAME)).unwrap())
                .unwrap();
        assert_eq!(restored_product["version"], "3.34.23");
        assert_eq!(restored_product["checksums"][CHECKSUM_KEY], "orig23");
        assert_eq!(
            fs::read_to_string(app_dir.join(WORKBENCH_REL_PATH)).unwrap(),
            wb_v23
        );
    }

    #[test]
    fn native_presentation_never_restores_an_old_build_over_an_upgrade() {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("app");
        let backup = temp.path().join("backup");
        let workbench = app.join(WORKBENCH_REL_PATH);
        let product = app.join(PRODUCT_JSON_NAME);
        let original = sample_workbench(["D", "GYi", "IC", "xds", "Umt", "x3d", "KCf", "Ols"]);
        fs::create_dir_all(workbench.parent().unwrap()).unwrap();
        fs::write(&workbench, &original).unwrap();
        fs::write(
            &product,
            r#"{"version":"1","commit":"before","checksums":{}}"#,
        )
        .unwrap();
        assert!(!restore_app_dir_with_backup(&app, &backup).unwrap());
        assert!(!backup.exists());
        apply_to_app_dir_with_backup(&app, &backup, "http://127.0.0.1:3000").unwrap();
        let patched = fs::read(&workbench).unwrap();
        let metadata = fs::read(&product).unwrap();
        let mut upgraded: Value = serde_json::from_slice(&metadata).unwrap();
        upgraded["commit"] = Value::String("after".into());
        let updated = serde_json::to_vec(&upgraded).unwrap();
        fs::write(&product, &updated).unwrap();
        assert!(!restore_app_dir_with_backup(&app, &backup).unwrap());
        assert_eq!(fs::read(&product).unwrap(), updated);
        assert_eq!(fs::read(&workbench).unwrap(), patched);
        fs::write(&product, metadata).unwrap();
        assert!(restore_app_dir_with_backup(&app, &backup).unwrap());
        assert_eq!(fs::read_to_string(&workbench).unwrap(), original);
        assert!(!restore_app_dir_with_backup(&app, &backup).unwrap());
    }

    #[test]
    fn about_card_survives_changes_to_date_rendering() {
        let source = r#"p("div",{children:[j(Title,{children:t.productName}),j(Row,{clipboardService:e,copyAriaLabel:v(1,null),copyValue:t.version,title:t.version,children:j(Text,{children:n})}),t.date?j(Row,{clipboardService:e,copyAriaLabel:v(2,null),copyValue:t.date,children:j(Text,{size:"xs",children:fmt(t.date)})}):null]})"#;
        let (patched, report) = apply_workbench_patch(source, "http://127.0.0.1:3000").unwrap();
        assert!(report.matched.contains(&"about_card"));
        assert_eq!(
            patched
                .matches("j(globalThis.__prismGateAboutCard,{clipboardService:e})")
                .count(),
            1
        );
        assert!(patched.contains("size:\"xs\",children:fmt(t.date)"));
    }

    #[test]
    fn interrupted_restore_requires_a_matching_verified_workbench_backup() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("app");
        let backup = dir.path().join("backup");
        let api = "http://127.0.0.1:3000/__byok-api__";
        let workbench = app.join(WORKBENCH_REL_PATH);
        let original = sample_workbench(["x", "KYi", "C2", "Hds", "Wmt", "r6d", "L1f", "zls"]);
        let (product, _) = update_product_checksum(
            r#"{"version":"3.36.4","commit":"same","checksums":{}}"#,
            original.as_bytes(),
        )
        .unwrap();
        fs::create_dir_all(workbench.parent().unwrap()).unwrap();
        fs::write(&workbench, &original).unwrap();
        fs::write(app.join(PRODUCT_JSON_NAME), &product).unwrap();
        apply_to_app_dir_with_backup(&app, &backup, api).unwrap();
        let manifest = read_manifest(&backup);
        let meta = extract_product_meta(&fs::read_to_string(app.join(PRODUCT_JSON_NAME)).unwrap());
        assert!(
            interrupted_workbench_restore("different", &backup, &manifest, &meta)
                .unwrap()
                .is_none()
        );
        let mut different = meta.clone();
        different.commit = Some("another".into());
        assert!(
            interrupted_workbench_restore("", &backup, &manifest, &different)
                .unwrap()
                .is_none()
        );
        fs::write(&workbench, &original[..18]).unwrap();
        apply_to_app_dir_with_backup(&app, &backup, api).unwrap();
        assert!(fs::read_to_string(&workbench)
            .unwrap()
            .contains("globalThis.__prismGateAboutCard,"));
        assert!(restore_app_dir_with_backup(&app, &backup).unwrap());
        assert_eq!(fs::read_to_string(&workbench).unwrap(), original);
        assert_eq!(
            fs::read_to_string(app.join(PRODUCT_JSON_NAME)).unwrap(),
            product
        );
        fs::write(backup_file_path(&backup, WORKBENCH_REL_PATH), "damaged").unwrap();
        assert!(interrupted_workbench_restore("", &backup, &manifest, &meta)
            .unwrap()
            .is_none());
    }

    #[test]
    fn unmatched_desktop_keeps_backup_and_does_not_block_other_about_windows() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("app");
        let backup = dir.path().join("backup");
        let api = "http://127.0.0.1:3000/__byok-api__";
        let workbench = app.join(WORKBENCH_REL_PATH);
        let glass = app.join(GLASS_WORKBENCH_REL_PATH);
        let about = app.join(MOLTEN_ASSETS_REL).join("about-window-test.js");
        let original = sample_workbench(["x", "KYi", "C2", "Hds", "Wmt", "r6d", "L1f", "zls"]);
        let product = r#"{"version":"3.36.4","commit":"same","checksums":{"vs/workbench/workbench.desktop.main.js":"initial"}}"#;
        fs::create_dir_all(workbench.parent().unwrap()).unwrap();
        fs::create_dir_all(about.parent().unwrap()).unwrap();
        fs::create_dir_all(&backup).unwrap();
        let prior = backup_file_path(&backup, WORKBENCH_REL_PATH);
        fs::write(&prior, &original).unwrap();
        fs::write(&workbench, "let unknownLayout = true;").unwrap();
        fs::write(&glass, &original).unwrap();
        fs::write(app.join(PRODUCT_JSON_NAME), product).unwrap();
        fs::write(&about, concat!(
            r#"let h=(0,N.useRef)(null);y=()=>{i.moltenShell.writeClipboardText({text:n.copyText}),c()};"#,
            r#"H=(0,F.jsx)(le,{copyValue:n.date,main:i,children:null});U=(0,F.jsxs)(`div`,{...ie,children:[L,V,H]});"#,
            r#"ce=(0,F.jsxs)(`div`,{ref:h,...E,"aria-labelledby":_,"data-component":`molten-about`,children:[D,$]});"#,
        )).unwrap();
        apply_to_app_dir_with_backup(&app, &backup, api).unwrap();
        assert_eq!(fs::read_to_string(&prior).unwrap(), original);
        assert_eq!(
            fs::read_to_string(&workbench).unwrap(),
            "let unknownLayout = true;"
        );
        assert_eq!(
            fs::read_to_string(app.join(PRODUCT_JSON_NAME)).unwrap(),
            product
        );
        assert!(fs::read_to_string(&glass)
            .unwrap()
            .contains("globalThis.__prismGateAboutCard,"));
        assert!(fs::read_to_string(&about)
            .unwrap()
            .contains("globalThis.__prismGateMoltenAboutCard,"));
        assert!(!needs_reapply_with_backup(&app, &backup, api).unwrap());
        fs::write(&workbench, &original).unwrap();
        assert!(needs_reapply_with_backup(&app, &backup, api).unwrap());
        apply_to_app_dir_with_backup(&app, &backup, api).unwrap();
        assert!(file_tail_contains(&workbench, PATCH_MARKER));
        assert!(restore_app_dir_with_backup(&app, &backup).unwrap());
        assert_eq!(fs::read_to_string(&workbench).unwrap(), original);
        assert_eq!(
            fs::read_to_string(app.join(PRODUCT_JSON_NAME)).unwrap(),
            product
        );
    }

    #[test]
    fn verifies_real_cursor_app_copy_when_env_is_set() {
        let Ok(src_raw) = std::env::var("PRISMGATE_VERIFY_CURSOR_APP_DIR") else {
            return;
        };
        let src_dir = PathBuf::from(src_raw);
        let temp = tempfile::tempdir().unwrap();
        let copy_dir = temp.path().join("app");
        let backup_root = temp.path().join("backup");

        let mut to_copy = vec![
            WORKBENCH_REL_PATH.to_owned(),
            GLASS_WORKBENCH_REL_PATH.to_owned(),
            AGENT_HOST_DAEMON_REL_PATH.to_owned(),
            PRODUCT_JSON_NAME.to_owned(),
            MOLTEN_INDEX_HTML_REL.to_owned(),
            MOLTEN_POPOUT_HTML_REL.to_owned(),
        ];
        for prefix in [
            "settings-view-",
            "personal-usage-",
            "about-window-",
            "startup-shared-",
        ] {
            if let Some(rel) = find_molten_asset(&src_dir, prefix, None) {
                to_copy.push(rel);
            }
        }
        for rel in &to_copy {
            let src_file = src_dir.join(rel);
            if src_file.is_file() {
                let dst_file = copy_dir.join(rel);
                if let Some(parent) = dst_file.parent() {
                    fs::create_dir_all(parent).unwrap();
                }
                fs::copy(&src_file, &dst_file).unwrap();
            }
        }

        let api_base = "http://127.0.0.1:61017/__byok-api__";
        assert!(needs_reapply_with_backup(&copy_dir, &backup_root, api_base).unwrap());
        let outcome = apply_to_app_dir_with_backup(&copy_dir, &backup_root, api_base).unwrap();
        assert_eq!(outcome.applied_hooks, 30);
        assert!(!needs_reapply_with_backup(&copy_dir, &backup_root, api_base).unwrap());

        if let Ok(dump_raw) = std::env::var("PRISMGATE_VERIFY_DUMP_DIR") {
            let dump_dir = PathBuf::from(dump_raw);
            fs::create_dir_all(&dump_dir).unwrap();
            for rel in &to_copy {
                if rel.ends_with(".js") || rel.ends_with(".cjs") {
                    let src_patched = copy_dir.join(rel);
                    if src_patched.is_file() {
                        let name = rel.replace('/', "_");
                        fs::copy(&src_patched, dump_dir.join(name)).unwrap();
                    }
                }
            }
        }

        assert!(restore_app_dir_with_backup(&copy_dir, &backup_root).unwrap());
        for rel in &to_copy {
            let orig = src_dir.join(rel);
            let restored = copy_dir.join(rel);
            if orig.is_file() {
                assert_eq!(
                    fs::read(&orig).unwrap(),
                    fs::read(&restored).unwrap(),
                    "mismatch on {rel}"
                );
            }
        }
    }
}
