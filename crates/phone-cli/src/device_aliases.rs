//! Persistent device metadata, custom aliases, and `-d <name-or-alias>` resolution.
//!
//! Stores per-device aliases and cached iOS wireless lockdown flags in
//! `~/.phone-cli/devices.json` (overrideable via `PHONE_CLI_DEVICES_FILE`).
//! Writes use `0o700` private directories, `0o600` sibling temp files with
//! atomic rename, and refuse symbolic links along ancestors and target paths.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lusor_ios_native::same_udid;
use serde::{Deserialize, Serialize};

use crate::output::CliError;

/// Environment variable overriding the `~/.phone-cli/devices.json` storage path.
pub const DEVICES_FILE_ENV: &str = "PHONE_CLI_DEVICES_FILE";
/// Schema version written to `devices.json`.
pub const DEVICES_FILE_VERSION: u32 = 1;
/// Maximum allowed length of a device alias in Unicode scalar values.
pub const MAX_ALIAS_CHARS: usize = 64;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const MAX_AUTO_FILE_SUFFIX: u32 = 1000;
const REGISTRY_LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const REGISTRY_LOCK_RETRY_DELAY: Duration = Duration::from_millis(10);
#[cfg(target_os = "linux")]
const STALE_REGISTRY_LOCK_GRACE: Duration = Duration::from_secs(5);
#[cfg(not(target_os = "linux"))]
const STALE_REGISTRY_LOCK_GRACE: Duration = Duration::from_secs(30);

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(v: &bool) -> bool {
    !*v
}

const fn default_version() -> u32 {
    DEVICES_FILE_VERSION
}

/// Persisted metadata for one device in `~/.phone-cli/devices.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredDeviceEntry {
    /// Device ID as recorded (dashed iOS UDID, Android serial, or cloud ID).
    pub id: String,
    /// Optional user-assigned friendly alias set via `phone devices rename`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    /// Whether iOS `EnableWifiConnections` has been confirmed or enabled over USB.
    #[serde(default, skip_serializing_if = "is_false")]
    pub wifi_enabled: bool,
}

/// Persistent device registry stored at `~/.phone-cli/devices.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceRegistry {
    /// Schema version (`1`).
    #[serde(default = "default_version")]
    pub version: u32,
    /// Map from canonical key (normalized iOS UDID or exact Android/cloud ID) to metadata.
    #[serde(default)]
    pub devices: BTreeMap<String, StoredDeviceEntry>,
}

impl Default for DeviceRegistry {
    fn default() -> Self {
        Self {
            version: DEVICES_FILE_VERSION,
            devices: BTreeMap::new(),
        }
    }
}

/// Returns `true` when `id` matches the shape of a physical Apple iOS UDID
/// (24 hex chars such as `00008110-001A2B3C4D5E001E`, or legacy 40 hex chars).
#[must_use]
pub fn is_ios_udid(id: &str) -> bool {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.ends_with('-') {
        return false;
    }
    let mut hex_count = 0usize;
    for ch in trimmed.chars() {
        if ch == '-' {
            continue;
        }
        if !ch.is_ascii_hexdigit() {
            return false;
        }
        hex_count += 1;
    }
    matches!(hex_count, 24 | 40)
}

fn is_uuid_like(id: &str) -> bool {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.ends_with('-') {
        return false;
    }
    let mut hex_count = 0usize;
    for ch in trimmed.chars() {
        if ch == '-' {
            continue;
        }
        if !ch.is_ascii_hexdigit() {
            return false;
        }
        hex_count += 1;
    }
    hex_count == 32
}

