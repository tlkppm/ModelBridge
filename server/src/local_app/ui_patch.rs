use std::{
    collections::BTreeSet,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{config::managed_data_dir, Error, Result};

const PATCH_MARKER: &str = "__PRISMGATE_UI_PATCH_V2__";
const LEGACY_PATCH_MARKER: &str = "__PRISMGATE_UI_PATCH_V1__";
const WORKBENCH_REL_PATH: &str = "out/vs/workbench/workbench.desktop.main.js";
const GLASS_WORKBENCH_REL_PATH: &str = "out/vs/workbench/workbench.glass.main.js";
const PRODUCT_JSON_NAME: &str = "product.json";
const CHECKSUM_KEY: &str = "vs/workbench/workbench.desktop.main.js";
const MANIFEST_NAME: &str = "manifest.json";

const MOLTEN_INDEX_HTML_REL: &str = "molten/dist/renderer/index.html";
const MOLTEN_POPOUT_HTML_REL: &str = "molten/dist/renderer/popout-chat-window.html";
const MOLTEN_ASSETS_REL: &str = "molten/dist/renderer/assets";

const ANCHOR_FDD_SPLIT: &str = r#"D=u&&k==="split"?KR(GYi,{children:[IC(xds,{description:o,footnote:s,percentage:a,title:l}),IC(xds,{footnote:i,muted:!0,percentage:n,title:r})]}):null"#;
const REPLACE_FDD_SPLIT: &str = r#"D=u&&k==="split"?KR(GYi,{children:[IC(xds,{description:o,footnote:void 0,percentage:a,title:l}),IC(xds,{footnote:void 0,muted:!0,percentage:n,title:r})]}):null"#;

const ANCHOR_FDD_GROUP: &str =
    r#"O=KR(zs.Group,{accessibleLabel:M,variant:"tinted",children:[D,L,N]})"#;
const REPLACE_FDD_GROUP: &str = r#"O=KR(zs.Group,{accessibleLabel:M,variant:"tinted",children:[D,L,N,IC(globalThis.__prismGateQuotaBars,{xds})]})"#;

const ANCHOR_Y5F_FOOTER: &str = r#"Umt("div",{className:"glass-10cfkro glass-20eq2h glass-193t4r6 glass-fifm61 glass-19aaqeu",children:["View more advanced analytics in the"," ",RT("a",{className:"glass-l1v4ol glass-krqix3 glass-1sur9pj glass-1ypdohk",href:d,onClick:h(d),children:"web dashboard"}),"."]})"#;
const REPLACE_Y5F_FOOTER: &str = r#"RT(globalThis.__prismGatePersonalUsage,{onOpenUrl:h})"#;

const ANCHOR_RJF_TAIL: &str = r#"t.date?jR(x3d,{clipboardService:e,copyAriaLabel:v(4264,null),copyValue:t.date,title:t.date,children:jR($r,{as:"p",color:"tertiary",size:"sm",children:KCf(t.date)})}):null]})]})})}"#;
const REPLACE_RJF_TAIL: &str = r#"t.date?jR(x3d,{clipboardService:e,copyAriaLabel:v(4264,null),copyValue:t.date,title:t.date,children:jR($r,{as:"p",color:"tertiary",size:"sm",children:KCf(t.date)})}):null,jR(globalThis.__prismGateAboutCard,{clipboardService:e})]})]})})}"#;

const ANCHOR_AJF_COPY: &str = r#"T=Hie(()=>{t.writeText(n.copyText),o()},[t,n.copyText,o])"#;
const REPLACE_AJF_COPY: &str = r#"T=Hie(()=>{t.writeText(globalThis.__prismGateFormatAboutCopy(n.copyText)),o()},[t,n.copyText,o])"#;

const ANCHOR_IJF_UPDATE: &str =
    r#"const d=Hie(()=>{e.executeCommand("update.checkForUpdate").catch(Ji)},[e])"#;
const REPLACE_IJF_UPDATE: &str = r#"const d=Hie(()=>{globalThis.__prismGateTriggerUpdateCheck(false);e.executeCommand("update.checkForUpdate").catch(Ji)},[e])"#;

const ANCHOR_IDE_CMD_UPDATE: &str = r#"id:"update.checkForUpdate",title:Ols,category:{value:vi(Bi),original:vi(Bi)},f1:!0,precondition:q8.isEqualTo("idle")})}async run(e){return e.get(hw).checkForUpdates(!0)}"#;
const REPLACE_IDE_CMD_UPDATE: &str = r#"id:"update.checkForUpdate",title:Ols,category:{value:vi(Bi),original:vi(Bi)},f1:!0,precondition:q8.isEqualTo("idle")})}async run(e){globalThis.__prismGateTriggerUpdateCheck?.(true);return e.get(hw).checkForUpdates(!0)}"#;

const ANCHOR_IDE_NATIVE_ABOUT: &str = "async showNativeAboutMessageBox(e,t){const{response:i}=await this.nativeHostService.showMessageBox({type:\"info\",message:e.productName,detail:`\n${t}`,buttons:[v(13058,null),v(13059,null)],targetWindowId:gs().vscodeWindowId});i===0&&await this.clipboardService.writeText(e.copyText)}";
const REPLACE_IDE_NATIVE_ABOUT: &str = "async showNativeAboutMessageBox(e,t){const __pgDetail=globalThis.__prismGateFormatAboutCopy?globalThis.__prismGateFormatAboutCopy(t):t;const __pgCopy=globalThis.__prismGateFormatAboutCopy?globalThis.__prismGateFormatAboutCopy(e.copyText):e.copyText;const{response:i}=await this.nativeHostService.showMessageBox({type:\"info\",message:e.productName,detail:`\n${__pgDetail}`,buttons:[v(13058,null),v(13059,null)],targetWindowId:gs().vscodeWindowId});i===0&&await this.clipboardService.writeText(__pgCopy)}";

const ANCHOR_GLASS_SPLIT: &str = r#"x=u&&S==="split"?_3(Pqi,{children:[C2(gAo,{description:o,footnote:r,percentage:a,title:l}),C2(gAo,{footnote:n,muted:!0,percentage:i,title:s})]}):null"#;
const REPLACE_GLASS_SPLIT: &str = r#"x=u&&S==="split"?_3(Pqi,{children:[C2(gAo,{description:o,footnote:void 0,percentage:a,title:l}),C2(gAo,{footnote:void 0,muted:!0,percentage:i,title:s})]}):null"#;

const ANCHOR_GLASS_GROUP: &str =
    r#"O=_3(Pa.Group,{accessibleLabel:M,variant:"tinted",children:[x,L,N]})"#;
const REPLACE_GLASS_GROUP: &str = r#"O=_3(Pa.Group,{accessibleLabel:M,variant:"tinted",children:[x,L,N,C2(globalThis.__prismGateQuotaBars,{xds:gAo})]})"#;

const ANCHOR_GLASS_FOOTER: &str = r#"FUt("div",{className:"glass-10cfkro glass-20eq2h glass-193t4r6 glass-fifm61 glass-19aaqeu",children:["View more advanced analytics in the"," ",qP("a",{className:"glass-l1v4ol glass-krqix3 glass-1sur9pj glass-1ypdohk",href:d,onClick:h(d),children:"web dashboard"}),"."]})"#;
const REPLACE_GLASS_FOOTER: &str = r#"qP(globalThis.__prismGatePersonalUsage,{onOpenUrl:h})"#;

const ANCHOR_GLASS_ABOUT_TAIL: &str = r#"e.date?$3(oMg,{clipboardService:t,copyAriaLabel:E(4264,null),copyValue:e.date,title:e.date,children:$3(It,{as:"p",color:"tertiary",size:"sm",children:jfb(e.date)})}):null]})]})})}"#;
const REPLACE_GLASS_ABOUT_TAIL: &str = r#"e.date?$3(oMg,{clipboardService:t,copyAriaLabel:E(4264,null),copyValue:e.date,title:e.date,children:$3(It,{as:"p",color:"tertiary",size:"sm",children:jfb(e.date)})}):null,$3(globalThis.__prismGateAboutCard,{clipboardService:t})]})]})})}"#;

const ANCHOR_GLASS_ABOUT_COPY: &str =
    r#"k=H0e(()=>{e.writeText(i.copyText),o()},[e,i.copyText,o])"#;
const REPLACE_GLASS_ABOUT_COPY: &str = r#"k=H0e(()=>{e.writeText(globalThis.__prismGateFormatAboutCopy(i.copyText)),o()},[e,i.copyText,o])"#;

const ANCHOR_GLASS_ABOUT_UPDATE: &str =
    r#"const d=H0e(()=>{t.executeCommand("update.checkForUpdate").catch(Vn)},[t])"#;
const REPLACE_GLASS_ABOUT_UPDATE: &str = r#"const d=H0e(()=>{globalThis.__prismGateTriggerUpdateCheck(false);t.executeCommand("update.checkForUpdate").catch(Vn)},[t])"#;

const ANCHOR_GLASS_CMD_UPDATE: &str = r#"id:"update.checkForUpdate",title:sTa,category:{value:xi(Ki),original:xi(Ki)},f1:!0,precondition:H3.isEqualTo("idle")})}async run(t){return t.get(w5).checkForUpdates(!0)}"#;
const REPLACE_GLASS_CMD_UPDATE: &str = r#"id:"update.checkForUpdate",title:sTa,category:{value:xi(Ki),original:xi(Ki)},f1:!0,precondition:H3.isEqualTo("idle")})}async run(t){globalThis.__prismGateTriggerUpdateCheck?.(true);return t.get(w5).checkForUpdates(!0)}"#;

const ANCHOR_GLASS_NATIVE_ABOUT: &str = "async showNativeAboutMessageBox(t,e){const{response:n}=await this.nativeHostService.showMessageBox({type:\"info\",message:t.productName,detail:`\n${e}`,buttons:[E(13058,null),E(13059,null)],targetWindowId:No().vscodeWindowId});n===0&&await this.clipboardService.writeText(t.copyText)}";
const REPLACE_GLASS_NATIVE_ABOUT: &str = "async showNativeAboutMessageBox(t,e){const __pgDetail=globalThis.__prismGateFormatAboutCopy?globalThis.__prismGateFormatAboutCopy(e):e;const __pgCopy=globalThis.__prismGateFormatAboutCopy?globalThis.__prismGateFormatAboutCopy(t.copyText):t.copyText;const{response:n}=await this.nativeHostService.showMessageBox({type:\"info\",message:t.productName,detail:`\n${__pgDetail}`,buttons:[E(13058,null),E(13059,null)],targetWindowId:No().vscodeWindowId});n===0&&await this.clipboardService.writeText(__pgCopy)}";

const ANCHOR_MOLTEN_CSP: &str =
    "connect-src 'self' ws: blob: cursor-rpc-devtools: https://browser-intake-us5-datadoghq.com;";
const REPLACE_MOLTEN_CSP: &str = "connect-src 'self' ws: blob: cursor-rpc-devtools: http://127.0.0.1:* http://localhost:* https://browser-intake-us5-datadoghq.com;";

const ANCHOR_MOLTEN_SPLIT_AUTO: &str = r#"case`split`:{let e;t[0]!==n.auto.description||t[1]!==n.auto.footnote||t[2]!==n.auto.label||t[3]!==n.auto.percent?(e=(0,$.jsx)(Il,{description:n.auto.description,footnote:n.auto.footnote,percentage:n.auto.percent,title:n.auto.label})"#;
const REPLACE_MOLTEN_SPLIT_AUTO: &str = r#"case`split`:{let e;t[0]!==n.auto.description||t[1]!==n.auto.footnote||t[2]!==n.auto.label||t[3]!==n.auto.percent?(e=(0,$.jsx)(Il,{description:n.auto.description,footnote:null,percentage:n.auto.percent,title:n.auto.label})"#;

const ANCHOR_MOLTEN_SPLIT_NAMED: &str = r#"r=(0,$.jsx)(Il,{description:n.named.description,footnote:n.named.footnote,muted:!0,percentage:n.named.percent,title:n.named.label})"#;
const REPLACE_MOLTEN_SPLIT_NAMED: &str = r#"r=(0,$.jsx)(Il,{description:n.named.description,footnote:null,muted:!0,percentage:n.named.percent,title:n.named.label})"#;

const ANCHOR_MOLTEN_CURSOR_ONLY: &str = r#"case`cursorModelsOnly`:{let e;return t[13]!==n.auto.description||t[14]!==n.auto.footnote||t[15]!==n.auto.label||t[16]!==n.auto.percent?(e=(0,$.jsx)(Il,{description:n.auto.description,footnote:n.auto.footnote,percentage:n.auto.percent,title:n.auto.label})"#;
const REPLACE_MOLTEN_CURSOR_ONLY: &str = r#"case`cursorModelsOnly`:{let e;return t[13]!==n.auto.description||t[14]!==n.auto.footnote||t[15]!==n.auto.label||t[16]!==n.auto.percent?(e=(0,$.jsx)(Il,{description:n.auto.description,footnote:null,percentage:n.auto.percent,title:n.auto.label})"#;

const ANCHOR_MOLTEN_GROUP: &str = r#"g=(0,$.jsx)(l.Body,{background:`elevated`,children:(0,$.jsx)(Y.Group,{accessibleLabel:d,children:h})})"#;
const REPLACE_MOLTEN_GROUP: &str = r#"g=(0,$.jsx)(l.Body,{background:`elevated`,children:(0,$.jsxs)(Y.Group,{accessibleLabel:d,children:[h,(0,$.jsx)(globalThis.__prismGateMoltenQuotaBars,{Il})]})})"#;

const ANCHOR_MOLTEN_PU_CHART: &str = r#"(0,L.jsx)(`div`,{...W,children:(0,L.jsx)(a,{components:{0:(0,L.jsx)(K,{url:`${i}/dashboard/analytics`})},id:`View more advanced analytics in the <0>web dashboard</0>.`})})"#;
const REPLACE_MOLTEN_PU_CHART: &str =
    r#"(0,L.jsx)(globalThis.__prismGateMoltenPersonalUsage,{Link:K,wrapperProps:W})"#;

const ANCHOR_MOLTEN_ABOUT_COPY: &str =
    r#"v=()=>{i.moltenShell.writeClipboardText({text:r.copyText}),s()}"#;
const REPLACE_MOLTEN_ABOUT_COPY: &str = r#"v=()=>{i.moltenShell.writeClipboardText({text:globalThis.__prismGateFormatAboutCopy?globalThis.__prismGateFormatAboutCopy(r.copyText):r.copyText}),s()}"#;

const ANCHOR_MOLTEN_ABOUT_BODY: &str = r#"U=(0,P.jsxs)(`div`,{...I,children:[L,V,H]})"#;
const REPLACE_MOLTEN_ABOUT_BODY: &str = r#"U=(0,P.jsxs)(`div`,{...I,children:[L,V,H,(0,P.jsx)(globalThis.__prismGateMoltenAboutCard,{main:i,rootRef:f})]})"#;

const ANCHOR_MOLTEN_ABOUT_PRELOAD: &str =
    r#"let n=await t.moltenAbout.describeAbout(),r=await t.moltenAbout.armAboutOpen();"#;
const REPLACE_MOLTEN_ABOUT_PRELOAD: &str = r#"let n=await t.moltenAbout.describeAbout();await globalThis.__prismGatePreloadAbout?.();let r=await t.moltenAbout.armAboutOpen();"#;

const ANCHOR_MOLTEN_ABOUT_UPDATE: &str = r#"case`check`:n.runUpdateAction();return;"#;
const REPLACE_MOLTEN_ABOUT_UPDATE: &str =
    r#"case`check`:globalThis.__prismGateMoltenUpdateCheck?.(false);n.runUpdateAction();return;"#;

const ANCHOR_MOLTEN_GLOBAL_UPDATE: &str =
    r#"function M$t(){window.moltenUpdate.runUpdateAction()}"#;
const REPLACE_MOLTEN_GLOBAL_UPDATE: &str = r#"function M$t(){globalThis.__prismGateMoltenUpdateCheck?.(true);window.moltenUpdate.runUpdateAction()}"#;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PatchManifest {
    files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiPatchOutcome {
    pub app_dir: PathBuf,
    pub applied_hooks: usize,
}

pub fn ensure_applied(backend_addr: SocketAddr) -> Result<Option<UiPatchOutcome>> {
    let Some(app_dir) = detect_cursor_app_dir() else {
        tracing::debug!("Cursor installation directory not found; skipping UI patch");
        return Ok(None);
    };
    let api_base = format!("http://{backend_addr}/__byok-api__");
    apply_to_app_dir(&app_dir, &api_base).map(Some)
}

pub fn restore_if_patched() -> Result<bool> {
    let Some(app_dir) = detect_cursor_app_dir() else {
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
    text.contains(PATCH_MARKER) || text.contains(LEGACY_PATCH_MARKER)
}

fn read_pristine_and_ensure_backup(
    app_dir: &Path,
    backup_root: &Path,
    rel_path: &str,
) -> Result<Option<String>> {
    let target_path = app_dir.join(rel_path);
    if !target_path.is_file() {
        return Ok(None);
    }
    let backup_path = backup_file_path(backup_root, rel_path);
    let current = fs::read_to_string(&target_path)?;
    if has_any_marker(&current) {
        if backup_path.is_file() {
            return Ok(Some(fs::read_to_string(&backup_path)?));
        }
        return Err(Error::Config(format!(
            "patched file {rel_path} detected without original backup"
        )));
    }
    if let Some(parent) = backup_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&backup_path, current.as_bytes())?;
    Ok(Some(current))
}

fn write_if_changed(path: &Path, content: &str) -> Result<()> {
    if fs::read_to_string(path).ok().as_deref() != Some(content) {
        fs::write(path, content.as_bytes())?;
    }
    Ok(())
}

fn find_molten_asset(app_dir: &Path, prefix: &str) -> Option<String> {
    let dir = app_dir.join(MOLTEN_ASSETS_REL);
    let entries = fs::read_dir(&dir).ok()?;
    let mut matches = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(prefix) && name.ends_with(".js") {
            matches.push(format!("{MOLTEN_ASSETS_REL}/{name}"));
        }
    }
    matches.sort();
    matches.into_iter().next()
}

