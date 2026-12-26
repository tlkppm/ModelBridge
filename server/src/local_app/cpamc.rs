use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::{json, Value};
use tokio::process::Command;

use crate::{
    model::ModelType,
    store::{ProviderConnection, ProviderConnectionInput, Store},
    Result,
};

pub const DEFAULT_CPAMC_NAME: &str = "CPAMC";
pub(crate) const DEFAULT_PORT: u16 = 8317;
const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CpamcConfig {
    pub port: u16,
    pub api_key: Option<String>,
    pub management_key: Option<String>,
    pub auth_dir: Option<PathBuf>,
    pub proxy_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedCpamc {
    pub origin: String,
    pub base_url: String,
    pub port: u16,
    pub api_key: String,
    pub management_key: Option<String>,
    pub auth_dir: Option<PathBuf>,
    pub proxy_url: Option<String>,
}

pub async fn detect_running() -> Option<DetectedCpamc> {
    let exe_dir = running_cpamc_dir().await?;
    let config = load_config_from_candidates(exe_dir.as_deref()).unwrap_or(CpamcConfig {
        port: DEFAULT_PORT,
        api_key: None,
        management_key: None,
        auth_dir: default_auth_dir(),
        proxy_url: None,
    });
    let origin = format!("http://127.0.0.1:{}", config.port);
    if !probe_cpamc_origin(&origin).await {
        return None;
    }
    Some(DetectedCpamc {
        base_url: format!("{origin}/v1"),
        origin,
        port: config.port,
        api_key: config.api_key.unwrap_or_default(),
        management_key: config.management_key,
        auth_dir: config.auth_dir.or_else(default_auth_dir),
        proxy_url: config.proxy_url,
    })
}

pub async fn load_local_config() -> Option<CpamcConfig> {
    let exe_dir = running_cpamc_dir().await.flatten();
    load_config_from_candidates(exe_dir.as_deref())
}

pub fn is_cpamc_provider(provider: &ProviderConnection) -> bool {
    is_cpamc_connection(&provider.name, &provider.base_url)
}

pub async fn sync_cpamc_provider(store: &Store) -> Result<Option<ProviderConnection>> {
    if store.cpamc_auto_dismissed().await? {
        return Ok(None);
    }
    let Some(detected) = detect_running().await else {
        return Ok(None);
    };
    let existing = store.provider_connections().await?;
    if existing.iter().any(|provider| {
        normalize_origin(&provider.base_url)
            .is_some_and(|origin| origin.eq_ignore_ascii_case(&detected.origin))
            || provider
                .name
                .trim()
                .eq_ignore_ascii_case(DEFAULT_CPAMC_NAME)
    }) {
        return Ok(None);
    }
    let input = ProviderConnectionInput {
        name: DEFAULT_CPAMC_NAME.into(),
        model_type: ModelType::OpenAi,
        base_url: detected.base_url,
        use_full_url: false,
        api_key: detected.api_key,
        custom_headers_enabled: false,
        custom_headers: json!({}),
    };
    let created = store.create_provider_connection(&input).await?;
    tracing::info!(
        provider_id = %created.provider_id,
        base_url = %created.base_url,
        "auto-registered running CPAMC gateway as provider connection"
    );
    Ok(Some(created))
}

pub fn is_cpamc_connection(name: &str, base_url: &str) -> bool {
    let lower_name = name.trim().to_ascii_lowercase();
    if lower_name.contains("cpamc")
        || lower_name.contains("cliproxy")
        || lower_name.contains("cli-proxy")
        || lower_name.contains("cli proxy")
    {
        return true;
    }
    if let Ok(url) = reqwest::Url::parse(base_url.trim()) {
        if let Some(host) = url.host_str() {
            let local = matches!(host, "127.0.0.1" | "localhost" | "::1");
            if local && url.port_or_known_default() == Some(DEFAULT_PORT) {
                return true;
            }
        }
    }
    false
}

pub fn normalize_origin(base_url: &str) -> Option<String> {
    let url = reqwest::Url::parse(base_url.trim()).ok()?;
    let host = url.host_str()?;
    let scheme = url.scheme();
    match url.port() {
        Some(port) => Some(format!("{scheme}://{host}:{port}")),
        None => Some(format!("{scheme}://{host}")),
    }
}

pub async fn probe_cpamc_origin(origin: &str) -> bool {
    let client = match reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(PROBE_TIMEOUT)
        .build()
    {
        Ok(client) => client,
        Err(_) => return false,
    };
    let url = format!("{}/", origin.trim_end_matches('/'));
    let response = match client.get(url).send().await {
        Ok(response) if response.status().is_success() => response,
        _ => return false,
    };
    let body: Value = match response.json().await {
        Ok(body) => body,
        Err(_) => return false,
    };
    body.get("message")
        .and_then(Value::as_str)
        .is_some_and(|message| message.to_ascii_lowercase().contains("cli proxy api"))
}

pub(crate) async fn is_present() -> bool {
    super::gateway_binary_exists("cli-proxy-api")
        || config_candidates(None).iter().any(|path| path.is_file())
        || running_cpamc_dir().await.is_some()
        || probe_cpamc_origin(&format!("http://127.0.0.1:{DEFAULT_PORT}")).await
}

fn config_candidates(exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = exe_dir {
        candidates.push(dir.join("config.yaml"));
        candidates.push(dir.join("config.yml"));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".cli-proxy-api").join("config.yaml"));
        candidates.push(
            home.join(".config")
                .join("cli-proxy-api")
                .join("config.yaml"),
        );
    }
    candidates
}