/// Normalizes physical iOS UDIDs (stripped hyphens, uppercase) while keeping
/// Android serials, WDA URLs, and cloud device IDs exact.
#[must_use]
pub fn canonical_device_key(id: &str) -> String {
    let trimmed = id.trim();
    if is_ios_udid(trimmed) {
        trimmed
            .chars()
            .filter(|c| *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect()
    } else {
        trimmed.to_string()
    }
}

/// Returns `true` when two device identifiers refer to the same device.
#[must_use]
pub fn device_ids_match(a: &str, b: &str) -> bool {
    let a = a.trim();
    let b = b.trim();
    if a == b {
        return true;
    }
    if (is_ios_udid(a) && is_ios_udid(b)) || (is_uuid_like(a) && is_uuid_like(b)) {
        return same_udid(a, b);
    }
    false
}

/// Validates a custom device alias (`1..=64` trimmed chars, no NUL/newline/control chars).
///
/// # Errors
///
/// Returns exit-2 [`CliError`] if the alias is empty, exceeds 64 chars, or contains control chars.
pub fn validate_device_alias(raw: &str) -> Result<String, CliError> {
    if raw.contains('\0') || raw.chars().any(char::is_control) {
        return Err(CliError::bad_request(
            "bad_request",
            "device alias must not contain NUL, newline, or control characters",
        ));
    }
    let trimmed = raw.trim();
    let count = trimmed.chars().count();
    if count == 0 || count > MAX_ALIAS_CHARS {
        return Err(CliError::bad_request(
            "bad_request",
            format!("device alias must be 1 to {MAX_ALIAS_CHARS} characters after trimming"),
        ));
    }
    Ok(trimmed.to_string())
}

impl DeviceRegistry {
    fn key_for_existing(&self, id: &str) -> Option<String> {
        let canonical = canonical_device_key(id);
        if self.devices.contains_key(&canonical) {
            return Some(canonical);
        }
        self.devices
            .iter()
            .find(|(_, entry)| device_ids_match(&entry.id, id))
            .map(|(k, _)| k.clone())
    }

    /// Looks up the stored entry for `id` (normalizing iOS UDIDs).
    #[must_use]
    pub fn entry_for(&self, id: &str) -> Option<&StoredDeviceEntry> {
        let key = self.key_for_existing(id)?;
        self.devices.get(&key)
    }

    /// Returns the custom alias assigned to `id`, if any.
    #[must_use]
    pub fn alias_for(&self, id: &str) -> Option<&str> {
        self.entry_for(id)?.alias.as_deref()
    }

    /// Returns `true` when `id` already has cached `wifiEnabled == true`.
    #[must_use]
    pub fn is_wifi_enabled(&self, id: &str) -> bool {
        self.entry_for(id).is_some_and(|entry| entry.wifi_enabled)
    }

    /// Finds the stored entry whose custom alias matches `query` case-insensitively.
    #[must_use]
    pub fn resolve_alias(&self, query: &str) -> Option<&StoredDeviceEntry> {
        let want = query.trim().to_lowercase();
        if want.is_empty() {
            return None;
        }
        self.devices.values().find(|entry| {
            entry
                .alias
                .as_deref()
                .is_some_and(|a| a.to_lowercase() == want)
        })
    }

    /// Assigns `raw_alias` to `id`, rejecting invalid aliases or case-insensitive duplicates
    /// belonging to a different device ID.
    ///
    /// # Errors
    ///
    /// Returns exit-2 [`CliError`] on invalid ID/alias or duplicate alias conflict.
    pub fn set_alias(&mut self, id: &str, raw_alias: &str) -> Result<String, CliError> {
        let trimmed_id = id.trim();
        if trimmed_id.is_empty()
            || trimmed_id.contains('\0')
            || trimmed_id.chars().any(char::is_control)
        {
            return Err(CliError::bad_request(
                "bad_request",
                "device ID must be non-empty and contain no control characters",
            ));
        }
        let alias = validate_device_alias(raw_alias)?;
        let alias_lower = alias.to_lowercase();
        let target_key = self
            .key_for_existing(trimmed_id)
            .unwrap_or_else(|| canonical_device_key(trimmed_id));

        for (key, entry) in &self.devices {
            if key != &target_key
                && entry
                    .alias
                    .as_deref()
                    .is_some_and(|existing| existing.to_lowercase() == alias_lower)
            {
                return Err(CliError::bad_request(
                    "duplicate_alias",
                    format!(
                        "alias \"{alias}\" is already assigned to device {}; clear or rename that device first",
                        entry.id
                    ),
                ));
            }
        }

        let entry = self
            .devices
            .entry(target_key)
            .or_insert_with(|| StoredDeviceEntry {
                id: trimmed_id.to_string(),
                alias: None,
                wifi_enabled: false,
            });
        entry.id = trimmed_id.to_string();
        entry.alias = Some(alias.clone());
        Ok(alias)
    }

    /// Clears the custom alias for a device matched by ID or current alias.
    ///
    /// Returns the previous entry if an alias was removed.
    pub fn clear_alias(&mut self, id_or_alias: &str) -> Option<StoredDeviceEntry> {
        let key = self.key_for_existing(id_or_alias).or_else(|| {
            let want = id_or_alias.trim().to_lowercase();
            if want.is_empty() {
                return None;
            }
            self.devices
                .iter()
                .find(|(_, entry)| {
                    entry
                        .alias
                        .as_deref()
                        .is_some_and(|a| a.to_lowercase() == want)
                })
                .map(|(k, _)| k.clone())
        })?;

        let prev = self.devices.get(&key)?.clone();
        prev.alias.as_ref()?;

        let remove_entry = if let Some(entry) = self.devices.get_mut(&key) {
            entry.alias = None;
            !entry.wifi_enabled
        } else {
            false
        };
        if remove_entry {
            self.devices.remove(&key);
        }
        Some(prev)
    }

    /// Records `wifiEnabled = true` for `id`, returning `true` if the value changed.
    pub fn mark_wifi_enabled(&mut self, id: &str) -> bool {
        let trimmed_id = id.trim();
        if trimmed_id.is_empty() {
            return false;
        }
        let target_key = self
            .key_for_existing(trimmed_id)
            .unwrap_or_else(|| canonical_device_key(trimmed_id));
        let entry = self
            .devices
            .entry(target_key)
            .or_insert_with(|| StoredDeviceEntry {
                id: trimmed_id.to_string(),
                alias: None,
                wifi_enabled: false,
            });
        if entry.wifi_enabled {
            return false;
        }
        entry.wifi_enabled = true;
        true
    }
}

/// Candidate device metadata used by [`resolve_device_query`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvableDevice {
    /// Canonical device ID (Android serial, iOS UDID, WDA URL, or cloud device ID).
    pub id: String,
    /// Optional real device display name (for example `Alex's iPhone`).
    pub name: Option<String>,
    /// Optional model fallback when `name` is absent.
    pub model: Option<String>,
    /// Whether iOS UDID normalization (`same_udid`) applies.
    pub is_ios: bool,
}