fn apply_to_app_dir(app_dir: &Path, api_base: &str) -> Result<UiPatchOutcome> {
    let workbench_path = app_dir.join(WORKBENCH_REL_PATH);
    let product_path = app_dir.join(PRODUCT_JSON_NAME);
    if !workbench_path.is_file() || !product_path.is_file() {
        return Err(Error::Config(format!(
            "Cursor app directory missing workbench or product.json: {}",
            app_dir.display()
        )));
    }

    let backup_root = app_backup_root(app_dir)?;
    fs::create_dir_all(&backup_root)?;

    let mut manifest_files: BTreeSet<String> =
        read_manifest(&backup_root).files.into_iter().collect();
    let mut total_hooks = 0_usize;

    let Some(pristine_wb) =
        read_pristine_and_ensure_backup(app_dir, &backup_root, WORKBENCH_REL_PATH)?
    else {
        return Err(Error::Config("missing workbench.desktop.main.js".into()));
    };
    let product_backup = backup_file_path(&backup_root, PRODUCT_JSON_NAME);
    if !product_backup.is_file() {
        fs::write(&product_backup, fs::read(&product_path)?)?;
    }

    let (patched_wb, wb_hooks) = apply_ide_patch(&pristine_wb, api_base)?;
    if wb_hooks == 0 {
        return Err(Error::Config(
            "no compatible Grok Build UI anchors matched; skipping UI patch".into(),
        ));
    }
    write_if_changed(&workbench_path, &patched_wb)?;
    manifest_files.insert(WORKBENCH_REL_PATH.to_owned());
    total_hooks += wb_hooks;

    let base_product_raw = fs::read_to_string(&product_backup)?;
    let updated_product = update_product_checksum(&base_product_raw, patched_wb.as_bytes())?;
    write_if_changed(&product_path, &updated_product)?;
    manifest_files.insert(PRODUCT_JSON_NAME.to_owned());

    if let Some(pristine_glass) =
        read_pristine_and_ensure_backup(app_dir, &backup_root, GLASS_WORKBENCH_REL_PATH)?
    {
        let (patched_glass, glass_hooks) = apply_glass_patch(&pristine_glass, api_base)?;
        if glass_hooks > 0 {
            write_if_changed(&app_dir.join(GLASS_WORKBENCH_REL_PATH), &patched_glass)?;
            manifest_files.insert(GLASS_WORKBENCH_REL_PATH.to_owned());
            total_hooks += glass_hooks;
        }
    }

    for html_rel in [MOLTEN_INDEX_HTML_REL, MOLTEN_POPOUT_HTML_REL] {
        if let Some(pristine_html) =
            read_pristine_and_ensure_backup(app_dir, &backup_root, html_rel)?
        {
            let (patched_html, hooks) = apply_molten_html_csp(&pristine_html);
            if hooks > 0 {
                write_if_changed(&app_dir.join(html_rel), &patched_html)?;
                manifest_files.insert(html_rel.to_owned());
                total_hooks += hooks;
            }
        }
    }

    if let Some(rel) = find_molten_asset(app_dir, "settings-view-") {
        if let Some(pristine) = read_pristine_and_ensure_backup(app_dir, &backup_root, &rel)? {
            let (patched, hooks) = apply_molten_settings_view_patch(&pristine, api_base);
            if hooks > 0 {
                write_if_changed(&app_dir.join(&rel), &patched)?;
                manifest_files.insert(rel);
                total_hooks += hooks;
            }
        }
    }

    if let Some(rel) = find_molten_asset(app_dir, "personal-usage-") {
        if let Some(pristine) = read_pristine_and_ensure_backup(app_dir, &backup_root, &rel)? {
            let (patched, hooks) = apply_molten_personal_usage_patch(&pristine, api_base);
            if hooks > 0 {
                write_if_changed(&app_dir.join(&rel), &patched)?;
                manifest_files.insert(rel);
                total_hooks += hooks;
            }
        }
    }

    if let Some(rel) = find_molten_asset(app_dir, "about-window-") {
        if let Some(pristine) = read_pristine_and_ensure_backup(app_dir, &backup_root, &rel)? {
            let (patched, hooks) = apply_molten_about_patch(&pristine, api_base);
            if hooks > 0 {
                write_if_changed(&app_dir.join(&rel), &patched)?;
                manifest_files.insert(rel);
                total_hooks += hooks;
            }
        }
    }

    if let Some(rel) = find_molten_asset(app_dir, "startup-shared-") {
        if let Some(pristine) = read_pristine_and_ensure_backup(app_dir, &backup_root, &rel)? {
            let (patched, hooks) = apply_molten_startup_shared_patch(&pristine, api_base);
            if hooks > 0 {
                write_if_changed(&app_dir.join(&rel), &patched)?;
                manifest_files.insert(rel);
                total_hooks += hooks;
            }
        }
    }

    write_manifest(
        &backup_root,
        &PatchManifest {
            files: manifest_files.into_iter().collect(),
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
    if !backup_root.is_dir() {
        return Ok(false);
    }

    let mut targets: BTreeSet<String> = read_manifest(&backup_root).files.into_iter().collect();
    targets.insert(WORKBENCH_REL_PATH.to_owned());
    targets.insert(PRODUCT_JSON_NAME.to_owned());

    let mut restored_any = false;
    for rel_path in targets {
        let backup_path = backup_file_path(&backup_root, &rel_path);
        let target_path = app_dir.join(&rel_path);
        if !backup_path.is_file() || !target_path.is_file() {
            continue;
        }
        if rel_path == PRODUCT_JSON_NAME {
            if restored_any {
                fs::copy(&backup_path, &target_path)?;
            }
            continue;
        }
        let current = fs::read_to_string(&target_path).unwrap_or_default();
        if has_any_marker(&current) {
            fs::copy(&backup_path, &target_path)?;
            restored_any = true;
        }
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

fn apply_replacements(source: &str, pairs: &[(&str, &str)]) -> (String, usize) {
    let mut patched = source.to_owned();
    let mut hooks = 0_usize;
    for &(anchor, replacement) in pairs {
        if patched.matches(anchor).count() == 1 {
            patched = patched.replacen(anchor, replacement, 1);
            hooks += 1;
        }
    }
    (patched, hooks)
}

fn apply_ide_patch(source: &str, api_base: &str) -> Result<(String, usize)> {
    let (mut patched, hooks) = apply_replacements(
        source,
        &[
            (ANCHOR_FDD_SPLIT, REPLACE_FDD_SPLIT),
            (ANCHOR_FDD_GROUP, REPLACE_FDD_GROUP),
            (ANCHOR_Y5F_FOOTER, REPLACE_Y5F_FOOTER),
            (ANCHOR_RJF_TAIL, REPLACE_RJF_TAIL),
            (ANCHOR_AJF_COPY, REPLACE_AJF_COPY),
            (ANCHOR_IJF_UPDATE, REPLACE_IJF_UPDATE),
            (ANCHOR_IDE_CMD_UPDATE, REPLACE_IDE_CMD_UPDATE),
            (ANCHOR_IDE_NATIVE_ABOUT, REPLACE_IDE_NATIVE_ABOUT),
        ],
    );
    if hooks > 0 {
        patched.push('\n');
        patched.push_str(&build_workbench_runtime_snippet(api_base));
    }
    Ok((patched, hooks))
}

fn apply_glass_patch(source: &str, api_base: &str) -> Result<(String, usize)> {
    let (mut patched, hooks) = apply_replacements(
        source,
        &[
            (ANCHOR_GLASS_SPLIT, REPLACE_GLASS_SPLIT),
            (ANCHOR_GLASS_GROUP, REPLACE_GLASS_GROUP),
            (ANCHOR_GLASS_FOOTER, REPLACE_GLASS_FOOTER),
            (ANCHOR_GLASS_ABOUT_TAIL, REPLACE_GLASS_ABOUT_TAIL),
            (ANCHOR_GLASS_ABOUT_COPY, REPLACE_GLASS_ABOUT_COPY),
            (ANCHOR_GLASS_ABOUT_UPDATE, REPLACE_GLASS_ABOUT_UPDATE),
            (ANCHOR_GLASS_CMD_UPDATE, REPLACE_GLASS_CMD_UPDATE),
            (ANCHOR_GLASS_NATIVE_ABOUT, REPLACE_GLASS_NATIVE_ABOUT),
        ],
    );
    if hooks > 0 {
        patched.push('\n');
        patched.push_str(&build_workbench_runtime_snippet(api_base));
    }
    Ok((patched, hooks))
}

fn apply_molten_html_csp(source: &str) -> (String, usize) {
    let (mut patched, hooks) =
        apply_replacements(source, &[(ANCHOR_MOLTEN_CSP, REPLACE_MOLTEN_CSP)]);
    if hooks > 0 {
        patched.push_str(&format!("\n<!-- {PATCH_MARKER} -->\n"));
    }
    (patched, hooks)
}

fn apply_molten_settings_view_patch(source: &str, api_base: &str) -> (String, usize) {
    let (mut patched, hooks) = apply_replacements(
        source,
        &[
            (ANCHOR_MOLTEN_SPLIT_AUTO, REPLACE_MOLTEN_SPLIT_AUTO),
            (ANCHOR_MOLTEN_SPLIT_NAMED, REPLACE_MOLTEN_SPLIT_NAMED),
            (ANCHOR_MOLTEN_CURSOR_ONLY, REPLACE_MOLTEN_CURSOR_ONLY),
            (ANCHOR_MOLTEN_GROUP, REPLACE_MOLTEN_GROUP),
        ],
    );
    if hooks > 0 {
        patched.push('\n');
        patched.push_str(&build_molten_quota_snippet(api_base));
    }
    (patched, hooks)
}

fn apply_molten_personal_usage_patch(source: &str, api_base: &str) -> (String, usize) {
    let (mut patched, hooks) =
        apply_replacements(source, &[(ANCHOR_MOLTEN_PU_CHART, REPLACE_MOLTEN_PU_CHART)]);
    if hooks > 0 {
        patched.push('\n');
        patched.push_str(&build_molten_personal_usage_snippet(api_base));
    }
    (patched, hooks)
}

fn apply_molten_about_patch(source: &str, api_base: &str) -> (String, usize) {
    let (mut patched, hooks) = apply_replacements(
        source,
        &[
            (ANCHOR_MOLTEN_ABOUT_COPY, REPLACE_MOLTEN_ABOUT_COPY),
            (ANCHOR_MOLTEN_ABOUT_BODY, REPLACE_MOLTEN_ABOUT_BODY),
            (ANCHOR_MOLTEN_ABOUT_PRELOAD, REPLACE_MOLTEN_ABOUT_PRELOAD),
            (ANCHOR_MOLTEN_ABOUT_UPDATE, REPLACE_MOLTEN_ABOUT_UPDATE),
        ],
    );
    if hooks > 0 {
        patched.push('\n');
        patched.push_str(&build_molten_about_snippet(api_base));
    }
    (patched, hooks)
}

fn apply_molten_startup_shared_patch(source: &str, api_base: &str) -> (String, usize) {
    let (mut patched, hooks) = apply_replacements(
        source,
        &[(ANCHOR_MOLTEN_GLOBAL_UPDATE, REPLACE_MOLTEN_GLOBAL_UPDATE)],
    );
    if hooks > 0 {
        patched.push('\n');
        patched.push_str(&build_molten_update_snippet(api_base));
    }
    (patched, hooks)
}

fn update_product_checksum(product_json: &str, workbench_bytes: &[u8]) -> Result<String> {
    let mut root: Value = serde_json::from_str(product_json)?;
    let checksum = STANDARD_NO_PAD.encode(Sha256::digest(workbench_bytes));
    if let Some(checksums) = root.get_mut("checksums").and_then(Value::as_object_mut) {
        checksums.insert(CHECKSUM_KEY.to_owned(), Value::String(checksum));
    }
    Ok(serde_json::to_string_pretty(&root)?)
}

fn build_workbench_runtime_snippet(api_base: &str) -> String {
    let api_base_json = serde_json::to_string(api_base).expect("valid JSON string");
    let template = r#"
import{useState as __pgUseState,useEffect as __pgUseEffect}from"./react-runtime/react/esm-index-production.js";
import{jsx as __pgJsx,jsxs as __pgJsxs,Fragment as __pgFrag}from"./react-runtime/react/esm-jsx-runtime-production.js";
(()=>{
const __PG_MARKER="__PRISMGATE_UI_PATCH_V2__";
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
globalThis.__prismGatePersonalUsage=function PrismGatePersonalUsage({onOpenUrl}){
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
__pgJsxs("div",{className:"glass-10cfkro glass-20eq2h glass-193t4r6 glass-fifm61 glass-19aaqeu",style:{marginTop:"8px"},children:[zh?"在 ":"View full analytics, logs and provider quotas in "," ",__pgJsx("a",{className:"glass-l1v4ol glass-krqix3 glass-1sur9pj glass-1ypdohk",href:consoleUrl,onClick:onOpenUrl?onOpenUrl(consoleUrl):void 0,children:"PrismGate Console"}),zh?" 查看完整统计、日志与配额池。":"."]})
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
    template.replace("__API_BASE__", &api_base_json)
}

fn build_molten_quota_snippet(api_base: &str) -> String {
    let api_base_json = serde_json::to_string(api_base).expect("valid JSON string");
    let template = r#"
(()=>{
const __PG_MARKER="__PRISMGATE_UI_PATCH_V2__";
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
globalThis.__prismGateMoltenQuotaBars=function PrismGateMoltenQuotaBars({Il}){
const[data,setData]=(0,Q.useState)(null);
(0,Q.useEffect)(()=>{
let alive=true;
const load=()=>__pgFetchPlan().then(next=>{if(alive&&next)setData(next)});
load();
const timer=setInterval(load,45000);
return()=>{alive=false;clearInterval(timer)};
},[]);
const bars=data&&Array.isArray(data.quota_bars)?data.quota_bars:[];
if(!bars.length||typeof Il!=="function")return null;
const zh=__pgIsZh();
return (0,$.jsx)($.Fragment,{children:bars.map((bar,idx)=>{
const winLabel=bar.window_label||(Array.isArray(bar.windows)&&bar.windows[0]?bar.windows[0].label:null);
const title=winLabel?bar.provider+" · "+winLabel:bar.provider;
const parts=[];
if(bar.plan)parts.push(bar.plan);
if(bar.account_count>1)parts.push(zh?bar.account_count+" 个账号":bar.account_count+" accounts");
const resetText=__pgFmtReset(bar.resets_at||(Array.isArray(bar.windows)&&bar.windows[0]?bar.windows[0].resets_at:null));
if(resetText)parts.push(zh?"重置 "+resetText:"resets "+resetText);
if(bar.spend_usd!=null&&bar.limit_usd!=null)parts.push(__pgFmtUsd(bar.spend_usd)+" / "+__pgFmtUsd(bar.limit_usd));
if(Array.isArray(bar.gateway_sources)&&bar.gateway_sources.length)parts.push(bar.gateway_sources.join(" + "));
return (0,$.jsx)(Il,{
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
    template.replace("__API_BASE__", &api_base_json)
}

fn build_molten_personal_usage_snippet(api_base: &str) -> String {
    let api_base_json = serde_json::to_string(api_base).expect("valid JSON string");
    let template = r#"
(()=>{
const __PG_MARKER="__PRISMGATE_UI_PATCH_V2__";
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
const[data,setData]=(0,A.useState)(null);
const[syncing,setSyncing]=(0,A.useState)(false);
const load=()=>fetch(__PG_API+"/api/bridge/plan-usage",{cache:"no-store"}).then(r=>r.ok?r.json():null).catch(()=>null);
(0,A.useEffect)(()=>{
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
return (0,L.jsxs)("div",{style:{display:"flex",flexDirection:"column",gap:"4px"},children:[
(0,L.jsxs)("div",{style:{display:"flex",alignItems:"center",justifyContent:"space-between",gap:"8px",fontSize:"12px"},children:[
(0,L.jsxs)("div",{style:{display:"flex",alignItems:"center",gap:"8px",minWidth:0,overflow:"hidden"},children:[
(0,L.jsx)("span",{style:{fontWeight:"500",color:"var(--cursor-text-primary, inherit)",overflow:"hidden",textOverflow:"ellipsis",whiteSpace:"nowrap"},children:item.model}),
(0,L.jsx)("span",{style:metaStyle,children:__pgFmtTokens(item.total_tokens)+" tok · "+item.calls+(zh?" 次":" calls")})
]}),
(0,L.jsxs)("div",{style:{display:"flex",alignItems:"center",gap:"10px",flexShrink:0},children:[
(0,L.jsx)("span",{style:metaStyle,children:priceLabel}),
(0,L.jsx)("span",{style:metaStyle,children:Math.round(Number(item.share_percent||0))+"%"}),
(0,L.jsx)("span",{style:{fontWeight:"600",minWidth:"52px",textAlign:"right",color:"var(--cursor-text-primary, inherit)"},children:__pgFmtUsd(item.cost_usd)})
]})
]}),
(0,L.jsx)("div",{style:{height:"4px",width:"100%",borderRadius:"999px",background:"var(--cursor-surface-300, rgba(255,255,255,0.08))",overflow:"hidden"},children:(0,L.jsx)("div",{style:{height:"100%",width:pct+"%",borderRadius:"999px",background:"var(--cursor-blue, #4c9aff)"}})})
]},item.model_id||item.model||idx);
});
return (0,L.jsxs)(L.Fragment,{children:[
models.length?(0,L.jsxs)("div",{style:cardStyle,children:[
(0,L.jsxs)("div",{style:headerStyle,children:[
(0,L.jsxs)("div",{style:{display:"flex",alignItems:"baseline",gap:"8px"},children:[
(0,L.jsx)("span",{style:titleStyle,children:zh?"模型用量与官方定价":"Model Usage & Pricing"}),
(0,L.jsx)("span",{style:metaStyle,children:pricingCount>0?pricingSource+" · "+pricingCount+(zh?" 个模型":" models"):pricingSource})
]}),
(0,L.jsxs)("div",{style:{display:"flex",alignItems:"center",gap:"10px"},children:[
(0,L.jsx)("button",{type:"button",onClick:triggerSync,disabled:syncing,style:btnStyle,children:syncing?(zh?"同步中...":"Syncing..."):(zh?"同步官方定价":"Sync Official Prices")}),
(0,L.jsx)("span",{style:{fontSize:"13px",fontWeight:"600",color:"var(--cursor-text-primary, inherit)"},children:__pgFmtUsd(totalCost)})
]})
]}),
(0,L.jsx)("div",{style:{display:"flex",flexDirection:"column",gap:"9px"},children:rows})
]}):null,
(0,L.jsxs)("div",{...wrapperProps,style:{marginTop:"8px"},children:[zh?"在 ":"View full analytics, logs and provider quotas in "," ",(0,L.jsx)(Link,{url:consoleUrl,children:"PrismGate Console"}),zh?" 查看完整统计、日志与配额池。":"."]})
]});
};
})();
"#;
    template.replace("__API_BASE__", &api_base_json)
}

fn build_molten_about_snippet(api_base: &str) -> String {
    let api_base_json = serde_json::to_string(api_base).expect("valid JSON string");
    let template = r#"
(()=>{
const __PG_MARKER="__PRISMGATE_UI_PATCH_V2__";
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
const[info,setInfo]=(0,N.useState)(globalThis.__prismGateAboutData);
const[copied,setCopied]=(0,N.useState)(false);
const[checking,setChecking]=(0,N.useState)(false);
const refit=()=>{
try{
const el=rootRef&&rootRef.current;
if(el&&main&&main.moltenAbout){
main.moltenAbout.revealAboutWindow({contentSize:{width:380,height:Math.ceil(el.scrollHeight)}}).catch(()=>{});
}
}catch{}
};
(0,N.useEffect)(()=>{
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
return (0,P.jsxs)("div",{style:{marginTop:"10px",paddingTop:"10px",borderTop:"1px solid var(--cursor-stroke-tertiary, rgba(255,255,255,0.1))",display:"flex",flexDirection:"column",alignItems:"center",gap:"4px",width:"100%"},children:[
(0,P.jsxs)("div",{style:{display:"flex",alignItems:"center",gap:"6px",fontSize:"12px",fontWeight:"600",color:"var(--cursor-text-primary, inherit)"},children:[
(0,P.jsx)("span",{children:info.app_name+" v"+info.version}),
(0,P.jsx)("button",{type:"button",onClick:onCopy,style:{fontSize:"10px",padding:"1px 6px",borderRadius:"4px",border:"1px solid var(--cursor-stroke-tertiary, rgba(255,255,255,0.16))",background:"transparent",color:"var(--cursor-text-secondary, inherit)",cursor:"pointer"},children:copied?(zh?"已复制":"Copied"):(zh?"复制":"Copy")})
]}),
(0,P.jsx)("div",{style:{fontSize:"11px",color:"var(--cursor-text-tertiary, rgba(255,255,255,0.6))",textAlign:"center"},children:info.runtime_mode+" · "+gateways+" · "+info.enabled_models+(zh?" 个模型":" models")}),
checking?(0,P.jsx)("div",{style:{fontSize:"11px",color:"var(--cursor-text-secondary, rgba(255,255,255,0.75))"},children:zh?"正在检查 PrismGate 更新...":"Checking PrismGate updates..."}):update.available&&update.latest_version?(0,P.jsx)("a",{href:update.release_url||info.console_url,target:"_blank",rel:"noreferrer",onClick:onOpenRelease,style:{fontSize:"11px",fontWeight:"500",color:"var(--cursor-blue, #60a5fa)",textDecoration:"underline"},children:zh?"PrismGate v"+update.latest_version+" 可用":"PrismGate v"+update.latest_version+" available"}):update.checked?(0,P.jsx)("div",{style:{fontSize:"11px",color:"var(--cursor-text-tertiary, rgba(255,255,255,0.55))"},children:zh?"PrismGate 已是最新版本":"PrismGate is up to date"}):null
]});
};
})();
"#;
    template.replace("__API_BASE__", &api_base_json)
}

fn build_molten_update_snippet(api_base: &str) -> String {
    let api_base_json = serde_json::to_string(api_base).expect("valid JSON string");
    let template = r#"
(()=>{
const __PG_MARKER="__PRISMGATE_UI_PATCH_V2__";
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
    template.replace("__API_BASE__", &api_base_json)
}

pub fn detect_cursor_app_dir() -> Option<PathBuf> {
    candidate_cursor_app_dirs().into_iter().find(|candidate| {
        candidate.join(WORKBENCH_REL_PATH).is_file() && candidate.join(PRODUCT_JSON_NAME).is_file()
    })
}

#[cfg(target_os = "windows")]
fn candidate_cursor_app_dirs() -> Vec<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let mut dirs = Vec::new();

    let mut ps = std::process::Command::new("powershell");
    ps.creation_flags(CREATE_NO_WINDOW);
    if let Ok(output) = ps
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-CimInstance Win32_Process -Filter \"Name='Cursor.exe'\" | Select-Object -First 1 -ExpandProperty ExecutablePath)",
        ])
        .output()
    {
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
    if let Ok(output) = where_cmd.arg("cursor").output() {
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
fn candidate_cursor_app_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from(
        "/Applications/Cursor.app/Contents/Resources/app",
    )];
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join("Applications/Cursor.app/Contents/Resources/app"));
    }
    dirs
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn candidate_cursor_app_dirs() -> Vec<PathBuf> {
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
    fn patches_all_ide_anchors_and_updates_product_checksum() {
        let sample = format!(
            "before {ANCHOR_FDD_SPLIT} mid {ANCHOR_FDD_GROUP} mid {ANCHOR_Y5F_FOOTER} mid {ANCHOR_RJF_TAIL} mid {ANCHOR_AJF_COPY} mid {ANCHOR_IJF_UPDATE} mid {ANCHOR_IDE_CMD_UPDATE} mid {ANCHOR_IDE_NATIVE_ABOUT} end"
        );
        let (patched, count) =
            apply_ide_patch(&sample, "http://127.0.0.1:61017/__byok-api__").unwrap();
        assert_eq!(count, 8);
        assert!(patched.contains(PATCH_MARKER));
        assert!(patched.contains("__prismGateQuotaBars"));
        assert!(patched.contains("__prismGatePersonalUsage"));
        assert!(patched.contains("__prismGateAboutCard"));
        assert!(patched.contains("__prismGateFormatAboutCopy"));
        assert!(patched.contains("__prismGateTriggerUpdateCheck"));

        let product = r#"{"nameShort":"Grok Build","checksums":{"vs/workbench/workbench.desktop.main.js":"old"}}"#;
        let updated = update_product_checksum(product, patched.as_bytes()).unwrap();
        let parsed: Value = serde_json::from_str(&updated).unwrap();
        let expected = STANDARD_NO_PAD.encode(Sha256::digest(patched.as_bytes()));
        assert_eq!(
            parsed["checksums"]["vs/workbench/workbench.desktop.main.js"],
            expected
        );
    }

    #[test]
    fn patches_all_glass_anchors() {
        let sample = format!(
            "before {ANCHOR_GLASS_SPLIT} mid {ANCHOR_GLASS_GROUP} mid {ANCHOR_GLASS_FOOTER} mid {ANCHOR_GLASS_ABOUT_TAIL} mid {ANCHOR_GLASS_ABOUT_COPY} mid {ANCHOR_GLASS_ABOUT_UPDATE} mid {ANCHOR_GLASS_CMD_UPDATE} mid {ANCHOR_GLASS_NATIVE_ABOUT} end"
        );
        let (patched, count) =
            apply_glass_patch(&sample, "http://127.0.0.1:61017/__byok-api__").unwrap();
        assert_eq!(count, 8);
        assert!(patched.contains(PATCH_MARKER));
        assert!(patched.contains("xds:gAo"));
    }

    #[test]
    fn patches_all_molten_targets() {
        let (csp, csp_hooks) =
            apply_molten_html_csp(&format!("<meta content=\"{ANCHOR_MOLTEN_CSP}\">"));
        assert_eq!(csp_hooks, 1);
        assert!(csp.contains("http://127.0.0.1:*"));
        assert!(csp.contains(PATCH_MARKER));

        let sv_src = format!(
            "a {ANCHOR_MOLTEN_SPLIT_AUTO} b {ANCHOR_MOLTEN_SPLIT_NAMED} c {ANCHOR_MOLTEN_CURSOR_ONLY} d {ANCHOR_MOLTEN_GROUP} e"
        );
        let (sv, sv_hooks) =
            apply_molten_settings_view_patch(&sv_src, "http://127.0.0.1:61017/__byok-api__");
        assert_eq!(sv_hooks, 4);
        assert!(sv.contains("__prismGateMoltenQuotaBars"));

        let (pu, pu_hooks) = apply_molten_personal_usage_patch(
            &format!("x {ANCHOR_MOLTEN_PU_CHART} y"),
            "http://127.0.0.1:61017/__byok-api__",
        );
        assert_eq!(pu_hooks, 1);
        assert!(pu.contains("__prismGateMoltenPersonalUsage"));

        let ab_src = format!(
            "a {ANCHOR_MOLTEN_ABOUT_COPY} b {ANCHOR_MOLTEN_ABOUT_BODY} c {ANCHOR_MOLTEN_ABOUT_PRELOAD} d {ANCHOR_MOLTEN_ABOUT_UPDATE} e"
        );
        let (ab, ab_hooks) =
            apply_molten_about_patch(&ab_src, "http://127.0.0.1:61017/__byok-api__");
        assert_eq!(ab_hooks, 4);
        assert!(ab.contains("__prismGateMoltenAboutCard"));

        let (ss, ss_hooks) = apply_molten_startup_shared_patch(
            &format!("x {ANCHOR_MOLTEN_GLOBAL_UPDATE} y"),
            "http://127.0.0.1:61017/__byok-api__",
        );
        assert_eq!(ss_hooks, 1);
        assert!(ss.contains("__prismGateMoltenUpdateCheck"));
    }
}
