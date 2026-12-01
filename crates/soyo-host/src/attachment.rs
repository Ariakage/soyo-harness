//! Scoped attachment store and preview resolution shared by helper and clients.
//! Transport-agnostic: returns `AttachmentPayload` (status/mime/body); the Tauri
//! protocol handler maps it onto an HTTP response.

use base64::{Engine, engine::general_purpose::STANDARD};
use soyo_core::{contract::SessionId, output_store::OutputStore};
use soyo_ipc::{
    redaction,
    types::{AttachmentTokenDto, DesktopError, StagedAttachmentDto},
};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex},
};
use uuid::Uuid;

pub const ATTACHMENT_SCHEME: &str = "soyo-attachment";
pub const ATTACHMENT_SCHEME_LEGACY: &str = "saya-attachment";
pub const MAX_ATTACHMENT_BYTES: usize = 32 * 1024 * 1024;
const MAX_STAGED_DRAFTS: usize = 16;
const MAX_STAGED_TOTAL_BYTES: usize = 64 * 1024 * 1024;

pub type ActiveAttachmentScope = HashMap<SessionId, Arc<OutputStore>>;

/// Filesystem identity of a staged attachment source, captured when the
/// helper reads the file into the draft store. Submit re-checks the identity
/// so a file replaced or truncated between staging and submit is rejected
/// instead of silently delivering different bytes (review A-07).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedFileIdentity {
    pub dev: u64,
    pub inode: u64,
    pub size: u64,
}

fn file_identity(meta: &fs::Metadata) -> StagedFileIdentity {
    use std::os::unix::fs::MetadataExt;
    StagedFileIdentity {
        dev: meta.dev(),
        inode: meta.ino(),
        size: meta.len(),
    }
}

#[derive(Clone)]
pub struct StagedDraft {
    pub dto: StagedAttachmentDto,
    pub bytes: Vec<u8>,
    pub identity: StagedFileIdentity,
}

/// Transport-neutral response for a resolved attachment request.
pub struct AttachmentPayload {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl AttachmentPayload {
    fn error(status: u16, msg: &str) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8",
            body: msg.as_bytes().to_vec(),
        }
    }
}

pub fn safe_response_mime(mime: &str) -> &'static str {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => "image/png",
        "image/jpeg" | "image/jpg" => "image/jpeg",
        "image/webp" => "image/webp",
        "image/gif" => "image/gif",
        "application/pdf" => "application/pdf",
        "audio/mpeg" | "audio/mp3" => "audio/mpeg",
        "audio/wav" => "audio/wav",
        "audio/ogg" => "audio/ogg",
        "video/mp4" => "video/mp4",
        "video/webm" => "video/webm",
        "text/plain" | "text/markdown" | "text/csv" | "application/json" => {
            "text/plain; charset=utf-8"
        }
        _ => "application/octet-stream",
    }
}

fn infer_mime_and_kind(path: &Path) -> Result<(&'static str, &'static str), DesktopError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => Ok(("image/png", "image")),
        "jpg" | "jpeg" => Ok(("image/jpeg", "image")),
        "webp" => Ok(("image/webp", "image")),
        "gif" => Ok(("image/gif", "image")),
        "mp3" => Ok(("audio/mpeg", "audio")),
        "wav" => Ok(("audio/wav", "audio")),
        "ogg" => Ok(("audio/ogg", "audio")),
        "mp4" => Ok(("video/mp4", "video")),
        "webm" => Ok(("video/webm", "video")),
        "pdf" => Ok(("application/pdf", "file")),
        "txt" | "md" | "json" | "csv" | "rs" | "ts" | "tsx" | "toml" | "yml" | "yaml" => {
            Ok(("text/plain; charset=utf-8", "file"))
        }
        _ => Err(DesktopError::new(
            "unsupported_attachment",
            format!("Unsupported attachment extension '.{ext}'"),
        )),
    }
}

