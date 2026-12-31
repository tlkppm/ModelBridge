use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
    Engine,
};
use serde_json::Value;

use super::{inference::MAX_DECOMPRESSED_REQUEST_BYTES, proto::agent::v1 as pb};
use crate::{model::ContentPart, store::BlobId};

pub(crate) const UNAVAILABLE: &str = "[Historical image unavailable]";

pub(crate) struct Selection<'a> {
    pub uuid: &'a str,
    pub mime: &'a str,
    pub path: &'a str,
    pub source: Source<'a>,
}

pub(crate) enum Source<'a> {
    Data(&'a [u8]),
    Blob(&'a [u8], &'a [u8]),
    Upload,
    Missing,
}

pub(crate) fn selections(context: &pb::SelectedContext) -> impl Iterator<Item = Selection<'_>> {
    use pb::{selected_document::DataOrBlobId as Document, selected_image::DataOrBlobId as Image};
    let images = context.selected_images.iter().map(|image| Selection {
        uuid: &image.uuid,
        mime: &image.mime_type,
        path: &image.path,
        source: match image.data_or_blob_id.as_ref() {
            Some(Image::Data(data)) => Source::Data(data),
            Some(Image::BlobId(id)) => Source::Blob(id, &[]),
            Some(Image::BlobIdWithData(pair)) => Source::Blob(&pair.blob_id, &pair.data),
            Some(Image::PromptUploadRef(_)) => Source::Upload,
            None => Source::Missing,
        },
    });
    let documents = context
        .selected_documents
        .iter()
        .filter(|doc| {
            doc.mime_type
                .trim()
                .get(..6)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("image/"))
        })
        .map(|doc| Selection {
            uuid: &doc.uuid,
            mime: &doc.mime_type,
            path: &doc.path,
            source: match doc.data_or_blob_id.as_ref() {
                Some(Document::Data(data)) => Source::Data(data),
                Some(Document::BlobId(id)) => Source::Blob(id, &[]),
                Some(Document::BlobIdWithData(pair)) => Source::Blob(&pair.blob_id, &pair.data),
                Some(Document::PromptUploadRef(_)) => Source::Upload,
                None => Source::Missing,
            },
        });
    images.chain(documents)
}

pub(crate) fn unavailable_text(caption: Option<&str>) -> String {
    match caption.map(str::trim).filter(|caption| !caption.is_empty()) {
        Some(caption) => format!(
            "{UNAVAILABLE} {}",
            caption.chars().take(2048).collect::<String>()
        ),
        None => UNAVAILABLE.into(),
    }
}

pub(crate) fn sniff_image_mime(data: &[u8]) -> Option<&'static str> {
    match image::guess_format(data).ok()? {
        image::ImageFormat::Png => Some("image/png"),
        image::ImageFormat::Jpeg => Some("image/jpeg"),
        image::ImageFormat::WebP => Some("image/webp"),
        image::ImageFormat::Gif => Some("image/gif"),
        image::ImageFormat::Bmp => Some("image/bmp"),
        image::ImageFormat::Avif => Some("image/avif"),
        _ => None,
    }
}

pub(crate) fn image_mime(data: &[u8], hint: &str) -> Option<String> {
    if data.is_empty() || data.len() > MAX_DECOMPRESSED_REQUEST_BYTES {
        return None;
    }
    if let Some(mime) = sniff_image_mime(data) {
        return Some(mime.into());
    }
    let mime = hint.split(';').next()?.trim();
    if mime.len() > 127 {
        return None;
    }
    let mime = mime.to_ascii_lowercase();
    let kind = mime.strip_prefix("image/")?;
    if kind.is_empty()
        || !kind
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".+-_".contains(&byte))
    {
        return None;
    }
    Some(mime)
}

