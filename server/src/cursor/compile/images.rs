//! Resolves and persists images and blobs referenced by Cursor inputs.
use std::collections::HashMap;

use crate::{
    cursor::{
        protocol::{
            image::{decode_base64_or_data_url, image_mime, selections, Selection, Source},
            inference::MAX_DECOMPRESSED_REQUEST_BYTES,
            media::{file_from_bytes, inline_file, path_mime},
            proto::agent::v1 as pb,
        },
        services::blob_sync::BlobSynchronizer,
    },
    model::ContentPart,
    store::BlobId,
    Error, Result,
};

pub async fn parts(
    message: &pb::UserMessage,
    text: String,
    blobs: &BlobSynchronizer,
) -> Result<Vec<ContentPart>> {
    let mut parts = vec![ContentPart::Text { text }];
    let Some(context) = &message.selected_context else {
        return Ok(parts);
    };
    let mut remaining = MAX_DECOMPRESSED_REQUEST_BYTES;
    for (index, attachment) in unique_attachments(context).into_iter().enumerate() {
        let kind = match attachment.kind {
            Kind::Image => "image",
            Kind::Document(_) => "document",
            Kind::Video(_) => "video",
        };
        if matches!(attachment.selection.source, Source::Upload)
            && attachment.playback_path().is_none()
        {
            return Err(Error::Protocol(format!("The {kind} upload has not been resolved by Grok Build. Please wait for the upload or attach the {kind} again.")));
        }
        let part = attachment.resolve(blobs).await.map_err(|error| {
            if !matches!(error, Error::Protocol(_)) {
                return error;
            }
            tracing::warn!(index, kind, "selected attachment could not be resolved");
            Error::Protocol(format!(
                "Cannot read the attached {kind} at position {}. Please attach it again.",
                index + 1
            ))
        })?;
        remaining = remaining_after(remaining, &part)?;
        parts.push(part);
    }
    Ok(parts)
}

fn remaining_after(remaining: usize, part: &ContentPart) -> Result<usize> {
    let size = match part {
        ContentPart::Image { data, .. } | ContentPart::File { data, .. } => data.len(),
        ContentPart::Text { text } => text.len(),
    };
    remaining
        .checked_sub(size)
        .ok_or_else(|| Error::Protocol("Attachments exceed the request size limit.".into()))
}

enum Kind<'a> {
    Image,
    Document(&'a str),
    Video(&'a str),
}

struct Attachment<'a> {
    selection: Selection<'a>,
    kind: Kind<'a>,
}

fn unique_attachments(context: &pb::SelectedContext) -> Vec<Attachment<'_>> {
    use pb::{selected_document::DataOrBlobId as Document, selected_video::DataOrBlobId as Video};

    let images = selections(context).map(|selection| Attachment {
        selection,
        kind: Kind::Image,
    });
    let documents = context.selected_documents.iter().filter_map(|doc| {
        if doc
            .mime_type
            .trim()
            .get(..6)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("image/"))
        {
            return None;
        }
        Some(Attachment {
            kind: Kind::Document(&doc.filename),
            selection: Selection {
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
            },
        })
    });
    let videos = context.selected_videos.iter().map(|video| Attachment {
        kind: Kind::Video(&video.filename),
        selection: Selection {
            uuid: &video.uuid,
            mime: &video.mime_type,
            path: &video.path,
            source: match video.data_or_blob_id.as_ref() {
                Some(Video::Data(data)) => Source::Data(data),
                Some(Video::BlobId(id)) => Source::Blob(id, &[]),
                Some(Video::BlobIdWithData(pair)) => Source::Blob(&pair.blob_id, &pair.data),
                Some(Video::SignedUrl(_)) | None => Source::Missing,
            },
        },
    });
    let mut positions = HashMap::<&str, usize>::new();
    let mut attachments = Vec::<Attachment<'_>>::new();
    for attachment in images.chain(documents).chain(videos) {
        let uuid = attachment.selection.uuid;
        if !uuid.is_empty() {
            if let Some(&index) = positions.get(uuid) {
                if attachment.availability() > attachments[index].availability() {
                    attachments[index] = attachment;
                }
                continue;
            }
            positions.insert(uuid, attachments.len());
        }
        attachments.push(attachment);
    }
    attachments
}