fn verify_regular_no_symlink(path: &Path, secrets: &[String]) -> Result<PathBuf, DesktopError> {
    if !path.is_absolute() {
        return Err(DesktopError::new(
            "invalid_attachment_path",
            "Attachment path must be absolute",
        ));
    }
    let sym_meta = fs::symlink_metadata(path).map_err(|err| {
        DesktopError::new(
            "attachment_not_found",
            redaction::redact_str(&err.to_string(), secrets),
        )
    })?;
    if sym_meta.file_type().is_symlink() || !sym_meta.is_file() {
        return Err(DesktopError::new(
            "attachment_denied",
            "Attachments must be regular non-symlink files",
        ));
    }
    let canonical = fs::canonicalize(path).map_err(|err| {
        DesktopError::new(
            "attachment_not_found",
            redaction::redact_str(&err.to_string(), secrets),
        )
    })?;
    if let (Some(canon_name), Some(orig_name)) = (canonical.file_name(), path.file_name())
        && canon_name != orig_name
    {
        return Err(DesktopError::new(
            "attachment_denied",
            "Attachment path points through a symlink target",
        ));
    }
    Ok(canonical)
}

pub fn stage_attachment_files(
    paths: &[String],
    drafts: &StdMutex<HashMap<String, StagedDraft>>,
    secrets: &[String],
) -> Result<Vec<StagedAttachmentDto>, DesktopError> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    if paths.len() > MAX_STAGED_DRAFTS {
        return Err(DesktopError::new(
            "too_many_attachments",
            format!("At most {MAX_STAGED_DRAFTS} attachments may be staged at once"),
        ));
    }

    let mut prepared_items = Vec::with_capacity(paths.len());
    for raw_path in paths {
        let path = PathBuf::from(raw_path.trim());
        let canonical = verify_regular_no_symlink(&path, secrets)?;
        let (mime, kind) = infer_mime_and_kind(&canonical)?;

        let file = fs::File::open(&canonical).map_err(|err| {
            DesktopError::new(
                "attachment_read_error",
                redaction::redact_str(&err.to_string(), secrets),
            )
        })?;
        let meta = file.metadata().map_err(|err| {
            DesktopError::new(
                "attachment_read_error",
                redaction::redact_str(&err.to_string(), secrets),
            )
        })?;
        if !meta.is_file() || meta.len() > MAX_ATTACHMENT_BYTES as u64 {
            return Err(DesktopError::new(
                "attachment_too_large",
                "Attachment exceeds the 32 MiB limit",
            ));
        }
        // Identity of the open handle — the file these bytes were actually
        // read from, compared again when the attachment is submitted.
        let identity = file_identity(&meta);

        let mut bytes = Vec::new();
        file.take(MAX_ATTACHMENT_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|err| {
                DesktopError::new(
                    "attachment_read_error",
                    redaction::redact_str(&err.to_string(), secrets),
                )
            })?;
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            return Err(DesktopError::new(
                "attachment_too_large",
                "Attachment exceeds the 32 MiB limit",
            ));
        }

        let id = format!("draft_{}", Uuid::now_v7().simple());
        let filename = canonical
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "attachment".into());
        let path_str = canonical.to_string_lossy().into_owned();
        let dto = StagedAttachmentDto {
            id: id.clone(),
            token: format!("@{path_str}"),
            path: path_str,
            filename,
            mime: mime.to_owned(),
            size_bytes: bytes.len() as u64,
            kind: kind.to_owned(),
            preview_url: format!("{ATTACHMENT_SCHEME}://localhost/draft/{id}"),
        };
        prepared_items.push(StagedDraft {
            dto,
            bytes,
            identity,
        });
    }

    let mut guard = drafts
        .lock()
        .map_err(|_| DesktopError::new("state_lock", "staged attachment lock failed"))?;
    let mut existing_bytes: usize = guard.values().map(|d| d.bytes.len()).sum();
    for item in &prepared_items {
        existing_bytes = existing_bytes.saturating_add(item.bytes.len());
    }
    if existing_bytes > MAX_STAGED_TOTAL_BYTES || guard.len() + prepared_items.len() > 64 {
        return Err(DesktopError::new(
            "attachment_limit_exceeded",
            "Staged attachments exceed the total count or size limit",
        ));
    }

    let mut out = Vec::with_capacity(prepared_items.len());
    for item in prepared_items {
        out.push(item.dto.clone());
        guard.insert(item.dto.id.clone(), item);
    }
    Ok(out)
}