pub(crate) fn base64_bytes(raw: &str) -> Option<Vec<u8>> {
    if raw.len() > MAX_DECOMPRESSED_REQUEST_BYTES.div_ceil(3) * 4 {
        return None;
    }
    let compact;
    let encoded = if raw.bytes().any(|byte| byte.is_ascii_whitespace()) {
        compact = raw.split_ascii_whitespace().collect::<String>();
        compact.as_str()
    } else {
        raw
    };
    let engine = match (encoded.contains(['-', '_']), encoded.ends_with('=')) {
        (true, true) => URL_SAFE,
        (true, false) => URL_SAFE_NO_PAD,
        (false, true) => STANDARD,
        (false, false) => STANDARD_NO_PAD,
    };
    engine
        .decode(encoded)
        .ok()
        .filter(|bytes| !bytes.is_empty())
}

pub(crate) fn decode_base64_or_data_url(raw: &str, hint: &str) -> Option<(String, Vec<u8>)> {
    let raw = raw.trim();
    if raw.starts_with("inline-image/")
        || raw.starts_with("attachment:")
        || raw.starts_with("attachment-blob:")
    {
        return None;
    }
    let (mime, payload) = if raw
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
    {
        let (meta, payload) = raw[5..].split_once(',')?;
        let mut fields = meta.split(';');
        let mime = fields.next()?.trim();
        if !fields.any(|field| field.trim().eq_ignore_ascii_case("base64"))
            || (!mime.is_empty() && !mime.to_ascii_lowercase().starts_with("image/"))
        {
            return None;
        }
        (if mime.is_empty() { hint } else { mime }, payload)
    } else {
        (hint, raw)
    };
    let data = base64_bytes(payload)?;
    let mime = image_mime(&data, mime)?;
    Some((mime, data))
}

pub(crate) fn json_bytes(value: &Value) -> Option<Vec<u8>> {
    if let Some(items) = value.as_array() {
        return items
            .iter()
            .map(|item| u8::try_from(item.as_u64()?).ok())
            .collect();
    }
    let map = value.as_object()?;
    if let Some(kind) = map.get("__type").or_else(|| map.get("type")) {
        match kind.as_str()? {
            "Uint8Array" if map.contains_key("hex") => {
                let hex = map.get("hex")?.as_str()?;
                if hex.len() > MAX_DECOMPRESSED_REQUEST_BYTES * 2 || !hex.len().is_multiple_of(2) {
                    return None;
                }
                return hex::decode(hex).ok();
            }
            "Buffer" | "Uint8Array" => {
                let items = map.get("data")?.as_array()?;
                return items
                    .iter()
                    .map(|item| u8::try_from(item.as_u64()?).ok())
                    .collect();
            }
            _ => return None,
        }
    }
    if map.is_empty() || map.len() > MAX_DECOMPRESSED_REQUEST_BYTES {
        return None;
    }
    (0..map.len())
        .map(|index| u8::try_from(map.get(&index.to_string())?.as_u64()?).ok())
        .collect()
}

pub(crate) fn blob_key(key: &str) -> Option<BlobId> {
    let key = if let Some(attachment) = key.strip_prefix("attachment-blob:") {
        let (digest, extension) = attachment.split_once('.')?;
        if !matches!(
            extension.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "avif"
        ) {
            return None;
        }
        digest
    } else {
        key.strip_prefix("inline-image/").unwrap_or(key)
    };
    match key.len() {
        64 => BlobId::from_bytes(&hex::decode(key).ok()?).ok(),
        43 | 44 if !key.bytes().any(|byte| byte.is_ascii_whitespace()) => {
            BlobId::from_bytes(&base64_bytes(key)?).ok()
        }
        _ => None,
    }
}

pub(crate) fn inline_image(value: &Value, hint: &str) -> Option<ContentPart> {
    let (mime_type, data) = if let Some(text) = value.as_str() {
        decode_base64_or_data_url(text, hint)?
    } else {
        let data = json_bytes(value)?;
        let mime = image_mime(&data, hint)?;
        (mime, data)
    };
    Some(ContentPart::Image { mime_type, data })
}
