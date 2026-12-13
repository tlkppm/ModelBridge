use std::io::Read;

use flate2::read::GzDecoder;
use prost::Message;
use serde_json::Value;

pub const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;
pub const COMPRESSED_FLAG: u8 = 0x01;
pub const END_STREAM_FLAG: u8 = 0x02;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectFrame {
    pub flags: u8,
    pub payload: Vec<u8>,
}

impl ConnectFrame {
    pub fn is_end_stream(&self) -> bool {
        self.flags & END_STREAM_FLAG != 0
    }
}

#[derive(Default)]
pub struct ConnectFrameStream {
    buffer: Vec<u8>,
    corrupted: bool,
}

impl ConnectFrameStream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: &[u8]) -> Vec<Result<ConnectFrame, String>> {
        if self.corrupted || chunk.is_empty() {
            return Vec::new();
        }
        self.buffer.extend_from_slice(chunk);
        let mut frames = Vec::new();
        while self.buffer.len() >= 5 {
            let flags = self.buffer[0];
            let length = u32::from_be_bytes([
                self.buffer[1],
                self.buffer[2],
                self.buffer[3],
                self.buffer[4],
            ]) as usize;
            if length > MAX_FRAME_BYTES {
                self.corrupted = true;
                self.buffer.clear();
                frames.push(Err(format!("Connect frame exceeds max length: {length}")));
                break;
            }
            if self.buffer.len() < 5 + length {
                break;
            }
            let raw = self.buffer[5..5 + length].to_vec();
            self.buffer.drain(..5 + length);
            let payload = if flags & COMPRESSED_FLAG != 0 {
                match gunzip_limited(&raw) {
                    Ok(decoded) => decoded,
                    Err(error) => {
                        frames.push(Err(error));
                        continue;
                    }
                }
            } else {
                raw
            };
            frames.push(Ok(ConnectFrame { flags, payload }));
        }
        frames
    }

    pub fn finish(&mut self) -> Option<String> {
        if self.buffer.is_empty() {
            return None;
        }
        let trailing = self.buffer.len();
        self.buffer.clear();
        Some(format!(
            "stream closed with {trailing} trailing incomplete bytes"
        ))
    }
}

pub fn is_gzip_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b
}

pub fn gunzip_limited(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let decoder = GzDecoder::new(bytes);
    let mut limited = decoder.take((MAX_FRAME_BYTES as u64) + 1);
    let mut decoded = Vec::new();
    limited
        .read_to_end(&mut decoded)
        .map_err(|error| format!("gzip decode failed: {error}"))?;
    if decoded.len() > MAX_FRAME_BYTES {
        return Err(format!("gzip payload exceeds {MAX_FRAME_BYTES} bytes"));
    }
    Ok(decoded)
}

pub fn zstd_decode_limited(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let decoder = zstd::stream::read::Decoder::new(bytes)
        .map_err(|error| format!("zstd init failed: {error}"))?;
    let mut limited = decoder.take((MAX_FRAME_BYTES as u64) + 1);
    let mut decoded = Vec::new();
    limited
        .read_to_end(&mut decoded)
        .map_err(|error| format!("zstd decode failed: {error}"))?;
    if decoded.len() > MAX_FRAME_BYTES {
        return Err(format!("zstd payload exceeds {MAX_FRAME_BYTES} bytes"));
    }
    Ok(decoded)
}

pub fn maybe_gunzip(bytes: &[u8], content_encoding: Option<&str>) -> Result<Vec<u8>, String> {
    let header_gzip = content_encoding
        .map(|value| value.to_ascii_lowercase().contains("gzip"))
        .unwrap_or(false);
    if header_gzip || is_gzip_magic(bytes) {
        gunzip_limited(bytes)
    } else {
        Ok(bytes.to_vec())
    }
}

pub fn decode_unary_message<M: Message + Default>(
    body: &[u8],
    content_encoding: Option<&str>,
) -> Result<M, String> {
    let decoded = maybe_gunzip(body, content_encoding)?;
    if decoded.len() >= 5 {
        let flags = decoded[0];
        let length = u32::from_be_bytes([decoded[1], decoded[2], decoded[3], decoded[4]]) as usize;
        if flags & END_STREAM_FLAG == 0 && length == decoded.len() - 5 {
            let payload = if flags & COMPRESSED_FLAG != 0 {
                gunzip_limited(&decoded[5..])?
            } else {
                decoded[5..].to_vec()
            };
            if let Ok(message) = M::decode(payload.as_slice()) {
                return Ok(message);
            }
        }
    }
    M::decode(decoded.as_slice()).map_err(|error| format!("protobuf decode failed: {error}"))
}