impl ResolvableDevice {
    fn matches_id(&self, query: &str) -> bool {
        self.id == query || (self.is_ios && same_udid(&self.id, query))
    }

    fn display_name(&self) -> Option<&str> {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
    }
}

/// Result of resolving a `-d <name-or-alias>` query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceLookup {
    /// Matched a currently visible device unambiguously (via ID, alias, or display name).
    MatchedLive(String),
    /// Matched a custom alias stored in `devices.json`, but that ID is not in `live`.
    MatchedStoredAlias {
        /// Stored custom alias.
        alias: String,
        /// Stored canonical device ID.
        id: String,
    },
    /// No live device or stored alias matched the query.
    NotFound,
}

/// Resolves a user-supplied device selector with strict priority:
/// 1. Exact ID (or `same_udid` for iOS)
/// 2. Exact case-insensitive custom alias from `registry`
/// 3. Exact case-insensitive real device display name (exit-2 `ambiguous_device` on 2+ matches)
///
/// # Errors
///
/// Returns exit-2 [`CliError`] with code `ambiguous_device` when two or more live devices
/// share the same case-insensitive display name.
pub fn resolve_device_query(
    query: &str,
    live: &[ResolvableDevice],
    registry: &DeviceRegistry,
) -> Result<DeviceLookup, CliError> {
    let want = query.trim();
    if want.is_empty() {
        return Ok(DeviceLookup::NotFound);
    }

    // Priority 1: exact ID / same_udid
    if let Some(found) = live.iter().find(|dev| dev.matches_id(want)) {
        return Ok(DeviceLookup::MatchedLive(found.id.clone()));
    }

    // Priority 2: exact case-insensitive custom alias
    if let Some(entry) = registry.resolve_alias(want) {
        if let Some(found) = live.iter().find(|dev| dev.matches_id(&entry.id)) {
            return Ok(DeviceLookup::MatchedLive(found.id.clone()));
        }
        return Ok(DeviceLookup::MatchedStoredAlias {
            alias: entry.alias.clone().unwrap_or_else(|| want.to_string()),
            id: entry.id.clone(),
        });
    }

    // Priority 3: exact case-insensitive real device display name
    let want_lower = want.to_lowercase();
    let mut matches: Vec<&ResolvableDevice> = Vec::new();
    for dev in live {
        let name_matches = dev
            .display_name()
            .is_some_and(|n| n.to_lowercase() == want_lower);
        let model_matches = dev
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_some_and(|m| m.to_lowercase() == want_lower);
        if name_matches || model_matches {
            let already = matches.iter().any(|existing| existing.matches_id(&dev.id));
            if !already {
                matches.push(dev);
            }
        }
    }

    match matches.len() {
        0 => Ok(DeviceLookup::NotFound),
        1 => Ok(DeviceLookup::MatchedLive(matches[0].id.clone())),
        n => {
            let ids: Vec<String> = matches
                .iter()
                .map(|d| {
                    if let Some(alias) = registry.alias_for(&d.id) {
                        format!("{} (alias \"{}\")", d.id, alias)
                    } else {
                        d.id.clone()
                    }
                })
                .collect();
            Err(CliError::bad_request(
                "ambiguous_device",
                format!(
                    "device name \"{want}\" matches {n} devices ({}); pass --device <id> or assign unique aliases with `phone devices rename`",
                    ids.join(", ")
                ),
            ))
        }
    }
}