fn load_config_from_candidates(exe_dir: Option<&Path>) -> Option<CpamcConfig> {
    for path in config_candidates(exe_dir) {
        if let Ok(raw) = fs::read_to_string(&path) {
            return Some(parse_cpamc_yaml(&raw));
        }
    }
    None
}

fn parse_cpamc_yaml(raw: &str) -> CpamcConfig {
    let mut port = DEFAULT_PORT;
    let mut api_key: Option<String> = None;
    let mut management_key: Option<String> = None;
    let mut auth_dir: Option<PathBuf> = None;
    let mut proxy_url: Option<String> = None;

    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut in_api_keys_list = false;
    let mut api_keys_indent: usize = 0;

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start().len();

        if in_api_keys_list {
            if indent >= api_keys_indent && trimmed.starts_with('-') {
                let item = clean_yaml_scalar(trimmed.trim_start_matches('-'));
                if api_key.is_none() && !item.is_empty() {
                    api_key = Some(item);
                }
                continue;
            }
            if indent <= api_keys_indent && !trimmed.starts_with('-') {
                in_api_keys_list = false;
            }
        }

        while stack
            .last()
            .is_some_and(|(top_indent, _)| *top_indent >= indent)
        {
            stack.pop();
        }

        let Some((key_raw, val_raw)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key_raw.trim();
        let val = clean_yaml_scalar(val_raw);

        let mut path = stack
            .iter()
            .map(|(_, segment)| segment.as_str())
            .collect::<Vec<_>>();
        path.push(key);
        let full_path = path.join(".");

        if val.is_empty() {
            if full_path == "access.api-keys" || full_path == "api-keys" {
                in_api_keys_list = true;
                api_keys_indent = indent;
            }
            stack.push((indent, key.to_owned()));
            continue;
        }

        match full_path.as_str() {
            "server.port" | "port" => {
                if let Ok(parsed) = val.parse::<u16>() {
                    if parsed > 0 {
                        port = parsed;
                    }
                }
            }
            "access.api-keys" | "api-keys" => {
                if let Some(first) = parse_inline_yaml_list_first(&val) {
                    if api_key.is_none() {
                        api_key = Some(first);
                    }
                }
            }
            "management.secret-key" | "remote-management.secret-key" if !val.starts_with("$2") => {
                management_key = Some(val);
            }
            "oauth.auth-dir" | "auth-dir" => {
                auth_dir = Some(expand_home_dir(&val));
            }
            "requests.proxy-url" | "proxy-url" => {
                proxy_url = Some(val);
            }
            _ => {}
        }
    }

    CpamcConfig {
        port,
        api_key,
        management_key,
        auth_dir: auth_dir.or_else(default_auth_dir),
        proxy_url,
    }
}

