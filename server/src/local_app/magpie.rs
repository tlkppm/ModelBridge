use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use tokio::process::Command;

use crate::{
    model::ModelType,
    store::{ProviderConnection, ProviderConnectionInput, Store},
    Result,
};

pub const MAGPIE_PROVIDER_NAME: &str = "Magpie";
pub(crate) const DEFAULT_MAGPIE_PORT: u16 = 3425;
const DEFAULT_MAGPIE_API_KEY: &str = "magpie-local";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedMagpieGateway {
    pub base_url: String,
    pub port: u16,
    pub pid: Option<u32>,
    pub version: Option<String>,
    pub api_key: String,
}

#[derive(Deserialize)]
struct MagpieGatewayFile {
    addr: Option<String>,
    pid: Option<u32>,
    version: Option<String>,
}

#[derive(Deserialize)]
struct MagpieCallerKey {
    secret: Option<String>,
}

#[derive(Deserialize)]
struct MagpieRootProbe {
    name: Option<String>,
    pid: Option<u32>,
    version: Option<String>,
}

pub async fn sync_magpie_provider(store: &Store) -> Result<Option<ProviderConnection>> {
    if store.magpie_auto_dismissed().await.unwrap_or(false) {
        return Ok(None);
    }
    let Some(detected) = detect_running_magpie().await else {
        return Ok(None);
    };
    let existing = store.provider_connections().await?;
    if existing.iter().any(|provider| {
        provider.name.eq_ignore_ascii_case(MAGPIE_PROVIDER_NAME)
            || same_magpie_endpoint(&provider.base_url, detected.port)
    }) {
        return Ok(None);
    }
    let input = ProviderConnectionInput {
        name: MAGPIE_PROVIDER_NAME.to_owned(),
        model_type: ModelType::OpenAi,
        base_url: detected.base_url.clone(),
        use_full_url: false,
        api_key: detected.api_key,
        custom_headers_enabled: false,
        custom_headers: json!({}),
    };
    let created = store.create_provider_connection(&input).await?;
    tracing::info!(
        base_url = %created.base_url,
        version = detected.version.as_deref().unwrap_or("unknown"),
        "auto-registered running Magpie gateway as provider connection"
    );
    Ok(Some(created))
}

pub(crate) async fn is_present() -> bool {
    super::gateway_binary_exists("magpie")
        || super::gateway_binary_exists("magpie-cli")
        || magpie_config_dir().is_some_and(|dir| {
            dir.join("gateway.json").is_file() || dir.join("caller-keys.json").is_file()
        })
        || is_magpie_process_running(None).await
        || probe_magpie_root(DEFAULT_MAGPIE_PORT)
            .await
            .and_then(|probe| probe.name)
            .is_some_and(|name| name.eq_ignore_ascii_case(MAGPIE_PROVIDER_NAME))
}

pub async fn detect_running_magpie() -> Option<DetectedMagpieGateway> {
    let config_dir = magpie_config_dir();
    let gateway_meta = config_dir.as_deref().and_then(read_gateway_file);
    let process_running =
        is_magpie_process_running(gateway_meta.as_ref().and_then(|g| g.pid)).await;
    if !process_running {
        return None;
    }

    let port = gateway_meta
        .as_ref()
        .and_then(|meta| meta.addr.as_deref())
        .and_then(parse_gateway_port)
        .unwrap_or(DEFAULT_MAGPIE_PORT);

    let probe = probe_magpie_root(port).await?;
    if !probe
        .name
        .as_deref()
        .is_some_and(|name| name.eq_ignore_ascii_case("magpie"))
    {
        return None;
    }

    let api_key = config_dir
        .as_deref()
        .and_then(read_caller_key)
        .unwrap_or_else(|| DEFAULT_MAGPIE_API_KEY.to_owned());

    Some(DetectedMagpieGateway {
        base_url: format!("http://127.0.0.1:{port}"),
        port,
        pid: probe
            .pid
            .or_else(|| gateway_meta.as_ref().and_then(|g| g.pid)),
        version: probe
            .version
            .or_else(|| gateway_meta.and_then(|g| g.version)),
        api_key,
    })
}

pub fn is_magpie_provider(provider: &ProviderConnection) -> bool {
    provider.name.eq_ignore_ascii_case(MAGPIE_PROVIDER_NAME)
        || provider.name.to_ascii_lowercase().contains("magpie")
        || is_loopback_port(&provider.base_url, DEFAULT_MAGPIE_PORT)
}