/// Resolves the default devices registry file path (`PHONE_CLI_DEVICES_FILE` or `~/.phone-cli/devices.json`).
#[must_use]
pub fn default_devices_file() -> PathBuf {
    if let Ok(override_path) = std::env::var(DEVICES_FILE_ENV) {
        let trimmed = override_path.trim();
        if !trimmed.is_empty() {
            return resolve_path(Path::new(trimmed));
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(
            || std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            PathBuf::from,
        );
    home.join(".phone-cli").join("devices.json")
}

fn resolve_path(raw: &Path) -> PathBuf {
    if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| raw.to_path_buf(), |cwd| cwd.join(raw))
    }
}

fn is_macos_system_symlink(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        let expected = match path.to_str() {
            Some("/var") => "private/var",
            Some("/tmp") => "private/tmp",
            Some("/etc") => "private/etc",
            _ => return false,
        };
        fs::read_link(path).is_ok_and(|target| {
            let s = target.to_string_lossy();
            s == expected || s == format!("/{expected}")
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

fn check_no_symlink_components(path: &Path, label: &str) -> Result<(), CliError> {
    let mut cur = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => {
                cur.push(component.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                cur.push("..");
            }
            Component::Normal(part) => {
                cur.push(part);
                match fs::symlink_metadata(&cur) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() && !is_macos_system_symlink(&cur) {
                            return Err(CliError::bad_request(
                                "unsafe_path",
                                format!("refusing symbolic link at {label}: {}", cur.display()),
                            ));
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
                    Err(err) => {
                        return Err(CliError::runtime(
                            "io_error",
                            format!("failed to inspect {label}: {err}"),
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn check_not_symlink(path: &Path, label: &str) -> Result<Option<fs::Metadata>, CliError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(CliError::bad_request(
                    "unsafe_path",
                    format!("refusing symbolic link at {label}: {}", path.display()),
                ));
            }
            Ok(Some(meta))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(CliError::runtime(
            "io_error",
            format!("failed to inspect {label}: {err}"),
        )),
    }
}

fn is_shared_root_dir(path: &Path) -> bool {
    if matches!(
        path.to_str(),
        Some("/" | "/tmp" | "/private/tmp" | "/var/tmp" | "/private/var/tmp")
    ) {
        return true;
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .is_some_and(|home| Path::new(&home) == path)
}

fn set_private_dir_mode(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

fn check_not_symlink_dir(path: &Path, label: &str) -> Result<Option<fs::Metadata>, CliError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                if is_macos_system_symlink(path) {
                    return fs::metadata(path).map(Some).map_err(|err| {
                        CliError::runtime("io_error", format!("failed to inspect {label}: {err}"))
                    });
                }
                return Err(CliError::bad_request(
                    "unsafe_path",
                    format!("refusing symbolic link at {label}: {}", path.display()),
                ));
            }
            Ok(Some(meta))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(CliError::runtime(
            "io_error",
            format!("failed to inspect {label}: {err}"),
        )),
    }
}

fn ensure_private_parent_dir(dir: &Path) -> Result<(), CliError> {
    let resolved = resolve_path(dir);
    check_no_symlink_components(&resolved, "devices directory")?;

    let mut to_create = Vec::new();
    let mut cur = resolved.clone();
    while !cur.exists() {
        to_create.push(cur.clone());
        if !cur.pop() {
            break;
        }
    }

    if let Some(meta) = check_not_symlink_dir(&cur, "devices ancestor")? {
        if !meta.is_dir() {
            return Err(CliError::bad_request(
                "unsafe_path",
                format!(
                    "devices directory ancestor is not a directory: {}",
                    cur.display()
                ),
            ));
        }
    }

    for sub in to_create.into_iter().rev() {
        check_not_symlink(&sub, "devices directory")?;
        if let Err(err) = fs::create_dir(&sub) {
            if err.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(CliError::runtime(
                    "io_error",
                    format!("failed to create {}: {err}", sub.display()),
                ));
            }
        }
        set_private_dir_mode(&sub).map_err(|err| {
            CliError::runtime(
                "io_error",
                format!("failed to set 0700 on {}: {err}", sub.display()),
            )
        })?;
    }

    if let Some(meta) = check_not_symlink_dir(&resolved, "devices directory")? {
        if !meta.is_dir() {
            return Err(CliError::bad_request(
                "unsafe_path",
                format!(
                    "devices parent path is not a directory: {}",
                    resolved.display()
                ),
            ));
        }
        if !is_shared_root_dir(&resolved) {
            set_private_dir_mode(&resolved).map_err(|err| {
                CliError::runtime(
                    "io_error",
                    format!("failed to set 0700 on {}: {err}", resolved.display()),
                )
            })?;
        }
    }
    Ok(())
}

/// Atomically writes `bytes` to `path` via a `0o600` sibling `create_new` temp file + rename,
/// refusing symbolic links along every non-system ancestor and at the target path.
///
/// Unlike [`save_device_registry`], existing parent directories are not `chmod`ded so user
/// destinations such as `.` or `/tmp/snap.png` keep their permissions on macOS and Linux.
///
/// # Errors
///
/// Returns [`CliError`] on symlink violations or filesystem failures.
pub(crate) fn write_private_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), CliError> {
    let resolved = resolve_path(path);
    check_no_symlink_components(&resolved, "output file")?;

    let parent = resolved
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            CliError::bad_request(
                "unsafe_path",
                format!(
                    "output file has no parent directory: {}",
                    resolved.display()
                ),
            )
        })?;

    if let Some(meta) = check_not_symlink_dir(parent, "output directory")? {
        if !meta.is_dir() {
            return Err(CliError::bad_request(
                "unsafe_path",
                format!(
                    "output parent path is not a directory: {}",
                    parent.display()
                ),
            ));
        }
    } else {
        fs::create_dir_all(parent).map_err(|err| {
            CliError::runtime(
                "io_error",
                format!("failed to create directory {}: {err}", parent.display()),
            )
        })?;
        check_no_symlink_components(&resolved, "output file")?;
    }

    if let Some(meta) = check_not_symlink(&resolved, "output file")? {
        if !meta.is_file() {
            return Err(CliError::bad_request(
                "unsafe_path",
                format!("output path is not a regular file: {}", resolved.display()),
            ));
        }
    }

    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = resolved
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("phone-cli.tmp");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts.open(&tmp_path).map_err(|err| {
        CliError::runtime(
            "io_error",
            format!("failed to create temp file {}: {err}", tmp_path.display()),
        )
    })?;

    if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&tmp_path);
        return Err(CliError::runtime(
            "io_error",
            format!("failed to write temp file {}: {err}", tmp_path.display()),
        ));
    }
    drop(file);

    if let Err(err) = check_not_symlink(&resolved, "output file") {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, &resolved) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CliError::runtime(
            "io_error",
            format!("failed to replace {}: {err}", resolved.display()),
        ));
    }
    Ok(())
}

