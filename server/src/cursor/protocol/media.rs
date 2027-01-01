use crate::model::{attachment_filename, ContentPart};

use super::{
    image::{base64_bytes, image_mime},
    inference::MAX_DECOMPRESSED_REQUEST_BYTES,
};

pub(crate) fn path_mime(path: &str) -> Option<&'static str> {
    let name = path.rsplit(['/', '\\']).next()?;
    Some(
        match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "mp4" => "video/mp4",
            "m4v" => "video/x-m4v",
            "webm" => "video/webm",
            "mov" => "video/quicktime",
            "mkv" => "video/x-matroska",
            "avi" => "video/x-msvideo",
            "wmv" => "video/x-ms-wmv",
            "flv" => "video/x-flv",
            "ogv" => "video/ogg",
            "mpg" | "mpeg" => "video/mpeg",
            "3gp" => "video/3gpp",
            "mp3" => "audio/mpeg",
            "wav" => "audio/wav",
            "aac" => "audio/aac",
            "m4a" => "audio/mp4",
            "ogg" | "oga" => "audio/ogg",
            "opus" => "audio/opus",
            "flac" => "audio/flac",
            "pdf" => "application/pdf",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            "avif" => "image/avif",
            "svg" => "image/svg+xml",
            "heic" => "image/heic",
            "heif" => "image/heif",
            "tif" | "tiff" => "image/tiff",
            "txt" | "log" => "text/plain",
            "md" | "markdown" => "text/markdown",
            "json" => "application/json",
            "csv" => "text/csv",
            _ => return None,
        },
    )
}

fn file_mime(hint: &str, filename: Option<&str>, bytes: &[u8]) -> Option<String> {
    let hint = hint.split(';').next()?.trim();
    if hint.len() > 127 {
        return None;
    }
    let mut mime = hint.to_ascii_lowercase();
    if mime.is_empty() || mime == "application/octet-stream" {
        mime = if bytes.starts_with(b"%PDF-") {
            "application/pdf".into()
        } else if let Some(kind) = super::image::sniff_image_mime(bytes) {
            kind.into()
        } else {
            filename
                .and_then(path_mime)
                .unwrap_or("application/octet-stream")
                .into()
        };
    }
    let (major, minor) = mime.split_once('/')?;
    if [major, minor].iter().any(|part| {
        part.is_empty()
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".+-_".contains(&b))
    }) {
        return None;
    }
    Some(match mime.as_str() {
        "audio/mp3" => "audio/mpeg".into(),
        "audio/x-wav" | "audio/wave" => "audio/wav".into(),
        _ => mime,
    })
}

pub(crate) fn file_from_bytes(
    data: Vec<u8>,
    hint: &str,
    filename: Option<&str>,
) -> Option<ContentPart> {
    if data.is_empty() || data.len() > MAX_DECOMPRESSED_REQUEST_BYTES {
        return None;
    }
    let filename = filename.and_then(attachment_filename);
    let mime_type = file_mime(hint, filename.as_deref(), &data)?;
    if mime_type.starts_with("image/") {
        return Some(ContentPart::Image {
            mime_type: image_mime(&data, &mime_type)?,
            data,
        });
    }
    if mime_type.starts_with("text/")
        || matches!(
            mime_type.as_str(),
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/octet-stream"
        )
    {
        if let Ok(text) = std::str::from_utf8(&data) {
            if !text.contains('\0') {
                let text = match &filename {
                    Some(name) => format!("[file: {name}]\n{text}"),
                    None => text.to_owned(),
                };
                return Some(ContentPart::Text { text });
            }
        }
    }
    Some(ContentPart::File {
        mime_type,
        filename,
        data,
    })
}

pub(crate) fn inline_file(raw: &str, hint: &str, filename: Option<&str>) -> Option<ContentPart> {
    let raw = raw.trim();
    if raw.starts_with("inline-image/")
        || raw.starts_with("attachment-blob:")
        || raw.starts_with("attachment:")
    {
        return None;
    }
    let (hint, encoded) = if raw
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
    {
        let (header, encoded) = raw[5..].split_once(',')?;
        let mut fields = header.split(';');
        let media_type = fields.next()?.trim();
        if !fields.any(|field| field.trim().eq_ignore_ascii_case("base64")) {
            return None;
        }
        (
            if media_type.is_empty() {
                hint
            } else {
                media_type
            },
            encoded,
        )
    } else {
        (hint, raw)
    };
    file_from_bytes(base64_bytes(encoded)?, hint, filename)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_files_do_not_turn_into_text_images_or_network_requests() {
        for (url, expected) in [
            ("data:video/mp4;base64,AAAAGGZ0eXBpc29t", "video/mp4"),
            ("DATA:AUDIO/X-WAV;base64,UklGRg==", "audio/wav"),
            (
                "data:application/pdf;base64,JVBERi0xLjc=",
                "application/pdf",
            ),
        ] {
            let part = inline_file(url, "", Some(r"D:\examples\sample")).unwrap();
            assert!(
                matches!(&part, ContentPart::File { mime_type, filename, .. } if mime_type == expected && filename.as_deref() == Some("sample"))
            );
            let encoded = serde_json::to_vec(&part).unwrap();
            assert_eq!(
                serde_json::from_slice::<ContentPart>(&encoded).unwrap(),
                part
            );
            assert!(!part.file_notice().contains("examples"));
        }
        for invalid in [
            "",
            "file:///example.mp4",
            "https://example.invalid/private.mp4",
            "attachment-blob:missing.mp4",
            "data:video/mp4,raw",
            "data:audio/wav;base64,!",
        ] {
            assert!(inline_file(invalid, "video/mp4", None).is_none());
        }
    }
}