pub fn is_magpie_url(base_url: &str, name: &str) -> bool {
    name.to_ascii_lowercase().contains("magpie") || is_loopback_port(base_url, DEFAULT_MAGPIE_PORT)
}

fn magpie_config_dir() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let primary = home.join(".config").join("magpie");
    if primary.is_dir() {
        return Some(primary);
    }
    let config_dir = dirs::config_dir()?.join("magpie");
    config_dir.is_dir().then_some(config_dir)
}

fn read_gateway_file(config_dir: &Path) -> Option<MagpieGatewayFile> {
    let text = std::fs::read_to_string(config_dir.join("gateway.json")).ok()?;
    serde_json::from_str(&text).ok()
}

fn read_caller_key(config_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(config_dir.join("caller-keys.json")).ok()?;
    extract_caller_key(&text)
}

fn extract_caller_key(raw: &str) -> Option<String> {
    let keys: Vec<MagpieCallerKey> = serde_json::from_str(raw).ok()?;
    keys.into_iter()
        .filter_map(|item| item.secret)
        .map(|secret| secret.trim().to_owned())
        .find(|secret| !secret.is_empty())
}

fn parse_gateway_port(addr: &str) -> Option<u16> {
    let trimmed = addr.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((_, port)) = trimmed.rsplit_once(':') {
        return port.parse::<u16>().ok().filter(|port| *port > 0);
    }
    trimmed.parse::<u16>().ok().filter(|port| *port > 0)
}

fn same_magpie_endpoint(base_url: &str, port: u16) -> bool {
    is_loopback_port(base_url, port)
}

fn is_loopback_port(base_url: &str, port: u16) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url.trim()) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host == "::1"
        || host == "[::1]";
    loopback && url.port_or_known_default() == Some(port)
}

async fn probe_magpie_root(port: u16) -> Option<MagpieRootProbe> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(900))
        .build()
        .ok()?;
    let url = format!("http://127.0.0.1:{port}/");
    let response = client.get(&url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json::<MagpieRootProbe>().await.ok()
}

#[cfg(target_os = "windows")]
async fn is_magpie_process_running(_expected_pid: Option<u32>) -> bool {
    let mut command = Command::new("tasklist");
    command.creation_flags(0x0800_0000);
    let Ok(output) = command
        .args(["/FI", "IMAGENAME eq magpie.exe", "/NH", "/FO", "CSV"])
        .output()
        .await
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    String::from_utf8_lossy(&output.stdout)
        .to_ascii_lowercase()
        .contains("magpie.exe")
}

#[cfg(not(target_os = "windows"))]
async fn is_magpie_process_running(expected_pid: Option<u32>) -> bool {
    if let Some(pid) = expected_pid {
        if Path::new(&format!("/proc/{pid}")).exists() {
            return true;
        }
    }
    Command::new("pgrep")
        .args(["-x", "magpie"])
        .status()
        .await
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_magpie_gateway_ports() {
        assert_eq!(parse_gateway_port("[::]:3425"), Some(3425));
        assert_eq!(parse_gateway_port("127.0.0.1:4100"), Some(4100));
        assert_eq!(parse_gateway_port(":3425"), Some(3425));
        assert_eq!(parse_gateway_port("3425"), Some(3425));
        assert_eq!(parse_gateway_port(""), None);
        assert_eq!(parse_gateway_port("[::]:0"), None);
    }

    #[test]
    fn extracts_first_non_empty_caller_key() {
        let raw = r#"[{"id":"1","secret":"  "},{"id":"2","secret":"sk-magpie-123"}]"#;
        assert_eq!(extract_caller_key(raw).as_deref(), Some("sk-magpie-123"));
        assert_eq!(extract_caller_key("[]"), None);
    }

    #[test]
    fn matches_loopback_magpie_endpoints() {
        assert!(same_magpie_endpoint("http://127.0.0.1:3425", 3425));
        assert!(same_magpie_endpoint("http://localhost:3425/v1", 3425));
        assert!(!same_magpie_endpoint("http://127.0.0.1:8317", 3425));
        assert!(!same_magpie_endpoint("https://api.openai.com/v1", 3425));
    }
}