/// Atomically creates and writes `bytes` to a new `0o600` file in `dir` without clobbering
/// existing files. Tries `<stem>.<ext>`, then `<stem>-1.<ext>`, ..., up to
/// `<stem>-1000.<ext>`. Refuses symbolic links along ancestors and at candidate paths.
///
/// # Errors
///
/// Returns [`CliError`] on symlink violations, exhausted candidate names (`already_exists`),
/// or filesystem failures (`io_error`).
pub(crate) fn write_private_file_auto_named(
    dir: &Path,
    stem: &str,
    ext: &str,
    bytes: &[u8],
) -> Result<PathBuf, CliError> {
    let resolved_dir = resolve_path(dir);
    check_no_symlink_components(&resolved_dir, "output directory")?;

    if let Some(meta) = check_not_symlink_dir(&resolved_dir, "output directory")? {
        if !meta.is_dir() {
            return Err(CliError::bad_request(
                "unsafe_path",
                format!(
                    "output parent path is not a directory: {}",
                    resolved_dir.display()
                ),
            ));
        }
    } else {
        fs::create_dir_all(&resolved_dir).map_err(|err| {
            CliError::runtime(
                "io_error",
                format!(
                    "failed to create directory {}: {err}",
                    resolved_dir.display()
                ),
            )
        })?;
        check_no_symlink_components(&resolved_dir, "output directory")?;
    }

    for suffix in 0..=MAX_AUTO_FILE_SUFFIX {
        let file_name = if suffix == 0 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem}-{suffix}.{ext}")
        };
        let resolved_candidate = resolved_dir.join(&file_name);

        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }

        match opts.open(&resolved_candidate) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&resolved_candidate);
                    return Err(CliError::runtime(
                        "io_error",
                        format!("failed to write {}: {err}", resolved_candidate.display()),
                    ));
                }
                return Ok(dir.join(file_name));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                check_not_symlink(&resolved_candidate, "output file")?;
            }
            Err(err) => {
                return Err(CliError::runtime(
                    "io_error",
                    format!("failed to create {}: {err}", resolved_candidate.display()),
                ));
            }
        }
    }

    Err(CliError::runtime(
        "already_exists",
        format!(
            "all auto-named output paths {stem}.{ext} through {stem}-{MAX_AUTO_FILE_SUFFIX}.{ext} already exist in {}",
            dir.display()
        ),
    ))
}

