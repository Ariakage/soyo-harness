//! User-level desktop preferences and global instructions files under `~/.soyo/`.
//! Blocking file IO is offloaded to the blocking pool (`tokio::task::spawn_blocking`).
//! Every desktop-preferences read-modify-write cycle is serialized by a
//! process-wide lock and published through a unique temp file, so concurrent
//! fire-and-forget updates cannot interleave or reset each other's fields.

use soyo_ipc::types::{DesktopError, DesktopPrefsDto, GlobalPromptDto};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

fn home_dir() -> Result<PathBuf, DesktopError> {
    let home = std::env::var("HOME")
        .ok()
        .or_else(|| std::env::var("USERPROFILE").ok())
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| DesktopError::new("invalid_config", "HOME is not set"))?;
    Ok(PathBuf::from(home))
}

fn soyo_home_dir() -> Result<PathBuf, DesktopError> {
    Ok(home_dir()?.join(".soyo"))
}

fn desktop_prefs_path() -> Result<PathBuf, DesktopError> {
    Ok(soyo_home_dir()?.join("desktop_prefs.json"))
}

/// Serializes desktop-preferences read-modify-write cycles inside the helper
/// process. Locale, theme and recent-workspace updates arrive fire-and-forget
/// from the frontend and may overlap on the blocking pool; without
/// serialization the later cycle replays a stale snapshot and silently resets
/// the fields the earlier cycle had written.
static PREFS_MUTEX: Mutex<()> = Mutex::new(());

fn prefs_guard() -> MutexGuard<'static, ()> {
    // The lock only serializes cycles: a panic inside one leaves the document
    // on disk untouched because the atomic save is its last step, so a
    // poisoned lock protects nothing — recover it and keep serving updates.
    PREFS_MUTEX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn load_prefs_at(path: &Path) -> DesktopPrefsDto {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<DesktopPrefsDto>(&raw).ok())
        .unwrap_or_default()
}

/// One serialized read-modify-write cycle: load the current document, let `f`
/// mutate it (an error from `f` skips the save), then publish atomically.
fn modify_prefs_at<T>(
    path: &Path,
    f: impl FnOnce(&mut DesktopPrefsDto) -> Result<T, DesktopError>,
) -> Result<T, DesktopError> {
    let _guard = prefs_guard();
    let mut prefs = load_prefs_at(path);
    let value = f(&mut prefs)?;
    save_prefs_at(path, &prefs)?;
    Ok(value)
}

fn save_prefs_at(path: &Path, prefs: &DesktopPrefsDto) -> Result<(), DesktopError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| {
            DesktopError::new(
                "io_error",
                format!("Failed to create {}: {err}", parent.display()),
            )
        })?;
    }
    let raw = serde_json::to_string_pretty(prefs)
        .map_err(|err| DesktopError::new("io_error", format!("Failed to encode prefs: {err}")))?;
    // A unique temp name per write: concurrent cycles must never share a temp
    // file, or their contents interleave and one rename publishes a torn or
    // invalid document while the other fails outright.
    let tmp = path.with_file_name(format!(
        "desktop_prefs.tmp.{}.{}",
        std::process::id(),
        uuid::Uuid::now_v7().simple()
    ));
    let mut file = std::fs::File::create(&tmp).map_err(|err| {
        DesktopError::new(
            "io_error",
            format!("Failed to write {}: {err}", tmp.display()),
        )
    })?;
    if let Err(err) = file.write_all(raw.as_bytes()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(DesktopError::new(
            "io_error",
            format!("Failed to write {}: {err}", tmp.display()),
        ));
    }
    // Sync before the rename so a crash cannot publish an empty document.
    if let Err(err) = file.sync_all() {
        let _ = std::fs::remove_file(&tmp);
        return Err(DesktopError::new(
            "io_error",
            format!("Failed to sync {}: {err}", tmp.display()),
        ));
    }
    drop(file);
    std::fs::rename(&tmp, path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        DesktopError::new(
            "io_error",
            format!("Failed to replace {}: {err}", path.display()),
        )
    })
}

const AVATAR_MAX_BYTES: u64 = 4 * 1024 * 1024;