/// Verify that every submitted attachment still points at the file the helper
/// staged. Attachments whose path matches no staged draft (markers typed
/// directly into a prompt by the CLI/TUI) are skipped — their bytes were
/// never vouched for by staging. A staged file that was replaced (different
/// inode), rewritten in place (different size), turned into a symlink, or
/// deleted rejects the submit so the client can re-attach (review A-07).
pub fn verify_staged_identities(
    drafts: &StdMutex<HashMap<String, StagedDraft>>,
    attachments: &[AttachmentTokenDto],
) -> Result<(), DesktopError> {
    if attachments.is_empty() {
        return Ok(());
    }
    let Ok(guard) = drafts.lock() else {
        return Err(DesktopError::new(
            "state_lock",
            "staged attachment lock failed",
        ));
    };
    for item in attachments {
        let Some(draft) = guard.values().find(|draft| draft.dto.path == item.path) else {
            continue;
        };
        let path = PathBuf::from(&item.path);
        let sym_meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(_) => {
                return Err(DesktopError::new(
                    "attachment_missing",
                    format!(
                        "Attachment '{}' was removed after staging; attach it again",
                        draft.dto.filename
                    ),
                ));
            }
        };
        if sym_meta.file_type().is_symlink() || !sym_meta.is_file() {
            return Err(DesktopError::new(
                "attachment_changed",
                format!(
                    "Attachment '{}' no longer points at a regular file; attach it again",
                    draft.dto.filename
                ),
            ));
        }
        if file_identity(&sym_meta) != draft.identity {
            return Err(DesktopError::new(
                "attachment_changed",
                format!(
                    "Attachment '{}' changed since it was staged; attach it again",
                    draft.dto.filename
                ),
            ));
        }
    }
    Ok(())
}

fn percent_decode(input: &str) -> Result<String, ()> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(());
            }
            let hi = (bytes[i + 1] as char).to_digit(16).ok_or(())?;
            let lo = (bytes[i + 2] as char).to_digit(16).ok_or(())?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ())
}

/// Minimal URI split: `scheme://host/path?query`.
fn split_uri(raw: &str) -> Option<(&str, &str, String, &str)> {
    let (scheme, rest) = raw.split_once("://")?;
    let (authority, path_and_query) = rest.split_once('/')?;
    let (path, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (format!("/{p}"), q),
        None => (format!("/{path_and_query}"), ""),
    };
    Some((scheme, authority, path, query))
}