pub fn patch_server_config_disable_http2(
    content_type: Option<&str>,
    content_encoding: Option<&str>,
    body: &[u8],
) -> Option<(Vec<u8>, bool)> {
    let ct = content_type
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let decoded = maybe_gunzip(body, content_encoding).ok()?;
    let stripped_encoding = content_encoding
        .map(|value| !value.trim().is_empty() && !value.eq_ignore_ascii_case("identity"))
        .unwrap_or(false)
        || is_gzip_magic(body);

    match ct.as_str() {
        "application/proto" | "application/octet-stream" => {
            let mut patched = decoded;
            patched.extend_from_slice(&[0x38, 0x01]);
            Some((patched, stripped_encoding))
        }
        "application/connect+proto" => {
            let mut stream = ConnectFrameStream::new();
            let frames = stream.push(&decoded);
            if stream.finish().is_some() || frames.is_empty() {
                return None;
            }
            let mut out = Vec::with_capacity(decoded.len() + 8);
            let mut patched_any = false;
            for frame in frames {
                let frame = frame.ok()?;
                let is_end = frame.is_end_stream();
                let flags = frame.flags & !COMPRESSED_FLAG;
                let mut payload = frame.payload;
                if !is_end {
                    payload.extend_from_slice(&[0x38, 0x01]);
                    patched_any = true;
                }
                out.push(flags);
                out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
                out.extend_from_slice(&payload);
            }
            patched_any.then_some((out, stripped_encoding))
        }
        "application/json" => {
            let mut json: Value = serde_json::from_slice(&decoded).ok()?;
            let object = json.as_object_mut()?;
            object.insert(
                "http2Config".to_string(),
                Value::String("HTTP2_CONFIG_FORCE_ALL_DISABLED".to_string()),
            );
            let patched = serde_json::to_vec(&json).ok()?;
            Some((patched, stripped_encoding))
        }
        "application/connect+json" => {
            let mut stream = ConnectFrameStream::new();
            let frames = stream.push(&decoded);
            if stream.finish().is_some() || frames.is_empty() {
                return None;
            }
            let mut out = Vec::with_capacity(decoded.len() + 64);
            let mut patched_any = false;
            for frame in frames {
                let frame = frame.ok()?;
                let is_end = frame.is_end_stream();
                let flags = frame.flags & !COMPRESSED_FLAG;
                let mut payload = frame.payload;
                if !is_end {
                    let mut json: Value = serde_json::from_slice(&payload).ok()?;
                    let object = json.as_object_mut()?;
                    object.insert(
                        "http2Config".to_string(),
                        Value::String("HTTP2_CONFIG_FORCE_ALL_DISABLED".to_string()),
                    );
                    payload = serde_json::to_vec(&json).ok()?;
                    patched_any = true;
                }
                out.push(flags);
                out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
                out.extend_from_slice(&payload);
            }
            patched_any.then_some((out, stripped_encoding))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::{write::GzEncoder, Compression};
    use prost::Message;

    use super::*;

    #[derive(Clone, PartialEq, Message)]
    struct TestServerConfig {
        #[prost(string, tag = "6")]
        config_version: String,
        #[prost(int32, tag = "7")]
        http2_config: i32,
        #[prost(bool, optional, tag = "28")]
        cli_sandbox_default_enabled: Option<bool>,
    }

    fn encode_frame(flags: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(5 + payload.len());
        out.push(flags);
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn gzip_bytes(data: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn streams_chunked_and_compressed_connect_frames() {
        let first = encode_frame(0, b"hello");
        let second = encode_frame(COMPRESSED_FLAG, &gzip_bytes(b"compressed-payload"));
        let end = encode_frame(END_STREAM_FLAG, b"{}");
        let mut combined = Vec::new();
        combined.extend_from_slice(&first);
        combined.extend_from_slice(&second);
        combined.extend_from_slice(&end);

        let mut stream = ConnectFrameStream::new();
        let mut out = Vec::new();
        for piece in combined.chunks(3) {
            out.extend(stream.push(piece));
        }
        assert!(stream.finish().is_none());
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].as_ref().unwrap().payload, b"hello");
        assert_eq!(out[1].as_ref().unwrap().payload, b"compressed-payload");
        assert!(out[2].as_ref().unwrap().is_end_stream());
    }

    #[test]
    fn patches_proto_and_connect_server_config_preserving_fields() {
        let original = TestServerConfig {
            config_version: "upstream-v9".into(),
            http2_config: 2,
            cli_sandbox_default_enabled: Some(true),
        };
        let raw = original.encode_to_vec();

        let (patched_raw, _) =
            patch_server_config_disable_http2(Some("application/proto"), None, &raw).unwrap();
        let decoded = TestServerConfig::decode(patched_raw.as_slice()).unwrap();
        assert_eq!(decoded.config_version, "upstream-v9");
        assert_eq!(decoded.http2_config, 1);
        assert_eq!(decoded.cli_sandbox_default_enabled, Some(true));

        let connect_wire = [
            encode_frame(COMPRESSED_FLAG, &gzip_bytes(&raw)),
            encode_frame(END_STREAM_FLAG, b"{}"),
        ]
        .concat();
        let (patched_connect, _) = patch_server_config_disable_http2(
            Some("application/connect+proto"),
            None,
            &connect_wire,
        )
        .unwrap();
        let mut stream = ConnectFrameStream::new();
        let frames = stream.push(&patched_connect);
        assert_eq!(frames.len(), 2);
        let decoded_connect =
            TestServerConfig::decode(frames[0].as_ref().unwrap().payload.as_slice()).unwrap();
        assert_eq!(decoded_connect.config_version, "upstream-v9");
        assert_eq!(decoded_connect.http2_config, 1);
        assert!(frames[1].as_ref().unwrap().is_end_stream());
    }

    #[test]
    fn patches_json_server_config() {
        let raw = br#"{"configVersion":"v1","http2Config":"HTTP2_CONFIG_FORCE_ALL_ENABLED"}"#;
        let (patched, _) =
            patch_server_config_disable_http2(Some("application/json; charset=utf-8"), None, raw)
                .unwrap();
        let value: Value = serde_json::from_slice(&patched).unwrap();
        assert_eq!(value["configVersion"], "v1");
        assert_eq!(value["http2Config"], "HTTP2_CONFIG_FORCE_ALL_DISABLED");
    }
}