fn read_avatar_data_url(source: &str) -> Result<String, DesktopError> {
    let path = Path::new(source);
    let meta = std::fs::metadata(path).map_err(|err| {
        DesktopError::new("io_error", format!("Cannot read {}: {err}", path.display()))
    })?;
    if meta.len() > AVATAR_MAX_BYTES {
        return Err(DesktopError::new(
            "invalid_input",
            "Avatar image exceeds the 4 MB limit",
        ));
    }
    let mime = match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => {
            return Err(DesktopError::new(
                "invalid_input",
                "Unsupported avatar format; use PNG, JPEG, WebP or GIF",
            ));
        }
    };
    let bytes = std::fs::read(path).map_err(|err| {
        DesktopError::new("io_error", format!("Cannot read {}: {err}", path.display()))
    })?;
    use base64::{Engine, engine::general_purpose::STANDARD};
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

async fn run_prefs_blocking<F, T>(f: F) -> Result<T, DesktopError>
where
    F: FnOnce() -> Result<T, DesktopError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| DesktopError::new("io_error", "Desktop preferences worker failed"))?
}

pub async fn get_desktop_prefs() -> Result<DesktopPrefsDto, DesktopError> {
    // A plain read takes no lock: the atomic rename publish means a reader
    // always observes one complete document, never a partial one.
    let path = desktop_prefs_path()?;
    run_prefs_blocking(move || Ok(load_prefs_at(&path))).await
}

/// Upper bound on the persisted workspace history; older entries drop off.
const RECENT_WORKSPACES_MAX: usize = 12;

/// Move `path` to the front of the recents list, deduplicating exact matches
/// and trimming blanks; the list is capped at [`RECENT_WORKSPACES_MAX`].
fn push_recent_workspace(list: &mut Vec<String>, path: String) {
    list.retain(|entry| entry != &path);
    list.insert(0, path);
    list.retain(|entry| !entry.trim().is_empty());
    list.truncate(RECENT_WORKSPACES_MAX);
}

/// Record a workspace directory at the front of the recents list. Best-effort:
/// persistence failures never block the workspace switch itself.
pub async fn add_recent_workspace(path: String) {
    let _ = run_prefs_blocking(move || {
        let prefs_path = desktop_prefs_path()?;
        modify_prefs_at(&prefs_path, |prefs| {
            push_recent_workspace(&mut prefs.recent_workspaces, path);
            Ok(())
        })
    })
    .await;
}

pub async fn set_nickname(nickname: Option<String>) -> Result<DesktopPrefsDto, DesktopError> {
    let path = desktop_prefs_path()?;
    run_prefs_blocking(move || {
        modify_prefs_at(&path, |prefs| {
            prefs.nickname = nickname
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
            Ok(prefs.clone())
        })
    })
    .await
}

pub async fn set_avatar(source_path: Option<String>) -> Result<DesktopPrefsDto, DesktopError> {
    let path = desktop_prefs_path()?;
    run_prefs_blocking(move || {
        modify_prefs_at(&path, |prefs| {
            prefs.avatar_data = match source_path {
                Some(path) => Some(read_avatar_data_url(&path)?),
                None => None,
            };
            Ok(prefs.clone())
        })
    })
    .await
}

/// Field-wise update payload for one `update_desktop_prefs` call.
#[derive(Default)]
struct PrefsUpdate {
    theme: Option<String>,
    font_size: Option<u16>,
    conversation_font: Option<String>,
    reduce_motion: Option<bool>,
    inspector_open: Option<bool>,
    recent_workspaces: Option<Vec<String>>,
    locale: Option<String>,
}