/// Resolve a `soyo-attachment://` (or legacy alias / localhost http alias) request
/// against staged drafts and the open/active sessions' OutputStores.
pub fn resolve_attachment_request(
    scope: &StdMutex<ActiveAttachmentScope>,
    drafts: &StdMutex<HashMap<String, StagedDraft>>,
    method: &str,
    raw_uri: &str,
) -> AttachmentPayload {
    if !method.eq_ignore_ascii_case("GET") {
        return AttachmentPayload::error(405, "Method not allowed");
    }
    if raw_uri.contains('\0') {
        return AttachmentPayload::error(400, "Malformed URI");
    }

    let Some((scheme, host, path, query)) = split_uri(raw_uri) else {
        return AttachmentPayload::error(400, "Invalid URI");
    };
    let valid_scheme = scheme == ATTACHMENT_SCHEME || scheme == ATTACHMENT_SCHEME_LEGACY;
    let valid_http_local = (scheme == "http" || scheme == "https")
        && (host == format!("{ATTACHMENT_SCHEME}.localhost")
            || host == format!("{ATTACHMENT_SCHEME_LEGACY}.localhost"));
    if !valid_scheme && !valid_http_local {
        return AttachmentPayload::error(403, "Disallowed scheme");
    }

    if path.contains("..") || path.contains('\\') {
        return AttachmentPayload::error(400, "Path traversal denied");
    }

    if let Some(draft_id) = path.strip_prefix("/draft/") {
        if draft_id.is_empty() || draft_id.contains('/') {
            return AttachmentPayload::error(404, "Draft not found");
        }
        let Ok(guard) = drafts.lock() else {
            return AttachmentPayload::error(500, "Attachment store lock failed");
        };
        let Some(entry) = guard.get(draft_id) else {
            return AttachmentPayload::error(404, "Draft not found");
        };
        if entry.bytes.len() > MAX_ATTACHMENT_BYTES {
            return AttachmentPayload::error(413, "Attachment exceeds size limit");
        }
        return AttachmentPayload {
            status: 200,
            content_type: safe_response_mime(&entry.dto.mime),
            body: entry.bytes.clone(),
        };
    }

    if let Some(session_str) = path.strip_prefix("/media/") {
        let session_str = session_str.trim_end_matches('/');
        if session_str.is_empty() || session_str.contains('/') {
            return AttachmentPayload::error(400, "Invalid media path");
        }
        let Ok(requested_session) =
            serde_json::from_value::<SessionId>(serde_json::json!(session_str))
        else {
            return AttachmentPayload::error(400, "Invalid session ID");
        };
        let Some(ref_encoded) = query.split('&').find_map(|pair| pair.strip_prefix("ref=")) else {
            return AttachmentPayload::error(400, "Missing media reference");
        };
        let Ok(reference) = percent_decode(ref_encoded) else {
            return AttachmentPayload::error(400, "Invalid encoded media reference");
        };

        let media = match scope.lock() {
            Ok(guard) => guard.get(&requested_session).cloned(),
            Err(_) => return AttachmentPayload::error(500, "Attachment scope lock failed"),
        };
        let Some(media) = media else {
            return AttachmentPayload::error(403, "Attachment does not belong to an open session");
        };

        let loaded = match media.load_media(requested_session, &reference) {
            Ok(loaded) => loaded,
            Err(_) => {
                return AttachmentPayload::error(404, "Session media artifact not found");
            }
        };
        let Ok(bytes) = STANDARD.decode(loaded.data.as_bytes()) else {
            return AttachmentPayload::error(500, "Stored media payload is corrupt");
        };
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            return AttachmentPayload::error(413, "Attachment exceeds size limit");
        }
        return AttachmentPayload {
            status: 200,
            content_type: safe_response_mime(&loaded.mime),
            body: bytes,
        };
    }

    AttachmentPayload::error(404, "Unknown attachment route")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decode_handles_scheme_colons_slashes_and_utf8() {
        assert_eq!(
            percent_decode("soyo-media%3A%2F%2Fobj%2F%E4%B8%AD%E6%96%87").unwrap(),
            "soyo-media://obj/中文"
        );
        assert!(percent_decode("bad%2").is_err());
        assert!(percent_decode("bad%zz").is_err());
    }

    #[test]
    fn staging_limit_exceeded_preserves_existing_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.txt");
        std::fs::write(&file, b"hello").unwrap();
        let drafts = StdMutex::new(HashMap::new());
        let first =
            stage_attachment_files(&[file.to_string_lossy().into_owned()], &drafts, &[]).unwrap();
        assert_eq!(first.len(), 1);

        // Fill drafts to hit the 64-entry ceiling, then try one more batch.
        for i in 0..63 {
            let mut dto = first[0].clone();
            dto.id = format!("extra_{i}");
            drafts.lock().unwrap().insert(
                dto.id.clone(),
                StagedDraft {
                    dto,
                    bytes: vec![1],
                    identity: StagedFileIdentity {
                        dev: 0,
                        inode: 0,
                        size: 1,
                    },
                },
            );
        }
        let err = stage_attachment_files(&[file.to_string_lossy().into_owned()], &drafts, &[])
            .unwrap_err();
        assert_eq!(err.code, "attachment_limit_exceeded");
        assert_eq!(drafts.lock().unwrap().len(), 64);
    }

    #[test]
    fn submit_accepts_an_unchanged_staged_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shot.png");
        std::fs::write(&file, b"png").unwrap();
        let drafts = StdMutex::new(HashMap::new());
        let staged =
            stage_attachment_files(&[file.to_string_lossy().into_owned()], &drafts, &[]).unwrap();
        let token = AttachmentTokenDto {
            token: staged[0].token.clone(),
            path: staged[0].path.clone(),
        };
        assert!(verify_staged_identities(&drafts, &[token]).is_ok());
        // Attachments that were never staged are out of scope for the check.
        let typed = AttachmentTokenDto {
            token: "@/nowhere/typed.png".into(),
            path: "/nowhere/typed.png".into(),
        };
        assert!(verify_staged_identities(&drafts, &[typed]).is_ok());
        assert!(verify_staged_identities(&drafts, &[]).is_ok());
    }

    #[test]
    fn submit_rejects_a_replaced_staged_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shot.png");
        std::fs::write(&file, b"png").unwrap();
        let drafts = StdMutex::new(HashMap::new());
        let staged =
            stage_attachment_files(&[file.to_string_lossy().into_owned()], &drafts, &[]).unwrap();
        // Another local user swaps the file for their own content.
        std::fs::remove_file(&file).unwrap();
        std::fs::write(&file, b"someone-else").unwrap();
        let token = AttachmentTokenDto {
            token: staged[0].token.clone(),
            path: staged[0].path.clone(),
        };
        let err = verify_staged_identities(&drafts, &[token]).unwrap_err();
        assert_eq!(err.code, "attachment_changed");
    }

    #[test]
    fn submit_rejects_a_rewritten_or_missing_staged_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.txt");
        std::fs::write(&file, b"short").unwrap();
        let drafts = StdMutex::new(HashMap::new());
        let staged =
            stage_attachment_files(&[file.to_string_lossy().into_owned()], &drafts, &[]).unwrap();
        let token = AttachmentTokenDto {
            token: staged[0].token.clone(),
            path: staged[0].path.clone(),
        };

        // Same inode, different size: the file was rewritten in place.
        std::fs::write(&file, b"much longer content now").unwrap();
        let err = verify_staged_identities(&drafts, std::slice::from_ref(&token)).unwrap_err();
        assert_eq!(err.code, "attachment_changed");

        // Deleted between staging and submit.
        std::fs::remove_file(&file).unwrap();
        let err = verify_staged_identities(&drafts, &[token]).unwrap_err();
        assert_eq!(err.code, "attachment_missing");
    }

    #[test]
    fn submit_rejects_a_staged_path_swapped_to_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.png");
        std::fs::write(&target, b"target").unwrap();
        let file = dir.path().join("link.png");
        std::fs::write(&file, b"png").unwrap();
        let drafts = StdMutex::new(HashMap::new());
        let staged =
            stage_attachment_files(&[file.to_string_lossy().into_owned()], &drafts, &[]).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&target, &file).unwrap();
        let token = AttachmentTokenDto {
            token: staged[0].token.clone(),
            path: staged[0].path.clone(),
        };
        let err = verify_staged_identities(&drafts, &[token]).unwrap_err();
        assert_eq!(err.code, "attachment_changed");
    }
}