impl Attachment<'_> {
    fn availability(&self) -> u8 {
        match self.selection.source {
            Source::Missing | Source::Upload | Source::Data([])
                if self.playback_path().is_some() =>
            {
                2
            }
            Source::Missing | Source::Data([]) => 0,
            Source::Upload => 1,
            Source::Blob(_, []) => 3,
            Source::Data(_) | Source::Blob(_, _) => 4,
        }
    }

    fn playback_path(&self) -> Option<String> {
        let mime = self.selection.mime.split(';').next()?.trim();
        if matches!(self.kind, Kind::Image) {
            return None;
        }
        let path = local_video_path(self.selection.path)?;
        let playable = path_mime(&path).is_some_and(|kind| {
            matches!(
                kind,
                "video/mp4" | "video/webm" | "video/quicktime" | "video/x-m4v" | "video/ogg"
            )
        });
        let explicit_video = mime
            .get(..6)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("video/"));
        let untyped = mime.is_empty() || mime.eq_ignore_ascii_case("application/octet-stream");
        (playable && (explicit_video || untyped)).then_some(path)
    }

    async fn resolve(&self, blobs: &BlobSynchronizer) -> Result<ContentPart> {
        let data = match self.selection.source {
            Source::Data(data) => Some(data.to_vec()),
            Source::Blob(raw, []) => {
                let id = BlobId::from_bytes(raw)?;
                blobs
                    .get_from_client(&id, std::time::Duration::from_secs(15))
                    .await?
            }
            Source::Blob(raw, data) => {
                let id = BlobId::from_bytes(raw)?;
                blobs.cache_received(&id, data).await?;
                Some(data.to_vec())
            }
            Source::Upload | Source::Missing => None,
        };
        let Some(data) = data.filter(|data| !data.is_empty()) else {
            let path = self
                .playback_path()
                .ok_or_else(|| Error::Protocol("missing attachment source".into()))?;
            return Ok(ContentPart::Text {
                text: format!(
                    r#"[Local video reference only. The video contents were not supplied. Do not claim to have viewed it or verified playback. Only if the user asks to preview this video, use <video src="{path}" controls></video>]"#
                ),
            });
        };
        let filename = match self.kind {
            Kind::Image => return selected_image(data, self.selection.mime),
            Kind::Document(name) | Kind::Video(name) => name,
        };
        let path = self.selection.path;
        let filename = if filename.trim().is_empty() {
            path
        } else {
            filename
        };
        let hint = self.selection.mime.trim();
        let hint = if hint.is_empty() || hint.eq_ignore_ascii_case("application/octet-stream") {
            path_mime(filename)
                .or_else(|| path_mime(path))
                .unwrap_or(hint)
        } else {
            hint
        };
        selected_file(data, hint, filename)
            .ok_or_else(|| Error::Protocol("invalid attachment content".into()))
    }
}

fn selected_image(data: Vec<u8>, hint: &str) -> Result<ContentPart> {
    if data.starts_with(b"data:") {
        let (mime_type, data) = std::str::from_utf8(&data)
            .ok()
            .and_then(|url| decode_base64_or_data_url(url, hint))
            .ok_or_else(|| Error::Protocol("invalid inline image".into()))?;
        return Ok(ContentPart::Image { mime_type, data });
    }
    let mime_type =
        image_mime(&data, hint).ok_or_else(|| Error::Protocol("invalid image content".into()))?;
    Ok(ContentPart::Image { mime_type, data })
}

fn selected_file(data: Vec<u8>, hint: &str, filename: &str) -> Option<ContentPart> {
    if data.starts_with(b"data:") {
        let text = std::str::from_utf8(&data).ok()?;
        return inline_file(text, hint, Some(filename));
    }
    file_from_bytes(data, hint, Some(filename))
}

fn is_windows_drive_path(path: &str) -> bool {
    path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) && path.get(1..3) == Some(":/")
}

fn local_video_path(path: &str) -> Option<String> {
    let normalized = path.trim().replace('\\', "/");
    let path = normalized
        .strip_prefix('/')
        .filter(|stripped| is_windows_drive_path(stripped))
        .unwrap_or(normalized.as_str());
    if path.is_empty()
        || path.len() > 4096
        || path.contains("://")
        || path.starts_with("//")
        || path.split('/').any(|part| part == "..")
        || path
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '"' | '<' | '>' | '?' | '#'))
    {
        return None;
    }
    if !is_windows_drive_path(path) && !path.starts_with('/') {
        return None;
    }
    Some(path.to_string())
}

#[cfg(test)]
mod tests {
    use super::local_video_path;

    #[test]
    fn windows_video_paths_stay_playable_without_fetching_them() {
        assert_eq!(
            local_video_path(r"D:\clips\demo.mp4").as_deref(),
            Some("D:/clips/demo.mp4")
        );
        assert_eq!(
            local_video_path(r"D:\桌面\综合文件\示例 (1).mp4").as_deref(),
            Some("D:/桌面/综合文件/示例 (1).mp4")
        );
        assert_eq!(
            local_video_path("/D:/桌面/综合文件/示例 (1).mp4").as_deref(),
            Some("D:/桌面/综合文件/示例 (1).mp4")
        );
        for kept in [
            "/Users/demo/Movies/示例 (1).mp4",
            "/home/demo/Videos/demo.mp4",
            "/a:clips/demo.mp4",
        ] {
            assert_eq!(local_video_path(kept).as_deref(), Some(kept), "{kept}");
        }
        for rejected in [
            "https://example.invalid/a.mp4",
            r"\\server\share\a.mp4",
            "//:/share/demo.mp4",
            "../a.mp4",
            "relative.mp4",
            "D:clips/demo.mp4",
            "1:/demo.mp4",
            "D:/a.mp4?token=1",
        ] {
            assert!(local_video_path(rejected).is_none(), "{rejected}");
        }
    }
}