/// Validate and apply one `update_desktop_prefs` payload onto `prefs` in
/// field order. A validation error skips the caller's save, so the document
/// on disk stays unchanged even though `prefs` may hold earlier fields.
fn apply_prefs_update(
    prefs: &mut DesktopPrefsDto,
    update: PrefsUpdate,
) -> Result<(), DesktopError> {
    let PrefsUpdate {
        theme,
        font_size,
        conversation_font,
        reduce_motion,
        inspector_open,
        recent_workspaces,
        locale,
    } = update;
    if let Some(workspaces) = recent_workspaces {
        let mut cleaned: Vec<String> = Vec::new();
        for entry in workspaces {
            let trimmed = entry.trim().to_owned();
            if !trimmed.is_empty() && !cleaned.contains(&trimmed) {
                cleaned.push(trimmed);
            }
        }
        cleaned.truncate(RECENT_WORKSPACES_MAX);
        prefs.recent_workspaces = cleaned;
    }
    if let Some(theme) = theme {
        match theme.as_str() {
            "system" | "light" | "dark" => prefs.theme = Some(theme),
            _ => {
                return Err(DesktopError::new(
                    "invalid_args",
                    "Theme must be 'system', 'light', or 'dark'",
                ));
            }
        }
    }
    if let Some(size) = font_size {
        if matches!(size, 13 | 14 | 16) {
            prefs.font_size = Some(size);
        } else {
            return Err(DesktopError::new(
                "invalid_args",
                "Font size must be 13, 14, or 16",
            ));
        }
    }
    if let Some(font) = conversation_font {
        match font.as_str() {
            "default" | "serif" | "system" => prefs.conversation_font = Some(font),
            _ => {
                return Err(DesktopError::new(
                    "invalid_args",
                    "Conversation font must be 'default', 'serif', or 'system'",
                ));
            }
        }
    }
    if let Some(reduce) = reduce_motion {
        prefs.reduce_motion = Some(reduce);
    }
    if let Some(open) = inspector_open {
        prefs.inspector_open = Some(open);
    }
    if let Some(locale) = locale {
        match locale.as_str() {
            "en-US" | "zh-CN" | "zh-TW" => prefs.locale = Some(locale),
            _ => {
                return Err(DesktopError::new(
                    "invalid_args",
                    "Locale must be 'en-US', 'zh-CN', or 'zh-TW'",
                ));
            }
        }
    }
    Ok(())
}

pub async fn update_desktop_prefs(
    theme: Option<String>,
    font_size: Option<u16>,
    conversation_font: Option<String>,
    reduce_motion: Option<bool>,
    inspector_open: Option<bool>,
    recent_workspaces: Option<Vec<String>>,
    locale: Option<String>,
) -> Result<DesktopPrefsDto, DesktopError> {
    let path = desktop_prefs_path()?;
    run_prefs_blocking(move || {
        modify_prefs_at(&path, |prefs| {
            apply_prefs_update(
                prefs,
                PrefsUpdate {
                    theme,
                    font_size,
                    conversation_font,
                    reduce_motion,
                    inspector_open,
                    recent_workspaces,
                    locale,
                },
            )?;
            Ok(prefs.clone())
        })
    })
    .await
}

pub async fn get_user_name() -> Result<Option<String>, DesktopError> {
    Ok(std::env::var("USER")
        .ok()
        .or_else(|| std::env::var("USERNAME").ok())
        .filter(|name| !name.trim().is_empty()))
}

fn global_prompt_target() -> Result<PathBuf, DesktopError> {
    Ok(soyo_home_dir()?.join("AGENTS.md"))
}

fn global_prompt_candidates() -> Result<Vec<PathBuf>, DesktopError> {
    let home = home_dir()?;
    Ok([".soyo/AGENTS.md", ".saya/AGENTS.md", ".agents/AGENTS.md"]
        .iter()
        .map(|rel| home.join(rel))
        .collect())
}

pub async fn get_global_prompt() -> Result<GlobalPromptDto, DesktopError> {
    run_prefs_blocking(|| {
        let target = global_prompt_target()?;
        for candidate in global_prompt_candidates()? {
            if candidate.is_file() {
                let content = std::fs::read_to_string(&candidate).map_err(|err| {
                    DesktopError::new(
                        "io_error",
                        format!("Failed to read {}: {err}", candidate.display()),
                    )
                })?;
                return Ok(GlobalPromptDto {
                    content,
                    path: target.to_string_lossy().into_owned(),
                    source_path: (candidate != target)
                        .then(|| candidate.to_string_lossy().into_owned()),
                });
            }
        }
        Ok(GlobalPromptDto {
            content: String::new(),
            path: target.to_string_lossy().into_owned(),
            source_path: None,
        })
    })
    .await
}