fn clean_yaml_scalar(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return rest[..end].to_owned();
        }
    }
    if let Some(rest) = trimmed.strip_prefix('\'') {
        if let Some(end) = rest.find('\'') {
            return rest[..end].to_owned();
        }
    }
    let without_comment = trimmed
        .split_once(" #")
        .map(|(head, _)| head)
        .unwrap_or(trimmed);
    without_comment
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .to_owned()
}

fn parse_inline_yaml_list_first(raw: &str) -> Option<String> {
    let inner = raw.trim().strip_prefix('[')?.strip_suffix(']')?;
    inner
        .split(',')
        .map(clean_yaml_scalar)
        .find(|item| !item.is_empty())
}

fn expand_home_dir(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(raw)
}

fn default_auth_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".cli-proxy-api"))
}

#[cfg(target_os = "windows")]
async fn running_cpamc_dir() -> Option<Option<PathBuf>> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let mut check = Command::new("tasklist");
    check.creation_flags(CREATE_NO_WINDOW);
    let output = check
        .args(["/FI", "IMAGENAME eq cli-proxy-api.exe", "/NH", "/FO", "CSV"])
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    if !String::from_utf8_lossy(&output.stdout)
        .to_ascii_lowercase()
        .contains("cli-proxy-api.exe")
    {
        return None;
    }

    let mut ps = Command::new("powershell");
    ps.creation_flags(CREATE_NO_WINDOW);
    let ps_out = ps
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-CimInstance Win32_Process -Filter \"Name='cli-proxy-api.exe'\" | Select-Object -First 1 -ExpandProperty ExecutablePath)",
        ])
        .output()
        .await
        .ok();
    let exe_dir = ps_out.filter(|out| out.status.success()).and_then(|out| {
        let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if text.is_empty() {
            None
        } else {
            PathBuf::from(text).parent().map(Path::to_path_buf)
        }
    });
    Some(exe_dir)
}

#[cfg(not(target_os = "windows"))]
async fn running_cpamc_dir() -> Option<Option<PathBuf>> {
    let output = Command::new("pgrep")
        .args(["-x", "cli-proxy-api"])
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let pid = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let exe_dir = pid.and_then(|id| {
        fs::read_link(format!("/proc/{id}/exe"))
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf))
    });
    Some(exe_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v8_cpamc_yaml_layout() {
        let yaml = r#"
config-version: 8
server:
  port: 8317
management:
  secret-key: "$2a$10$hashed"
access:
  api-keys:
    - "sk-cpamc-local-123"
requests:
  proxy-url: "http://127.0.0.1:10808"
oauth:
  auth-dir: "~/.cli-proxy-api"
"#;
        let parsed = parse_cpamc_yaml(yaml);
        assert_eq!(parsed.port, 8317);
        assert_eq!(parsed.api_key.as_deref(), Some("sk-cpamc-local-123"));
        assert_eq!(parsed.management_key, None);
        assert_eq!(parsed.proxy_url.as_deref(), Some("http://127.0.0.1:10808"));
        assert!(parsed
            .auth_dir
            .as_deref()
            .unwrap()
            .ends_with(".cli-proxy-api"));
    }

    #[test]
    fn parses_legacy_cpamc_yaml_layout_with_plaintext_management_key() {
        let yaml = r#"
port: 9317
remote-management:
  secret-key: "plain-admin-secret"
api-keys: ["sk-legacy-1", "sk-legacy-2"]
"#;
        let parsed = parse_cpamc_yaml(yaml);
        assert_eq!(parsed.port, 9317);
        assert_eq!(parsed.api_key.as_deref(), Some("sk-legacy-1"));
        assert_eq!(parsed.management_key.as_deref(), Some("plain-admin-secret"));
    }

    #[test]
    fn identifies_cpamc_connections_by_name_or_default_port() {
        assert!(is_cpamc_connection("CPAMC", "http://127.0.0.1:9000/v1"));
        assert!(is_cpamc_connection(
            "Local Proxy",
            "http://127.0.0.1:8317/v1"
        ));
        assert!(!is_cpamc_connection("Magpie", "http://127.0.0.1:3425/v1"));
    }
}