/// Loads a [`DeviceRegistry`] from `path`, returning an empty registry if `path` does not exist.
///
/// # Errors
///
/// Returns [`CliError`] on symlink violations, I/O errors, or corrupt JSON.
pub fn load_device_registry(path: &Path) -> Result<DeviceRegistry, CliError> {
    let resolved = resolve_path(path);
    check_no_symlink_components(&resolved, "devices file")?;
    let Some(meta) = check_not_symlink(&resolved, "devices file")? else {
        return Ok(DeviceRegistry::default());
    };
    if !meta.is_file() {
        return Err(CliError::bad_request(
            "unsafe_path",
            format!("devices path is not a regular file: {}", resolved.display()),
        ));
    }
    let raw = fs::read_to_string(&resolved).map_err(|err| {
        CliError::runtime(
            "io_error",
            format!("failed to read {}: {err}", resolved.display()),
        )
    })?;
    serde_json::from_str(&raw).map_err(|err| {
        CliError::bad_request(
            "invalid_devices_file",
            format!("corrupt devices file {}: {err}", resolved.display()),
        )
    })
}

/// Loads the default device registry (`PHONE_CLI_DEVICES_FILE` or `~/.phone-cli/devices.json`).
///
/// # Errors
///
/// Returns [`CliError`] on symlink violations, I/O errors, or corrupt JSON.
pub fn load_default_device_registry() -> Result<DeviceRegistry, CliError> {
    load_device_registry(&default_devices_file())
}