pub async fn set_global_prompt(content: String) -> Result<GlobalPromptDto, DesktopError> {
    run_prefs_blocking(move || {
        let target = global_prompt_target()?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                DesktopError::new(
                    "io_error",
                    format!("Failed to create {}: {err}", parent.display()),
                )
            })?;
        }
        std::fs::write(&target, &content).map_err(|err| {
            DesktopError::new(
                "io_error",
                format!("Failed to write {}: {err}", target.display()),
            )
        })?;
        Ok(GlobalPromptDto {
            content,
            path: target.to_string_lossy().into_owned(),
            source_path: None,
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::{
        PrefsUpdate, apply_prefs_update, load_prefs_at, modify_prefs_at, push_recent_workspace,
        run_prefs_blocking,
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn push_recent_workspace_prepends_and_dedupes() {
        let mut list = vec!["/a".to_string(), "/b".to_string()];
        push_recent_workspace(&mut list, "/b".to_string());
        assert_eq!(list, vec!["/b", "/a"]);
        push_recent_workspace(&mut list, "/c".to_string());
        assert_eq!(list, vec!["/c", "/b", "/a"]);
    }

    #[test]
    fn push_recent_workspace_drops_blanks_and_caps_at_max() {
        let mut list: Vec<String> = (0..20).map(|i| format!("/w{i}")).collect();
        list.push("   ".to_string());
        push_recent_workspace(&mut list, "/new".to_string());
        assert_eq!(list[0], "/new");
        assert_eq!(list.len(), 12);
        assert!(list.iter().all(|entry| !entry.trim().is_empty()));
        assert!(!list.contains(&"/w19".to_string()));
    }

    #[tokio::test]
    async fn concurrent_prefs_cycles_converge_and_stay_parseable() {
        // `A-09`: locale, theme and recents updates arrive fire-and-forget and
        // may overlap on the blocking pool. Cycles must serialize (no field is
        // reset by a stale snapshot), and each publish must leave a complete
        // document (no interleaved temp file, ever).
        let root = tempfile::tempdir().unwrap();
        let prefs_path = root.path().join("desktop_prefs.json");
        let writers: Vec<_> = (0..64u32)
            .map(|round| {
                let prefs_path = prefs_path.clone();
                tokio::spawn(run_prefs_blocking(move || {
                    modify_prefs_at(&prefs_path, |prefs| {
                        if round % 2 == 0 {
                            apply_prefs_update(
                                prefs,
                                PrefsUpdate {
                                    theme: Some("dark".into()),
                                    ..PrefsUpdate::default()
                                },
                            )?;
                        } else {
                            // Locale via the field-level setter; recents via
                            // the incremental push used by
                            // `add_recent_workspace`, so the list grows
                            // monotonically and caps at 12.
                            apply_prefs_update(
                                prefs,
                                PrefsUpdate {
                                    locale: Some("zh-CN".into()),
                                    ..PrefsUpdate::default()
                                },
                            )?;
                            push_recent_workspace(
                                &mut prefs.recent_workspaces,
                                format!("/ws/{round}"),
                            );
                        }
                        Ok(())
                    })
                }))
            })
            .collect();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let reader_stop = stop.clone();
        let reader_path = prefs_path.clone();
        let reader = tokio::spawn(async move {
            let mut complete_reads = 0u32;
            let mut invalid_documents = 0u32;
            while !reader_stop.load(Ordering::Relaxed) {
                match std::fs::read_to_string(&reader_path) {
                    Ok(raw) => {
                        complete_reads += 1;
                        if serde_json::from_str::<soyo_ipc::types::DesktopPrefsDto>(&raw).is_err() {
                            invalid_documents += 1;
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => invalid_documents += 1,
                }
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
            (complete_reads, invalid_documents)
        });
        for writer in writers {
            let result = writer.await.unwrap();
            assert!(result.is_ok(), "prefs cycle failed: {:?}", result.err());
        }
        stop.store(true, Ordering::Relaxed);
        let (complete_reads, invalid_documents) = reader.await.unwrap();
        assert!(complete_reads > 0, "reader observed no published document");
        assert_eq!(
            invalid_documents, 0,
            "a concurrent reader saw a document that did not parse"
        );
        let final_prefs = load_prefs_at(&prefs_path);
        assert_eq!(final_prefs.theme.as_deref(), Some("dark"));
        assert_eq!(final_prefs.locale.as_deref(), Some("zh-CN"));
        assert_eq!(final_prefs.recent_workspaces.len(), 12);
    }
}