/// Loads the default device registry, returning an empty registry if unreadable.
#[must_use]
pub fn load_default_device_registry_best_effort() -> DeviceRegistry {
    load_default_device_registry().unwrap_or_default()
}

/// Atomically writes `registry` to `path` with `0o700` parent directory, `0o600` private temp
/// file + rename, and symlink refusal on ancestors and target.
///
/// # Errors
///
/// Returns [`CliError`] on symlink violations, serialization errors, or filesystem failures.
pub fn save_device_registry(path: &Path, registry: &DeviceRegistry) -> Result<(), CliError> {
    let resolved = resolve_path(path);
    check_no_symlink_components(&resolved, "devices file")?;

    let parent = resolved
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            CliError::bad_request(
                "unsafe_path",
                format!(
                    "devices file has no parent directory: {}",
                    resolved.display()
                ),
            )
        })?;
    ensure_private_parent_dir(parent)?;

    if let Some(meta) = check_not_symlink(&resolved, "devices file")? {
        if !meta.is_file() {
            return Err(CliError::bad_request(
                "unsafe_path",
                format!("devices path is not a regular file: {}", resolved.display()),
            ));
        }
    }

    let encoded = serde_json::to_string_pretty(registry).map_err(|err| {
        CliError::runtime(
            "serialize_error",
            format!("failed to encode devices registry: {err}"),
        )
    })?;

    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = resolved
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("devices.json");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts.open(&tmp_path).map_err(|err| {
        CliError::runtime(
            "io_error",
            format!("failed to open temp devices file: {err}"),
        )
    })?;

    if let Err(err) = file
        .write_all(encoded.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.sync_all())
    {
        drop(file);
        let _ = fs::remove_file(&tmp_path);
        return Err(CliError::runtime(
            "io_error",
            format!("failed to write temp devices file: {err}"),
        ));
    }
    drop(file);

    if let Err(err) = check_not_symlink(&resolved, "devices file") {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, &resolved) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CliError::runtime(
            "io_error",
            format!("failed to replace devices file: {err}"),
        ));
    }
    Ok(())
}

/// Saves `registry` to the default devices registry file path.
///
/// # Errors
///
/// Returns [`CliError`] on symlink violations or filesystem failures.
pub fn save_default_device_registry(registry: &DeviceRegistry) -> Result<(), CliError> {
    save_device_registry(&default_devices_file(), registry)
}

fn registry_lock_path(resolved_registry: &Path) -> PathBuf {
    let mut lock_os = resolved_registry.as_os_str().to_os_string();
    lock_os.push(".lock");
    PathBuf::from(lock_os)
}

#[derive(Debug)]
struct DeviceRegistryLock {
    path: PathBuf,
    payload: String,
}

impl DeviceRegistryLock {
    fn acquire(registry_path: &Path) -> Result<Self, CliError> {
        let resolved = resolve_path(registry_path);
        check_no_symlink_components(&resolved, "devices file")?;

        let parent = resolved
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| {
                CliError::bad_request(
                    "unsafe_path",
                    format!(
                        "devices file has no parent directory: {}",
                        resolved.display()
                    ),
                )
            })?;
        ensure_private_parent_dir(parent)?;

        let lock_path = registry_lock_path(&resolved);
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let payload = format!("{}:{seq}:{nanos:x}\n", std::process::id());
        let deadline = Instant::now() + REGISTRY_LOCK_TIMEOUT;

        loop {
            if let Some(meta) = check_not_symlink(&lock_path, "devices lock")? {
                if !meta.is_file() {
                    return Err(CliError::bad_request(
                        "unsafe_path",
                        format!(
                            "devices lock is not a regular file: {}",
                            lock_path.display()
                        ),
                    ));
                }
            }

            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }

            match opts.open(&lock_path) {
                Ok(mut file) => {
                    if let Err(err) = file
                        .write_all(payload.as_bytes())
                        .and_then(|()| file.flush())
                    {
                        drop(file);
                        let _ = fs::remove_file(&lock_path);
                        return Err(CliError::runtime(
                            "io_error",
                            format!("failed to write devices lock: {err}"),
                        ));
                    }
                    return Ok(Self {
                        path: lock_path,
                        payload,
                    });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if try_reclaim_stale_registry_lock(&lock_path) {
                        continue;
                    }
                    if Instant::now() >= deadline {
                        return Err(CliError::runtime(
                            "busy",
                            format!(
                                "devices registry lock {} is busy; retry shortly",
                                lock_path.display()
                            ),
                        ));
                    }
                    thread::sleep(REGISTRY_LOCK_RETRY_DELAY);
                }
                Err(err) => {
                    return Err(CliError::runtime(
                        "io_error",
                        format!("failed to acquire devices lock: {err}"),
                    ));
                }
            }
        }
    }
}

impl Drop for DeviceRegistryLock {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.path).is_ok_and(|m| m.is_file())
            && fs::read_to_string(&self.path).is_ok_and(|raw| raw == self.payload)
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn try_reclaim_stale_registry_lock(lock_path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(lock_path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let Ok(modified) = meta.modified() else {
        return false;
    };
    let Ok(age) = SystemTime::now().duration_since(modified) else {
        return false;
    };
    if age < STALE_REGISTRY_LOCK_GRACE {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        let Ok(raw) = fs::read_to_string(lock_path) else {
            return false;
        };
        let Some(pid_str) = raw.trim().split(':').next() else {
            return false;
        };
        let Ok(holder_pid) = pid_str.parse::<u32>() else {
            return false;
        };
        if holder_pid == 0 || holder_pid == std::process::id() {
            return false;
        }
        let proc_root = Path::new("/proc");
        if !proc_root.is_dir() || proc_root.join(holder_pid.to_string()).exists() {
            return false;
        }
    }
    fs::remove_file(lock_path).is_ok()
}

/// Runs `mutate` on the device registry at `path` while holding an exclusive sibling
/// `.lock` file. Persists the updated registry atomically only when `mutate` reports `changed`.
///
/// # Errors
///
/// Returns [`CliError`] if locking, loading, mutating, or saving fails.
pub fn update_device_registry<T, F>(path: &Path, mutate: F) -> Result<T, CliError>
where
    F: FnOnce(&mut DeviceRegistry) -> Result<(T, bool), CliError>,
{
    let _lock = DeviceRegistryLock::acquire(path)?;
    let mut registry = load_device_registry(path)?;
    let (result, changed) = mutate(&mut registry)?;
    if changed {
        save_device_registry(path, &registry)?;
    }
    Ok(result)
}

/// Runs `mutate` on the default device registry while holding its exclusive lockfile.
///
/// # Errors
///
/// Returns [`CliError`] if locking, loading, mutating, or saving fails.
pub fn update_default_device_registry<T, F>(mutate: F) -> Result<T, CliError>
where
    F: FnOnce(&mut DeviceRegistry) -> Result<(T, bool), CliError>,
{
    update_device_registry(&default_devices_file(), mutate)
}

/// Marks `udid` as having Wi-Fi lockdown enabled in the default registry (best-effort).
pub fn record_wifi_enabled_best_effort(udid: &str) {
    let _ = update_default_device_registry(|registry| {
        let changed = registry.mark_wifi_enabled(udid);
        Ok(((), changed))
    });
}
