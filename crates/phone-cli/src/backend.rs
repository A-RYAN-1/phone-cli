//! Unified local device routing across Android (`adb`), native iOS, and iOS WDA.
//!
//! Uses [`InteractEngine`] from `lusor-drivers` for generational `{ ref, seq }` snapshot refs,
//! cross-turn continuity verification, and `StaleRefError` recovery.

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use lusor_drivers::adb::{
    android_keycode_for_name, android_keycode_for_press_key, validate_open_url, validate_text,
    AdbClient, AdbConnection, AdbDevice, AdbError,
};
use lusor_drivers::interact::{
    FillDispatch, Frame, InteractBackend, InteractElement, InteractEngine, InteractError, Point,
    RawScreen, SnapshotScreen, Target,
};
use lusor_drivers::uiautomator::ScreenSize;
use lusor_drivers::wda::{format_rect, WdaStatus};
use lusor_format::{app_id_for, Platform, PressKey};
use lusor_ios_native::same_udid;
use serde::Serialize;
use serde_json::{json, Value};

use crate::cli::{
    Direction, GlobalOptions, OutputFormat, SnapshotScreenshotSpec, SwipeSpec, TapSpec, TypeSpec,
};
use crate::cloud;
use crate::device_aliases::{
    load_default_device_registry_best_effort, record_wifi_enabled_best_effort,
    resolve_device_query, update_default_device_registry, write_private_file_atomic,
    write_private_file_auto_named, DeviceLookup, DeviceRegistry, ResolvableDevice,
};
use crate::ios_native::{
    probe_wda_ready, resolve_ios_app_target, resolve_wda_url, IosDeviceInfo, IosNativeBackend,
    NativeIosDriver, WdaIosAdapter,
};
use crate::live::{execute_live_action_on_engine, LiveAction, LiveActionOutcome, LiveDevice};
use crate::output::{
    encode_base64, format_snapshot_compact, format_snapshot_markdown, snapshot_to_json, CliError,
    CommandOutput,
};
use crate::record::RecordDevice;
use crate::session::{
    default_session_key, default_sessions_dir, load_session_optional, save_session,
    PersistedSession, SessionLockGuard,
};
use crate::wda::{
    list_active_managed_wda, list_booted_simulators, verify_managed_wda_ready,
    verify_wda_status_matches_target, ManagedWdaState, SimulatorDevice,
};

const DEFAULT_ANDROID_SCREEN: ScreenSize = ScreenSize {
    width: 1080,
    height: 2400,
};
const DEFAULT_IOS_SCREEN: ScreenSize = ScreenSize {
    width: 390,
    height: 844,
};
const DEFAULT_SCROLL_DURATION_MS: u32 = 350;

/// Unified local or cloud device record rendered by `phone devices`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnifiedDevice {
    /// Device serial, UDID, WDA endpoint URL, or cloud device ID.
    pub id: String,
    /// Platform (`android` or `ios`).
    pub platform: &'static str,
    /// Connection or readiness state (`ready`, `device`, `offline`, `unauthorized`, ...).
    pub state: String,
    /// Transport (`wifi`, `usb`, `emulator`, `tailscale`, `tunnel`, `simulator`, `wda`, ...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    /// Real device display name (for example `Alex's iPhone` or `Pixel_9`) when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// User-assigned custom alias from `~/.phone-cli/devices.json`, if set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    /// Model or device name fallback if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// iOS version string when known (for example `27.2.1` or `26.6.2`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ios_version: Option<String>,
    /// Driver (`adb`, `native`, `wda`, or `cloud`).
    pub driver: String,
    /// Whether this device is immediately ready to accept commands.
    pub ready: bool,
    /// Recovery hint for unauthorized, offline, unpaired, or pre-iOS 27 devices.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery_hint: Option<String>,
}

impl UnifiedDevice {
    /// Converts an [`AdbDevice`] into a [`UnifiedDevice`].
    #[must_use]
    pub fn from_adb(dev: AdbDevice) -> Self {
        let ready = dev.state.is_authorized();
        let hint = dev.state.recovery_hint().map(ToString::to_string);
        let transport = match dev.connection {
            AdbConnection::Emulator => "emulator",
            AdbConnection::Wifi => "wifi",
            AdbConnection::Usb => "usb",
        };
        let display = dev.model.or(dev.device);
        Self {
            id: dev.serial,
            platform: "android",
            state: dev.state.as_str().to_string(),
            transport: Some(transport.to_string()),
            name: display.clone(),
            alias: None,
            model: display,
            ios_version: None,
            driver: "adb".to_string(),
            ready,
            recovery_hint: hint,
        }
    }

    /// Converts an [`IosDeviceInfo`] into a [`UnifiedDevice`].
    #[must_use]
    pub fn from_ios(dev: IosDeviceInfo) -> Self {
        let ready = dev.ready.unwrap_or_else(|| {
            !ios_version_is_pre_27(dev.ios_version.as_deref())
                && !matches!(
                    dev.state.as_str(),
                    "unpaired" | "developer_mode_off" | "booted" | "offline"
                )
        });
        let name = dev.name.clone().or_else(|| dev.model.clone());
        let model = dev.model.or(dev.name);
        Self {
            id: dev.id,
            platform: "ios",
            state: dev.state,
            transport: dev.transport,
            name,
            alias: None,
            model,
            ios_version: dev.ios_version,
            driver: dev.driver,
            ready,
            recovery_hint: dev.recovery_hint,
        }
    }

    /// Formats a human-readable label combining custom alias, real name, and ID.
    #[must_use]
    pub fn friendly_label(&self) -> String {
        let base_name = self
            .name
            .as_deref()
            .or(self.model.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let alias = self
            .alias
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match (alias, base_name) {
            (Some(a), Some(n)) if a.eq_ignore_ascii_case(n) => format!("{a} ({})", self.id),
            (Some(a), Some(n)) => format!("{a} [{n}] ({})", self.id),
            (Some(a), None) => format!("{a} ({})", self.id),
            (None, Some(n)) => format!("{n} ({})", self.id),
            (None, None) => self.id.clone(),
        }
    }

    /// Converts this record into a [`ResolvableDevice`] for `-d <name-or-alias>` matching.
    #[must_use]
    pub fn to_resolvable(&self) -> ResolvableDevice {
        ResolvableDevice {
            id: self.id.clone(),
            name: self.name.clone(),
            model: self.model.clone(),
            is_ios: self.platform == "ios",
        }
    }
}

/// Attaches persisted custom aliases from `registry` onto each [`UnifiedDevice`].
pub fn attach_device_aliases(devices: &mut [UnifiedDevice], registry: &DeviceRegistry) {
    for dev in devices {
        dev.alias = registry.alias_for(&dev.id).map(ToString::to_string);
    }
}

/// Computes `(start, end)` swipe points for a cardinal [`Direction`] on `screen`.
///
/// A `swipe up` moves a finger from lower Y toward upper Y.
#[must_use]
pub fn swipe_points_for_direction(
    direction: Direction,
    screen: ScreenSize,
    amount: f64,
) -> (Point, Point) {
    let frac = amount.clamp(0.05, 0.95);
    let w = f64::from(screen.width.max(10));
    let h = f64::from(screen.height.max(10));
    let cx = w * 0.5;
    let cy = h * 0.5;
    let dx = (w * frac * 0.5).clamp(2.0, w * 0.45);
    let dy = (h * frac * 0.5).clamp(2.0, h * 0.45);

    let (x1, y1, x2, y2) = match direction {
        Direction::Up => (cx, cy + dy, cx, cy - dy),
        Direction::Down => (cx, cy - dy, cx, cy + dy),
        Direction::Left => (cx + dx, cy, cx - dx, cy),
        Direction::Right => (cx - dx, cy, cx + dx, cy),
    };

    #[allow(clippy::cast_possible_truncation)]
    (
        Point {
            x: x1.round() as i32,
            y: y1.round() as i32,
        },
        Point {
            x: x2.round() as i32,
            y: y2.round() as i32,
        },
    )
}

/// Computes `(start, end)` finger swipe points for scrolling content in `direction`.
///
/// Scrolling `down` reveals lower content by swiping the finger upward; scrolling `right`
/// reveals content to the right by swiping the finger leftward.
#[must_use]
pub fn scroll_points_for_direction(
    direction: Direction,
    screen: ScreenSize,
    amount: f64,
) -> (Point, Point) {
    let finger_dir = match direction {
        Direction::Down => Direction::Up,
        Direction::Up => Direction::Down,
        Direction::Right => Direction::Left,
        Direction::Left => Direction::Right,
    };
    swipe_points_for_direction(finger_dir, screen, amount)
}

/// Returns `true` when `target` looks like a URL with a scheme (`https://`, `mailto:`, `tel:`, ...).
#[must_use]
pub fn is_url_target(target: &str) -> bool {
    let trimmed = target.trim();
    if let Some((scheme, rest)) = trimmed.split_once(':') {
        if rest.is_empty() || scheme.is_empty() {
            return false;
        }
        let valid_scheme = scheme.bytes().enumerate().all(|(i, b)| {
            if i == 0 {
                b.is_ascii_alphabetic()
            } else {
                b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')
            }
        });
        return valid_scheme
            && (rest.starts_with("//") || matches!(scheme, "mailto" | "tel" | "sms" | "geo"));
    }
    false
}

/// Resolves a friendly app name (like `settings` or `chrome`) to a platform app ID when known.
#[must_use]
pub fn resolve_app_target(target: &str, platform: Platform) -> String {
    let trimmed = target.trim();
    if is_url_target(trimmed) {
        return trimmed.to_string();
    }
    if platform == Platform::Ios {
        return resolve_ios_app_target(trimmed);
    }
    if let Some(mapped) = app_id_for(trimmed, platform) {
        return mapped.to_string();
    }
    trimmed.to_string()
}

/// Android local backend wrapping `lusor_drivers::AdbClient`.
pub(crate) struct LocalAdbBackend {
    client: AdbClient,
}

impl LocalAdbBackend {
    fn screenshot(&self) -> Result<Vec<u8>, CliError> {
        let serial = self.client.serial().ok_or_else(|| {
            CliError::runtime("screenshot_error", "missing Android device serial")
        })?;
        adb_screencap(serial)
    }
}

impl InteractBackend for LocalAdbBackend {
    fn platform(&self) -> Platform {
        Platform::Android
    }

    fn read_screen(&mut self) -> Result<RawScreen, String> {
        let capture = self.client.capture_ui().map_err(|e| e.to_string())?;
        let elements = capture
            .nodes
            .iter()
            .map(InteractElement::from_structured_node)
            .collect();
        Ok(RawScreen {
            size: capture.screen,
            app: capture.package_name,
            elements,
            formatted: Some(capture.formatted.elements),
        })
    }

    fn tap(&mut self, point: Point) -> Result<(), String> {
        self.client.tap(point.x, point.y).map_err(|e| e.to_string())
    }

    fn type_text(&mut self, text: &str, clear: bool) -> Result<(), String> {
        validate_text(text).map_err(|e| e.to_string())?;
        if clear {
            self.client.clear_focused().map_err(|e| e.to_string())?;
        }
        self.client.text(text).map_err(|e| e.to_string())
    }

    fn set_value(&mut self, _frame: Frame, _value: &str) -> Result<(), String> {
        Err("set_value is not supported on Android".to_string())
    }

    fn swipe(&mut self, start: Point, end: Point, duration_ms: u32) -> Result<(), String> {
        self.client
            .swipe(start.x, start.y, end.x, end.y, duration_ms)
            .map_err(|e| e.to_string())
    }

    fn key(&mut self, key: Option<&str>, key_code: Option<u32>) -> Result<(), String> {
        let code = if let Some(kc) = key_code {
            kc
        } else if let Some(name) = key {
            android_keycode_for_cli_key(name)?
        } else {
            return Err("key requires a key name or keyCode".to_string());
        };
        self.client.keyevent(code).map_err(|e| e.to_string())
    }

    fn back(&mut self) -> Result<(), String> {
        self.client.keyevent(4).map_err(|e| e.to_string())
    }

    fn home(&mut self) -> Result<(), String> {
        self.client.keyevent(3).map_err(|e| e.to_string())
    }

    fn recent(&mut self) -> Result<(), String> {
        self.client.keyevent(187).map_err(|e| e.to_string())
    }

    fn open_app(&mut self, app: &str, activity: Option<&str>) -> Result<(), String> {
        if is_url_target(app) {
            return adb_open_url(self.client.serial(), app);
        }
        self.client
            .am_start(app, activity)
            .map_err(|e| e.to_string())
    }
}

/// Maps CLI press key names (`volume-up`, `power`, `enter`, ...) to Android keycodes.
fn android_keycode_for_cli_key(name: &str) -> Result<u32, String> {
    match name.to_ascii_lowercase().as_str() {
        "home" => Ok(3),
        "back" => Ok(4),
        "recent" | "app_switcher" => Ok(187),
        "volume-up" | "volume_up" => Ok(24),
        "volume-down" | "volume_down" => Ok(25),
        "power" | "lock" => Ok(26),
        "enter" => Ok(android_keycode_for_press_key(PressKey::Enter)),
        "backspace" => Ok(android_keycode_for_press_key(PressKey::Backspace)),
        "tab" => Ok(android_keycode_for_press_key(PressKey::Tab)),
        "escape" => Ok(android_keycode_for_press_key(PressKey::Escape)),
        "search" => Ok(android_keycode_for_press_key(PressKey::Search)),
        "up" | "arrow-up" | "arrow_up" => Ok(android_keycode_for_press_key(PressKey::ArrowUp)),
        "down" | "arrow-down" | "arrow_down" => {
            Ok(android_keycode_for_press_key(PressKey::ArrowDown))
        }
        "left" | "arrow-left" | "arrow_left" => {
            Ok(android_keycode_for_press_key(PressKey::ArrowLeft))
        }
        "right" | "arrow-right" | "arrow_right" => {
            Ok(android_keycode_for_press_key(PressKey::ArrowRight))
        }
        _ => {
            if let Ok(pk) = name.parse::<PressKey>() {
                Ok(android_keycode_for_press_key(pk))
            } else {
                android_keycode_for_name(name)
                    .ok_or_else(|| format!("unknown Android key \"{name}\""))
            }
        }
    }
}

/// Adapter bridging any [`IosNativeBackend`] into `lusor_drivers::InteractBackend`.
pub(crate) struct LocalIosBackend {
    device: Option<String>,
    driver_name: &'static str,
    inner: Box<dyn IosNativeBackend>,
    wda_client: Option<lusor_drivers::wda::WdaClient>,
}

impl LocalIosBackend {
    fn screenshot(&mut self) -> Result<Vec<u8>, CliError> {
        self.inner
            .screenshot(self.device.as_deref())
            .map_err(|e| CliError::runtime("screenshot_error", e))
    }
}

impl InteractBackend for LocalIosBackend {
    fn platform(&self) -> Platform {
        Platform::Ios
    }

    fn read_screen(&mut self) -> Result<RawScreen, String> {
        self.inner.snapshot(self.device.as_deref())
    }

    fn tap(&mut self, point: Point) -> Result<(), String> {
        self.inner.tap(self.device.as_deref(), point)
    }

    fn type_text(&mut self, text: &str, clear: bool) -> Result<(), String> {
        validate_text(text).map_err(|e| e.to_string())?;
        self.inner.type_text(self.device.as_deref(), text, clear)
    }

    fn set_value(&mut self, frame: Frame, value: &str) -> Result<(), String> {
        if let Some(client) = &self.wda_client {
            let rect = format_rect(frame[0], frame[1], frame[2], frame[3]);
            return client
                .set_value(&rect, value)
                .map(|_| ())
                .map_err(|e| e.to_string());
        }
        Err("set_value is not supported by this iOS driver".to_string())
    }

    fn swipe(&mut self, start: Point, end: Point, duration_ms: u32) -> Result<(), String> {
        self.inner
            .swipe(self.device.as_deref(), start, end, duration_ms)
    }

    fn key(&mut self, key: Option<&str>, key_code: Option<u32>) -> Result<(), String> {
        if key_code.is_some() {
            return Err("numeric keyCode is not supported on iOS".to_string());
        }
        let name = key.ok_or_else(|| "key requires a key name on iOS".to_string())?;
        self.inner.press_key(self.device.as_deref(), name)
    }

    fn back(&mut self) -> Result<(), String> {
        self.inner.press_key(self.device.as_deref(), "back")
    }

    fn home(&mut self) -> Result<(), String> {
        self.inner.press_key(self.device.as_deref(), "home")
    }

    fn recent(&mut self) -> Result<(), String> {
        self.inner.press_key(self.device.as_deref(), "recent")
    }

    fn open_app(&mut self, app: &str, activity: Option<&str>) -> Result<(), String> {
        if activity.is_some() {
            return Err("activity is not supported on iOS".to_string());
        }
        self.inner.open_app(self.device.as_deref(), app)
    }
}

enum ResolvedLocalTarget {
    Android {
        serial: String,
    },
    IosNative {
        device_id: String,
        driver: NativeIosDriver,
    },
    IosWda {
        device_id: String,
        adapter: WdaIosAdapter,
    },
}

impl ResolvedLocalTarget {
    const fn platform(&self) -> Platform {
        match self {
            Self::Android { .. } => Platform::Android,
            Self::IosNative { .. } | Self::IosWda { .. } => Platform::Ios,
        }
    }

    fn device_id(&self) -> &str {
        match self {
            Self::Android { serial } => serial,
            Self::IosNative { device_id, .. } | Self::IosWda { device_id, .. } => device_id,
        }
    }
}

#[derive(Debug)]
pub(crate) struct ReadyWdaEndpoint {
    pub(crate) url: String,
    pub(crate) id: String,
    pub(crate) status: WdaStatus,
    pub(crate) managed: bool,
    pub(crate) managed_mode: Option<String>,
}

fn ios_version_is_pre_27(version: Option<&str>) -> bool {
    version
        .and_then(|v| v.split('.').next())
        .and_then(|m| m.parse::<u32>().ok())
        .is_some_and(|major| major > 0 && major < 27)
}

pub(crate) fn resolve_discovered_wda_endpoint(
    url: &str,
    status: WdaStatus,
    managed_state: Option<&ManagedWdaState>,
    managed_verified: bool,
    allow_unmanaged_fallback: bool,
) -> Option<ReadyWdaEndpoint> {
    if let Some(st) = managed_state {
        let status_matches = verify_wda_status_matches_target(
            &status,
            &st.udid,
            st.mode == "simulator",
            st.runner_instance_id.as_deref(),
            st.team.as_ref().and(st.bundle_id.as_deref()),
        )
        .is_ok();
        if managed_verified && status_matches {
            // INVARIANT: never prefer stale state UDID over a live responder's reported UDID.
            let id = status.udid.clone().unwrap_or_else(|| st.udid.clone());
            return Some(ReadyWdaEndpoint {
                url: url.to_string(),
                id,
                status,
                managed: true,
                managed_mode: Some(st.mode.clone()),
            });
        }
        if !allow_unmanaged_fallback {
            return None;
        }
        let id = status.udid.clone().unwrap_or_else(|| url.to_string());
        return Some(ReadyWdaEndpoint {
            url: url.to_string(),
            id,
            status,
            managed: false,
            managed_mode: None,
        });
    }

    let id = status.udid.clone().unwrap_or_else(|| url.to_string());
    Some(ReadyWdaEndpoint {
        url: url.to_string(),
        id,
        status,
        managed: false,
        managed_mode: None,
    })
}

fn discover_ready_wda_endpoints(probe_default_url: bool) -> Vec<ReadyWdaEndpoint> {
    let default_url = probe_default_url
        .then(|| resolve_wda_url(None).ok())
        .flatten();
    let managed = list_active_managed_wda();
    let mut candidates: Vec<(String, Option<ManagedWdaState>, bool)> = Vec::new();
    for st in managed {
        if !candidates.iter().any(|(u, _, _)| u == &st.wda_url) {
            let is_default = default_url.as_deref() == Some(st.wda_url.as_str());
            candidates.push((st.wda_url.clone(), Some(st), is_default));
        }
    }
    if let Some(def_url) = default_url {
        if !candidates.iter().any(|(u, _, _)| u == &def_url) {
            candidates.push((def_url, None, true));
        }
    }

    let mut ready = Vec::new();
    for (url, managed_state, is_default) in candidates {
        if let Some(status) = probe_wda_ready(&url) {
            let managed_verified = managed_state
                .as_ref()
                .is_some_and(|st| verify_managed_wda_ready(st, &status).is_ok());
            if let Some(ep) = resolve_discovered_wda_endpoint(
                &url,
                status,
                managed_state.as_ref(),
                managed_verified,
                is_default,
            ) {
                ready.push(ep);
            }
        }
    }
    ready
}

/// Merges booted iOS Simulators into a `phone devices` list without duplicating live WDA entries.
pub fn merge_simulator_devices(devices: &mut Vec<UnifiedDevice>, simulators: &[SimulatorDevice]) {
    for sim in simulators {
        let sim_ios_version = sim
            .runtime
            .strip_prefix("iOS ")
            .unwrap_or(&sim.runtime)
            .trim()
            .to_string();
        if let Some(existing) = devices
            .iter_mut()
            .find(|d| d.platform == "ios" && same_udid(&d.id, &sim.udid))
        {
            existing.transport = Some("simulator".to_string());
            if existing.name.is_none() {
                existing.name = Some(sim.name.clone());
            }
            if existing.model.is_none() {
                existing.model = Some(sim.name.clone());
            }
            if existing.ios_version.is_none() && !sim_ios_version.is_empty() {
                existing.ios_version = Some(sim_ios_version);
            }
            continue;
        }
        devices.push(UnifiedDevice {
            id: sim.udid.clone(),
            platform: "ios",
            state: "booted".to_string(),
            transport: Some("simulator".to_string()),
            name: Some(sim.name.clone()),
            alias: None,
            model: Some(sim.name.clone()),
            ios_version: (!sim_ios_version.is_empty()).then_some(sim_ios_version),
            driver: "wda".to_string(),
            ready: false,
            recovery_hint: Some(
                "Run `phone wda start --simulator` to start WebDriverAgent for this simulator."
                    .to_string(),
            ),
        });
    }
}

fn discover_local_devices(
    platform_filter: Option<Platform>,
    explicit_wda: Option<&str>,
    detailed_ios: bool,
) -> Result<Vec<UnifiedDevice>, CliError> {
    let mut devices: Vec<UnifiedDevice> = Vec::new();

    if platform_filter != Some(Platform::Ios) && explicit_wda.is_none() {
        if let Ok(adb_list) = AdbClient::global().list_devices() {
            devices.extend(adb_list.into_iter().map(UnifiedDevice::from_adb));
        }
    }

    if platform_filter != Some(Platform::Android) {
        if let Some(raw_wda) = explicit_wda {
            let normalized = resolve_wda_url(Some(raw_wda))
                .map_err(|e| CliError::bad_request("bad_request", e))?;
            if let Ok(adapter) = WdaIosAdapter::new(&normalized) {
                if let Ok(list) = adapter.list_devices() {
                    devices.extend(list.into_iter().map(UnifiedDevice::from_ios));
                }
            }
        } else {
            if let Ok(driver) = NativeIosDriver::discover() {
                let list_res = if detailed_ios {
                    driver.list_devices()
                } else {
                    driver.list_devices_fast()
                };
                if let Ok(list) = list_res {
                    devices.extend(list.into_iter().map(UnifiedDevice::from_ios));
                }
            }
            for endpoint in discover_ready_wda_endpoints(true) {
                if let Some(existing) = devices
                    .iter_mut()
                    .find(|d| d.platform == "ios" && same_udid(&d.id, &endpoint.id))
                {
                    if endpoint.managed
                        || ios_version_is_pre_27(endpoint.status.ios_version.as_deref())
                    {
                        existing.driver = "wda".to_string();
                        existing.state = "ready".to_string();
                        existing.ready = true;
                        existing.recovery_hint = None;
                        if endpoint.managed_mode.as_deref() == Some("simulator") {
                            existing.transport = Some("simulator".to_string());
                        }
                        if existing.name.is_none() {
                            existing.name.clone_from(&endpoint.status.model);
                        }
                        if existing.model.is_none() {
                            existing.model = endpoint.status.model;
                        }
                        if existing.ios_version.is_none() {
                            existing.ios_version = endpoint.status.ios_version;
                        }
                    }
                } else {
                    let transport = if endpoint.managed_mode.as_deref() == Some("simulator") {
                        "simulator".to_string()
                    } else {
                        "wda".to_string()
                    };
                    devices.push(UnifiedDevice {
                        id: endpoint.id,
                        platform: "ios",
                        state: "ready".to_string(),
                        transport: Some(transport),
                        name: endpoint.status.model.clone(),
                        alias: None,
                        model: endpoint.status.model,
                        ios_version: endpoint.status.ios_version,
                        driver: "wda".to_string(),
                        ready: true,
                        recovery_hint: None,
                    });
                }
            }
            merge_simulator_devices(&mut devices, &list_booted_simulators());
        }
    }

    let registry = load_default_device_registry_best_effort();
    attach_device_aliases(&mut devices, &registry);
    Ok(devices)
}

/// Lists all local Android (`adb`) and iOS (`native` / `wda` / booted simulators) devices.
///
/// # Errors
///
/// Returns [`CliError`] if `--wda-url` is invalid.
pub fn run_local_devices(global: &GlobalOptions) -> Result<CommandOutput, CliError> {
    let devices = discover_local_devices(global.platform, global.wda_url.as_deref(), true)?;
    let text = format_devices_compact(&devices);
    Ok(CommandOutput::ok(
        text,
        json!({
            "mode": "local",
            "devices": devices
        }),
    ))
}

/// Assigns or clears a custom device alias in `~/.phone-cli/devices.json`.
///
/// # Errors
///
/// Returns [`CliError`] on invalid alias, duplicate alias conflict, ambiguous display name,
/// or filesystem error.
pub fn run_devices_rename(
    global: &GlobalOptions,
    target: &str,
    new_alias: Option<&str>,
) -> Result<CommandOutput, CliError> {
    let visible = if global.cloud {
        let cfg = cloud::resolve_cloud_config()?;
        cloud::fetch_cloud_devices(&cfg)?
    } else {
        discover_local_devices(global.platform, global.wda_url.as_deref(), true)?
    };
    let resolvable: Vec<ResolvableDevice> =
        visible.iter().map(UnifiedDevice::to_resolvable).collect();

    if let Some(raw_alias) = new_alias {
        let (canonical_id, alias) = update_default_device_registry(|registry| {
            let canonical_id = match resolve_device_query(target, &resolvable, registry)? {
                DeviceLookup::MatchedLive(id) | DeviceLookup::MatchedStoredAlias { id, .. } => id,
                DeviceLookup::NotFound => target.trim().to_string(),
            };
            let alias = registry.set_alias(&canonical_id, raw_alias)?;
            Ok(((canonical_id, alias), true))
        })?;
        let text = format!("ok: renamed {canonical_id} to \"{alias}\"");
        return Ok(CommandOutput::ok(
            text,
            json!({
                "action": "rename",
                "id": canonical_id,
                "alias": alias,
            }),
        ));
    }

    let (canonical_id, cleared) = update_default_device_registry(|registry| {
        let canonical_id = match resolve_device_query(target, &resolvable, registry)? {
            DeviceLookup::MatchedLive(id) | DeviceLookup::MatchedStoredAlias { id, .. } => id,
            DeviceLookup::NotFound => target.trim().to_string(),
        };
        let cleared = registry.clear_alias(&canonical_id);
        let changed = cleared.is_some();
        Ok(((canonical_id, cleared), changed))
    })?;
    let resolved_id = cleared
        .as_ref()
        .map_or(canonical_id.as_str(), |prev| prev.id.as_str());
    let prev_alias = cleared.as_ref().and_then(|prev| prev.alias.clone());
    let text = if let Some(prev) = &prev_alias {
        format!("ok: cleared alias \"{prev}\" for {resolved_id}")
    } else {
        format!("ok: no alias was set for {resolved_id}")
    };
    Ok(CommandOutput::ok(
        text,
        json!({
            "action": "unname",
            "id": resolved_id,
            "cleared": cleared.is_some(),
            "previousAlias": prev_alias,
        }),
    ))
}

/// Enables iPhone wireless lockdown connections (`EnableWifiConnections = true`) over USB so
/// unplugging USB keeps the iPhone reachable over Wi-Fi without Finder or Xcode.
///
/// # Errors
///
/// Returns [`CliError`] if `--cloud` is passed, no matching USB iPhone is attached,
/// multiple USB iPhones require disambiguation, or lockdown fails.
pub fn run_devices_wifi(
    global: &GlobalOptions,
    target: Option<&str>,
) -> Result<CommandOutput, CliError> {
    if global.cloud {
        return Err(CliError::bad_request(
            "bad_request",
            "`phone devices wifi` is only for local USB-attached iPhones (omit --cloud)",
        ));
    }

    let driver = NativeIosDriver::discover().map_err(|e| CliError::runtime("ios_driver", e))?;
    let ios_infos = driver.list_devices().unwrap_or_default();
    let registry = load_default_device_registry_best_effort();
    let mut ios_devices: Vec<UnifiedDevice> =
        ios_infos.into_iter().map(UnifiedDevice::from_ios).collect();
    attach_device_aliases(&mut ios_devices, &registry);

    let want = target.or(global.device.as_deref());
    let udid = if let Some(query) = want {
        let resolvable: Vec<ResolvableDevice> = ios_devices
            .iter()
            .map(UnifiedDevice::to_resolvable)
            .collect();
        match resolve_device_query(query, &resolvable, &registry)? {
            DeviceLookup::MatchedLive(id) | DeviceLookup::MatchedStoredAlias { id, .. } => id,
            DeviceLookup::NotFound => query.trim().to_string(),
        }
    } else {
        let usb_only: Vec<&UnifiedDevice> = ios_devices
            .iter()
            .filter(|d| d.transport.as_deref() == Some("usb"))
            .collect();
        match usb_only.len() {
            0 => {
                if !ios_devices.is_empty() {
                    return Err(CliError::runtime(
                        "usb_required",
                        "no USB-attached iPhone found (only Wi-Fi iPhone(s) visible); connect your iPhone over USB once to enable wireless lockdown",
                    ));
                }
                return Err(CliError::runtime(
                    "no_device",
                    "no USB-attached iPhone found; connect your iPhone over USB and retry `phone devices wifi`",
                ));
            }
            1 => usb_only[0].id.clone(),
            n => {
                let labels: Vec<String> = usb_only.iter().map(|d| d.friendly_label()).collect();
                return Err(CliError::bad_request(
                    "device_required",
                    format!(
                        "{n} USB iPhones connected ({}); pass `phone devices wifi <id-or-name>`",
                        labels.join(", ")
                    ),
                ));
            }
        }
    };

    let report = driver.enable_wifi(&udid).map_err(|(code, message)| {
        if code == "bad_request" {
            CliError::bad_request(code, message)
        } else {
            let cli_err = CliError::runtime(code, message);
            if code == "untrusted" {
                cli_err.with_hint(
                    "Unlock the iPhone, tap Trust on the device prompt, and retry `phone devices wifi`.",
                )
            } else {
                cli_err
            }
        }
    })?;
    if report.wifi_connections {
        record_wifi_enabled_best_effort(&report.udid);
    }

    let matched_dev = ios_devices.iter().find(|d| same_udid(&d.id, &report.udid));
    let label = matched_dev.map_or_else(|| report.udid.clone(), UnifiedDevice::friendly_label);
    let mut text = if report.already_enabled {
        format!("ok: Wi-Fi connections already enabled on {label}")
    } else {
        format!(
            "ok: enabled Wi-Fi connections on {label}; unplugging USB will keep this iPhone reachable over Wi-Fi"
        )
    };
    if let Some(warn) = &report.warning {
        let _ = write!(text, "\nwarning: {warn}");
    }

    Ok(CommandOutput::ok(
        text,
        json!({
            "action": "wifi",
            "udid": report.udid,
            "name": matched_dev.and_then(|d| d.name.clone()),
            "alias": matched_dev.and_then(|d| d.alias.clone()),
            "wifiConnections": report.wifi_connections,
            "wifiDebugging": report.wifi_debugging,
            "alreadyEnabled": report.already_enabled,
            "warning": report.warning,
        }),
    ))
}

/// Formats a list of devices into compact plain-text lines showing real names,
/// iOS versions, and custom aliases.
#[must_use]
pub fn format_devices_compact(devices: &[UnifiedDevice]) -> String {
    if devices.is_empty() {
        return "no devices found".to_string();
    }
    let mut out = String::new();
    for (idx, dev) in devices.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let transport = dev.transport.as_deref().unwrap_or("-");
        let base_name = dev
            .name
            .as_deref()
            .or(dev.model.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let alias = dev
            .alias
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut label = match (alias, base_name) {
            (Some(a), Some(n)) if a.eq_ignore_ascii_case(n) => a.to_string(),
            (Some(a), Some(n)) => format!("{a} [{n}]"),
            (Some(a), None) => a.to_string(),
            (None, Some(n)) => n.to_string(),
            (None, None) => "-".to_string(),
        };
        if let Some(ver) = dev
            .ios_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if label == "-" {
                label = format!("iOS {ver}");
            } else {
                let _ = write!(label, " (iOS {ver})");
            }
        }
        let _ = write!(
            out,
            "{}  {}  {}  {}  {}  ({})",
            dev.platform, dev.id, dev.state, transport, label, dev.driver
        );
    }
    out
}

/// Smart default selection when no `--device` flag is passed.
///
/// Separates ready devices from non-ready devices (such as pre-iOS 27 iPhones without WDA,
/// unauthorized Androids, or unstarted Simulators):
/// - Exactly 1 ready device -> auto-select it.
/// - 2+ ready devices -> return exit-2 `device_required` listing friendly names/aliases and IDs.
/// - 0 ready devices and 1+ non-ready devices -> return actionable `device_unavailable` naming
///   the device(s) and next command.
/// - 0 total devices -> return `device_unavailable`.
///
/// # Errors
///
/// Returns [`CliError`] when zero or multiple ready devices are available.
pub fn select_default_local_device(devices: &[UnifiedDevice]) -> Result<&UnifiedDevice, CliError> {
    let ready: Vec<&UnifiedDevice> = devices.iter().filter(|d| d.ready).collect();
    let non_ready: Vec<&UnifiedDevice> = devices.iter().filter(|d| !d.ready).collect();

    match ready.len() {
        1 => Ok(ready[0]),
        n if n > 1 => {
            let labels: Vec<String> = ready
                .iter()
                .map(|d| format!("{} [{}]", d.friendly_label(), d.platform))
                .collect();
            Err(CliError::bad_request(
                "device_required",
                format!(
                    "{n} ready devices connected ({}); pass --device <id-or-name> or --platform <ios|android>",
                    labels.join(", ")
                ),
            ))
        }
        _ => {
            if non_ready.is_empty() {
                return Err(CliError::runtime(
                    "device_unavailable",
                    "no connected iPhone or Android device found; run `phone doctor` or pass --cloud",
                ));
            }
            if non_ready.len() == 1 {
                let dev = non_ready[0];
                let mut err = CliError::runtime(
                    "device_unavailable",
                    format!(
                        "{} device {} is not ready ({})",
                        dev.platform,
                        dev.friendly_label(),
                        dev.state
                    ),
                );
                if let Some(hint) = &dev.recovery_hint {
                    err = err.with_hint(hint.clone());
                }
                return Err(err);
            }
            let summary: Vec<String> = non_ready
                .iter()
                .map(|d| format!("{}: {}", d.friendly_label(), d.state))
                .collect();
            let mut hints: Vec<String> = Vec::new();
            for dev in &non_ready {
                if let Some(hint) = &dev.recovery_hint {
                    if !hints.contains(hint) {
                        hints.push(hint.clone());
                    }
                }
            }
            let mut err = CliError::runtime(
                "device_unavailable",
                format!(
                    "{} local devices detected, but none are ready ({})",
                    non_ready.len(),
                    summary.join("; ")
                ),
            );
            if !hints.is_empty() {
                err = err.with_hint(hints.join(" "));
            }
            Err(err)
        }
    }
}

/// Resolves a user-supplied `-d <id-or-name>` argument to a canonical local device ID
/// (using Priority 1 exact ID / `same_udid`, Priority 2 custom alias, Priority 3 display name),
/// avoiding extra iOS lockdown round-trips whenever an exact ID or custom alias matches.
///
/// # Errors
///
/// Returns exit-2 `ambiguous_device` if two or more local devices share the same display name.
pub fn resolve_local_device_id(
    explicit: &str,
    platform: Option<Platform>,
) -> Result<String, CliError> {
    let registry = load_default_device_registry_best_effort();
    let fast_devices = discover_local_devices(platform, None, false)?;
    let fast_resolvable: Vec<ResolvableDevice> = fast_devices
        .iter()
        .map(UnifiedDevice::to_resolvable)
        .collect();

    if let Some(found) = fast_resolvable
        .iter()
        .find(|d| d.id == explicit || (d.is_ios && same_udid(&d.id, explicit)))
    {
        return Ok(found.id.clone());
    }
    if let Some(entry) = registry.resolve_alias(explicit) {
        if let Some(found) = fast_resolvable
            .iter()
            .find(|d| d.id == entry.id || (d.is_ios && same_udid(&d.id, &entry.id)))
        {
            return Ok(found.id.clone());
        }
        return Ok(entry.id.clone());
    }

    let detailed = discover_local_devices(platform, None, true)?;
    let resolvable: Vec<ResolvableDevice> =
        detailed.iter().map(UnifiedDevice::to_resolvable).collect();
    match resolve_device_query(explicit, &resolvable, &registry)? {
        DeviceLookup::MatchedLive(id) | DeviceLookup::MatchedStoredAlias { id, .. } => Ok(id),
        DeviceLookup::NotFound => Ok(explicit.trim().to_string()),
    }
}

fn resolve_local_target(global: &GlobalOptions) -> Result<ResolvedLocalTarget, CliError> {
    if let Some(raw_wda) = &global.wda_url {
        let normalized =
            resolve_wda_url(Some(raw_wda)).map_err(|e| CliError::bad_request("bad_request", e))?;
        let adapter =
            WdaIosAdapter::new(&normalized).map_err(|e| CliError::bad_request("bad_request", e))?;
        let device_id = match global.device.as_deref() {
            Some(raw) => {
                let registry = load_default_device_registry_best_effort();
                registry
                    .resolve_alias(raw)
                    .map_or_else(|| raw.to_string(), |e| e.id.clone())
            }
            None => normalized,
        };
        return Ok(ResolvedLocalTarget::IosWda { device_id, adapter });
    }

    match global.platform {
        Some(Platform::Android) => resolve_android_target(global.device.as_deref()),
        Some(Platform::Ios) => resolve_ios_target(global.device.as_deref()),
        None => resolve_auto_target(global.device.as_deref()),
    }
}

fn resolve_android_target(explicit: Option<&str>) -> Result<ResolvedLocalTarget, CliError> {
    let devices = AdbClient::global()
        .list_devices()
        .map_err(|err| match err {
            AdbError::NotFound => CliError::runtime(
                "adb_not_found",
                "adb not found on PATH; install Android Platform Tools",
            ),
            other => CliError::runtime("device_unavailable", other.to_string()),
        })?;
    let registry = load_default_device_registry_best_effort();
    let mut unified: Vec<UnifiedDevice> = devices
        .iter()
        .cloned()
        .map(UnifiedDevice::from_adb)
        .collect();
    attach_device_aliases(&mut unified, &registry);

    if let Some(query) = explicit {
        let resolvable: Vec<ResolvableDevice> =
            unified.iter().map(UnifiedDevice::to_resolvable).collect();
        let serial = match resolve_device_query(query, &resolvable, &registry)? {
            DeviceLookup::MatchedLive(id) => id,
            DeviceLookup::MatchedStoredAlias { alias, id } => {
                return Err(CliError::bad_request(
                    "device_not_found",
                    format!(
                        "Android device \"{alias}\" ({id}) is not attached; run `phone devices`"
                    ),
                ));
            }
            DeviceLookup::NotFound => {
                return Err(CliError::bad_request(
                    "device_not_found",
                    format!("Android device \"{query}\" is not attached; run `phone devices`"),
                ));
            }
        };
        let Some(found) = devices.iter().find(|d| d.serial == serial) else {
            return Err(CliError::bad_request(
                "device_not_found",
                format!("Android device \"{serial}\" is not attached; run `phone devices`"),
            ));
        };
        if !found.state.is_authorized() {
            return Err(CliError::runtime(
                "device_unavailable",
                format!(
                    "Android device \"{serial}\" is {}; {}",
                    found.state.as_str(),
                    found
                        .state
                        .recovery_hint()
                        .unwrap_or("unlock and authorize debugging on the phone")
                ),
            ));
        }
        return Ok(ResolvedLocalTarget::Android { serial });
    }

    if unified.is_empty() {
        return Err(CliError::runtime(
            "device_unavailable",
            "no authorized Android device connected over Wi-Fi, USB, or Android Emulator",
        ));
    }
    let selected = select_default_local_device(&unified)?;
    Ok(ResolvedLocalTarget::Android {
        serial: selected.id.clone(),
    })
}

fn wda_target_from_endpoint(
    ep: &ReadyWdaEndpoint,
    override_id: Option<&str>,
) -> Result<ResolvedLocalTarget, CliError> {
    let adapter = WdaIosAdapter::new(&ep.url).map_err(|e| CliError::runtime("ios_driver", e))?;
    Ok(ResolvedLocalTarget::IosWda {
        device_id: override_id.map_or_else(|| ep.id.clone(), ToString::to_string),
        adapter,
    })
}

fn prefers_wda(ep: &ReadyWdaEndpoint) -> bool {
    ep.managed || ios_version_is_pre_27(ep.status.ios_version.as_deref())
}

fn target_from_selected_unified(
    selected: &UnifiedDevice,
    ready_wda: &[ReadyWdaEndpoint],
    native_driver: Option<NativeIosDriver>,
) -> Result<ResolvedLocalTarget, CliError> {
    if selected.platform == "android" {
        if !selected.ready {
            let mut err = CliError::runtime(
                "device_unavailable",
                format!(
                    "Android device {} is not ready ({})",
                    selected.friendly_label(),
                    selected.state
                ),
            );
            if let Some(hint) = &selected.recovery_hint {
                err = err.with_hint(hint.clone());
            }
            return Err(err);
        }
        return Ok(ResolvedLocalTarget::Android {
            serial: selected.id.clone(),
        });
    }

    if selected.driver == "wda" {
        if let Some(ep) = ready_wda
            .iter()
            .find(|ep| same_udid(&ep.id, &selected.id) || ep.url == selected.id)
        {
            return wda_target_from_endpoint(ep, None);
        }
        let mut err = CliError::runtime(
            "device_unavailable",
            format!(
                "iOS device {} is not ready ({})",
                selected.friendly_label(),
                selected.state
            ),
        );
        if let Some(hint) = &selected.recovery_hint {
            err = err.with_hint(hint.clone());
        }
        return Err(err);
    }

    let driver = match native_driver {
        Some(d) => d,
        None => NativeIosDriver::discover().map_err(|e| CliError::runtime("ios_driver", e))?,
    };
    Ok(ResolvedLocalTarget::IosNative {
        device_id: selected.id.clone(),
        driver,
    })
}

#[allow(clippy::too_many_lines)]
fn resolve_ios_target(explicit: Option<&str>) -> Result<ResolvedLocalTarget, CliError> {
    let registry = load_default_device_registry_best_effort();
    let ready_wda = discover_ready_wda_endpoints(true);
    let mut native_driver = NativeIosDriver::discover().ok();
    let fast_ios = native_driver
        .as_ref()
        .and_then(|d| d.list_devices_fast().ok())
        .unwrap_or_default();

    if let Some(query) = explicit {
        // Fast path: exact ID / same_udid or custom alias resolved without extra lockdown probes.
        let fast_target_id = if ready_wda
            .iter()
            .any(|ep| same_udid(&ep.id, query) || ep.url == query)
            || fast_ios.iter().any(|d| same_udid(&d.id, query))
        {
            Some((query.to_string(), None))
        } else {
            registry
                .resolve_alias(query)
                .map(|entry| (entry.id.clone(), entry.alias.clone()))
        };

        if let Some((id, alias_label)) = fast_target_id {
            if let Some(ep) = ready_wda
                .iter()
                .find(|ep| (same_udid(&ep.id, &id) || ep.url == id) && prefers_wda(ep))
            {
                return wda_target_from_endpoint(ep, None);
            }
            if let Some(found) = fast_ios.iter().find(|d| same_udid(&d.id, &id)) {
                let driver = match native_driver.take() {
                    Some(d) => d,
                    None => NativeIosDriver::discover()
                        .map_err(|e| CliError::runtime("ios_driver", e))?,
                };
                return Ok(ResolvedLocalTarget::IosNative {
                    device_id: found.id.clone(),
                    driver,
                });
            }
            if let Some(ep) = ready_wda
                .iter()
                .find(|ep| same_udid(&ep.id, &id) || ep.url == id)
            {
                return wda_target_from_endpoint(ep, None);
            }
            let booted = list_booted_simulators();
            if let Some(sim) = booted.iter().find(|s| same_udid(&s.udid, &id)) {
                return Err(CliError::runtime(
                    "device_unavailable",
                    format!(
                        "iOS Simulator {} ({}) is booted, but WebDriverAgent is not running",
                        sim.name, sim.udid
                    ),
                )
                .with_hint(
                    "Run `phone wda start --simulator` to start WebDriverAgent for this simulator.",
                ));
            }
            if let Some(alias) = alias_label {
                return Err(CliError::bad_request(
                    "device_not_found",
                    format!("iOS device \"{alias}\" ({id}) is not connected; run `phone devices`"),
                ));
            }
        }

        // Slow path: resolve by real display name via enriched lockdown metadata + simulators.
        let detailed = discover_local_devices(Some(Platform::Ios), None, true)?;
        let resolvable: Vec<ResolvableDevice> =
            detailed.iter().map(UnifiedDevice::to_resolvable).collect();
        match resolve_device_query(query, &resolvable, &registry)? {
            DeviceLookup::MatchedLive(id) => {
                if let Some(dev) = detailed
                    .iter()
                    .find(|d| same_udid(&d.id, &id) || d.id == id)
                {
                    return target_from_selected_unified(dev, &ready_wda, native_driver.take());
                }
            }
            DeviceLookup::MatchedStoredAlias { alias, id } => {
                return Err(CliError::bad_request(
                    "device_not_found",
                    format!("iOS device \"{alias}\" ({id}) is not connected; run `phone devices`"),
                ));
            }
            DeviceLookup::NotFound => {
                return Err(CliError::bad_request(
                    "device_not_found",
                    format!("iOS device \"{query}\" not found; run `phone devices`"),
                ));
            }
        }
    }

    // No explicit device: check single-device fast path before running lockdown summaries.
    let booted_sims = list_booted_simulators();
    let mut distinct_ids: Vec<String> = Vec::new();
    for dev in &fast_ios {
        if !distinct_ids
            .iter()
            .any(|existing| same_udid(existing, &dev.id))
        {
            distinct_ids.push(dev.id.clone());
        }
    }
    for ep in &ready_wda {
        if !distinct_ids
            .iter()
            .any(|existing| same_udid(existing, &ep.id))
        {
            distinct_ids.push(ep.id.clone());
        }
    }
    for sim in &booted_sims {
        if !distinct_ids
            .iter()
            .any(|existing| same_udid(existing, &sim.udid))
        {
            distinct_ids.push(sim.udid.clone());
        }
    }

    if distinct_ids.is_empty() {
        let msg = if cfg!(target_os = "macos") {
            "no iOS device found; connect an iOS 27+ iPhone over USB, Wi-Fi, or Tailscale, run `phone wda start` (iOS 26) or `phone wda start --simulator`, or pass --wda-url <url>"
        } else {
            "no iOS device found; connect an iOS 27+ iPhone over USB, Wi-Fi, or Tailscale, or pass --wda-url <url>"
        };
        return Err(CliError::runtime("device_unavailable", msg));
    }

    if distinct_ids.len() == 1 {
        let only_id = &distinct_ids[0];
        if let Some(ep) = ready_wda
            .iter()
            .find(|ep| same_udid(&ep.id, only_id) && (prefers_wda(ep) || fast_ios.is_empty()))
        {
            return wda_target_from_endpoint(ep, None);
        }
        if let Some(dev) = fast_ios.iter().find(|d| same_udid(&d.id, only_id)) {
            if dev.ready != Some(false) {
                let driver = match native_driver.take() {
                    Some(d) => d,
                    None => NativeIosDriver::discover()
                        .map_err(|e| CliError::runtime("ios_driver", e))?,
                };
                return Ok(ResolvedLocalTarget::IosNative {
                    device_id: dev.id.clone(),
                    driver,
                });
            }
        }
    }

    let detailed = discover_local_devices(Some(Platform::Ios), None, true)?;
    let selected = select_default_local_device(&detailed)?;
    target_from_selected_unified(selected, &ready_wda, native_driver.take())
}

#[allow(clippy::too_many_lines)]
fn resolve_auto_target(explicit: Option<&str>) -> Result<ResolvedLocalTarget, CliError> {
    let registry = load_default_device_registry_best_effort();
    let adb_list = AdbClient::global().list_devices().unwrap_or_default();
    let mut native_driver = NativeIosDriver::discover().ok();
    let fast_ios = native_driver
        .as_ref()
        .and_then(|d| d.list_devices_fast().ok())
        .unwrap_or_default();
    let probe_default_wda = adb_list.iter().all(|d| !d.state.is_authorized())
        || explicit.is_some()
        || !fast_ios.is_empty();
    let ready_wda = discover_ready_wda_endpoints(probe_default_wda);

    if let Some(query) = explicit {
        // Fast path: exact ID / same_udid or custom alias resolved without extra lockdown probes.
        let alias_entry = if adb_list.iter().any(|d| d.serial == query)
            || fast_ios.iter().any(|d| same_udid(&d.id, query))
            || ready_wda
                .iter()
                .any(|ep| same_udid(&ep.id, query) || ep.url == query)
        {
            None
        } else {
            registry.resolve_alias(query)
        };
        let lookup_id = alias_entry.map_or(query, |e| e.id.as_str());

        if let Some(dev) = adb_list.iter().find(|d| d.serial == lookup_id) {
            if !dev.state.is_authorized() {
                return Err(CliError::runtime(
                    "device_unavailable",
                    format!(
                        "Android device \"{}\" is {}; {}",
                        dev.serial,
                        dev.state.as_str(),
                        dev.state
                            .recovery_hint()
                            .unwrap_or("unlock and authorize debugging on the phone")
                    ),
                ));
            }
            return Ok(ResolvedLocalTarget::Android {
                serial: dev.serial.clone(),
            });
        }
        if let Some(ep) = ready_wda
            .iter()
            .find(|ep| (same_udid(&ep.id, lookup_id) || ep.url == lookup_id) && prefers_wda(ep))
        {
            return wda_target_from_endpoint(ep, None);
        }
        if let Some(dev) = fast_ios.iter().find(|d| same_udid(&d.id, lookup_id)) {
            let driver = match native_driver.take() {
                Some(d) => d,
                None => {
                    NativeIosDriver::discover().map_err(|e| CliError::runtime("ios_driver", e))?
                }
            };
            return Ok(ResolvedLocalTarget::IosNative {
                device_id: dev.id.clone(),
                driver,
            });
        }
        if let Some(ep) = ready_wda
            .iter()
            .find(|ep| same_udid(&ep.id, lookup_id) || ep.url == lookup_id)
        {
            return wda_target_from_endpoint(ep, None);
        }
        if let Some(entry) = alias_entry {
            let booted = list_booted_simulators();
            if let Some(sim) = booted.iter().find(|s| same_udid(&s.udid, &entry.id)) {
                return Err(CliError::runtime(
                    "device_unavailable",
                    format!(
                        "iOS Simulator {} ({}) is booted, but WebDriverAgent is not running",
                        sim.name, sim.udid
                    ),
                )
                .with_hint(
                    "Run `phone wda start --simulator` to start WebDriverAgent for this simulator.",
                ));
            }
            let alias = entry.alias.as_deref().unwrap_or(query);
            return Err(CliError::bad_request(
                "device_not_found",
                format!(
                    "device \"{alias}\" ({}) is not connected; run `phone devices` to list connected phones",
                    entry.id
                ),
            ));
        }

        // Slow path: resolve by real display name across Android + enriched iOS + simulators.
        let detailed = discover_local_devices(None, None, true)?;
        let resolvable: Vec<ResolvableDevice> =
            detailed.iter().map(UnifiedDevice::to_resolvable).collect();
        match resolve_device_query(query, &resolvable, &registry)? {
            DeviceLookup::MatchedLive(id) => {
                if let Some(dev) = detailed
                    .iter()
                    .find(|d| d.id == id || (d.platform == "ios" && same_udid(&d.id, &id)))
                {
                    return target_from_selected_unified(dev, &ready_wda, native_driver.take());
                }
            }
            DeviceLookup::MatchedStoredAlias { alias, id } => {
                return Err(CliError::bad_request(
                    "device_not_found",
                    format!(
                        "device \"{alias}\" ({id}) is not connected; run `phone devices` to list connected phones"
                    ),
                ));
            }
            DeviceLookup::NotFound => {
                return Err(CliError::bad_request(
                    "device_not_found",
                    format!(
                        "device \"{query}\" not found; run `phone devices` to list connected phones"
                    ),
                ));
            }
        }
    }

    // No explicit device: preserve zero-extra-round-trip fast path when only 1 local device exists.
    let booted_sims = list_booted_simulators();
    let mut distinct_ios: Vec<String> = Vec::new();
    for dev in &fast_ios {
        if !distinct_ios
            .iter()
            .any(|existing| same_udid(existing, &dev.id))
        {
            distinct_ios.push(dev.id.clone());
        }
    }
    for ep in &ready_wda {
        if !distinct_ios
            .iter()
            .any(|existing| same_udid(existing, &ep.id))
        {
            distinct_ios.push(ep.id.clone());
        }
    }
    for sim in &booted_sims {
        if !distinct_ios
            .iter()
            .any(|existing| same_udid(existing, &sim.udid))
        {
            distinct_ios.push(sim.udid.clone());
        }
    }

    let total_visible = adb_list.len() + distinct_ios.len();
    if total_visible == 0 {
        return Err(CliError::runtime(
            "device_unavailable",
            "no connected iPhone or Android device found; run `phone doctor` or pass --cloud",
        ));
    }

    if total_visible == 1 {
        if let Some(dev) = adb_list.first() {
            if dev.state.is_authorized() {
                return Ok(ResolvedLocalTarget::Android {
                    serial: dev.serial.clone(),
                });
            }
        } else if let Some(only_id) = distinct_ios.first() {
            if let Some(ep) = ready_wda
                .iter()
                .find(|ep| same_udid(&ep.id, only_id) && (prefers_wda(ep) || fast_ios.is_empty()))
            {
                return wda_target_from_endpoint(ep, None);
            }
            if let Some(dev) = fast_ios.iter().find(|d| same_udid(&d.id, only_id)) {
                if dev.ready != Some(false) {
                    let driver = match native_driver.take() {
                        Some(d) => d,
                        None => NativeIosDriver::discover()
                            .map_err(|e| CliError::runtime("ios_driver", e))?,
                    };
                    return Ok(ResolvedLocalTarget::IosNative {
                        device_id: dev.id.clone(),
                        driver,
                    });
                }
            }
        }
    }

    // Multiple local devices (or single non-ready device): enrich and run smart default selection.
    let detailed = discover_local_devices(None, None, true)?;
    let selected = select_default_local_device(&detailed)?;
    target_from_selected_unified(selected, &ready_wda, native_driver.take())
}

pub(crate) fn with_local_engine<F>(global: &GlobalOptions, f: F) -> Result<CommandOutput, CliError>
where
    F: FnOnce(
        &mut InteractEngine<BoxedLocalBackend>,
        &mut PersistedSession,
    ) -> Result<CommandOutput, CliError>,
{
    let target = resolve_local_target(global)?;
    let platform = target.platform();
    let device_id = target.device_id().to_string();
    let session_key = global
        .session
        .clone()
        .unwrap_or_else(|| default_session_key(false, platform, &device_id));
    let sessions_dir = default_sessions_dir();
    let _lock = SessionLockGuard::acquire(&sessions_dir, &session_key)?;

    let mut session = match load_session_optional(&sessions_dir, &session_key)? {
        Some(existing)
            if !existing.cloud && existing.device == device_id && existing.platform == platform =>
        {
            existing
        }
        _ => PersistedSession {
            key: session_key.clone(),
            platform,
            device: device_id.clone(),
            cloud: false,
            cloud_task_id: None,
            seq: 0,
            snapshot: None,
        },
    };

    let backend = match target {
        ResolvedLocalTarget::Android { serial } => BoxedLocalBackend::Android(LocalAdbBackend {
            client: AdbClient::new(serial),
        }),
        ResolvedLocalTarget::IosNative { device_id, driver } => {
            BoxedLocalBackend::Ios(LocalIosBackend {
                device: Some(device_id),
                driver_name: "native",
                inner: Box::new(driver),
                wda_client: None,
            })
        }
        ResolvedLocalTarget::IosWda { device_id, adapter } => {
            let wda_client = lusor_drivers::wda::WdaClient::new(adapter.url()).ok();
            BoxedLocalBackend::Ios(LocalIosBackend {
                device: Some(device_id),
                driver_name: "wda",
                inner: Box::new(adapter),
                wda_client,
            })
        }
    };

    let mut engine = InteractEngine::new(backend);
    engine.restore_persisted(session.seq, session.snapshot.clone());

    let result = f(&mut engine, &mut session);

    session.seq = engine.seq();
    session.snapshot = engine.take_active_snapshot();
    save_session(&sessions_dir, &session)?;

    result
}

pub(crate) enum BoxedLocalBackend {
    Android(LocalAdbBackend),
    Ios(LocalIosBackend),
}

impl BoxedLocalBackend {
    pub(crate) const fn driver_name(&self) -> &'static str {
        match self {
            Self::Android(_) => "adb",
            Self::Ios(ios) => ios.driver_name,
        }
    }

    pub(crate) fn android_serial(&self) -> Option<&str> {
        match self {
            Self::Android(b) => b.client.serial(),
            Self::Ios(_) => None,
        }
    }

    pub(crate) fn screenshot(&mut self) -> Result<Vec<u8>, CliError> {
        match self {
            Self::Android(b) => b.screenshot(),
            Self::Ios(b) => b.screenshot(),
        }
    }
}

/// Long-lived local device owner backing `phone live` on a dedicated actor thread.
pub(crate) struct LocalLiveDevice {
    device_id: String,
    driver_name: &'static str,
    engine: InteractEngine<BoxedLocalBackend>,
    last_screen_size: Option<ScreenSize>,
}

pub(crate) fn open_local_live_device(global: &GlobalOptions) -> Result<LocalLiveDevice, CliError> {
    let target = resolve_local_target(global)?;
    let device_id = target.device_id().to_string();
    let mut initial_size: Option<ScreenSize> = None;

    let backend = match target {
        ResolvedLocalTarget::Android { serial } => {
            let client = AdbClient::new(serial);
            initial_size = client.wm_size().ok();
            BoxedLocalBackend::Android(LocalAdbBackend { client })
        }
        ResolvedLocalTarget::IosNative { device_id, driver } => {
            BoxedLocalBackend::Ios(LocalIosBackend {
                device: Some(device_id),
                driver_name: "native",
                inner: Box::new(driver),
                wda_client: None,
            })
        }
        ResolvedLocalTarget::IosWda { device_id, adapter } => {
            let wda_client = lusor_drivers::wda::WdaClient::new(adapter.url()).ok();
            BoxedLocalBackend::Ios(LocalIosBackend {
                device: Some(device_id),
                driver_name: "wda",
                inner: Box::new(adapter),
                wda_client,
            })
        }
    };

    let driver_name = backend.driver_name();
    let engine = InteractEngine::new(backend);
    Ok(LocalLiveDevice {
        device_id,
        driver_name,
        engine,
        last_screen_size: initial_size,
    })
}

impl LiveDevice for LocalLiveDevice {
    fn platform(&self) -> Platform {
        self.engine.platform()
    }

    fn device_id(&self) -> &str {
        &self.device_id
    }

    fn driver_name(&self) -> &str {
        self.driver_name
    }

    fn screen_size(&self) -> Option<ScreenSize> {
        self.last_screen_size
    }

    fn capture_frame(&mut self) -> Result<Vec<u8>, CliError> {
        self.engine.backend_mut().screenshot()
    }

    fn snapshot(&mut self) -> Result<SnapshotScreen, CliError> {
        let screen = self.engine.state().map_err(map_interact_error)?;
        if let Some(size) = screen.size {
            if size.width > 0 && size.height > 0 {
                self.last_screen_size = Some(size);
            }
        }
        Ok(screen)
    }

    fn perform_action(&mut self, action: &LiveAction) -> Result<LiveActionOutcome, CliError> {
        execute_live_action_on_engine(&mut self.engine, action)
    }
}

impl RecordDevice for LocalLiveDevice {
    fn platform(&self) -> Platform {
        LiveDevice::platform(self)
    }

    fn device_id(&self) -> &str {
        LiveDevice::device_id(self)
    }

    fn driver_name(&self) -> &str {
        LiveDevice::driver_name(self)
    }

    fn snapshot(&mut self) -> Result<SnapshotScreen, CliError> {
        LiveDevice::snapshot(self)
    }

    fn capture_frame(&mut self) -> Result<Vec<u8>, CliError> {
        LiveDevice::capture_frame(self)
    }
}

impl InteractBackend for BoxedLocalBackend {
    fn platform(&self) -> Platform {
        match self {
            Self::Android(b) => b.platform(),
            Self::Ios(b) => b.platform(),
        }
    }

    fn read_screen(&mut self) -> Result<RawScreen, String> {
        match self {
            Self::Android(b) => b.read_screen(),
            Self::Ios(b) => b.read_screen(),
        }
    }

    fn tap(&mut self, point: Point) -> Result<(), String> {
        match self {
            Self::Android(b) => b.tap(point),
            Self::Ios(b) => b.tap(point),
        }
    }

    fn type_text(&mut self, text: &str, clear: bool) -> Result<(), String> {
        match self {
            Self::Android(b) => b.type_text(text, clear),
            Self::Ios(b) => b.type_text(text, clear),
        }
    }

    fn set_value(&mut self, frame: Frame, value: &str) -> Result<(), String> {
        match self {
            Self::Android(b) => b.set_value(frame, value),
            Self::Ios(b) => b.set_value(frame, value),
        }
    }

    fn swipe(&mut self, start: Point, end: Point, duration_ms: u32) -> Result<(), String> {
        match self {
            Self::Android(b) => b.swipe(start, end, duration_ms),
            Self::Ios(b) => b.swipe(start, end, duration_ms),
        }
    }

    fn key(&mut self, key: Option<&str>, key_code: Option<u32>) -> Result<(), String> {
        match self {
            Self::Android(b) => b.key(key, key_code),
            Self::Ios(b) => b.key(key, key_code),
        }
    }

    fn back(&mut self) -> Result<(), String> {
        match self {
            Self::Android(b) => b.back(),
            Self::Ios(b) => b.back(),
        }
    }

    fn home(&mut self) -> Result<(), String> {
        match self {
            Self::Android(b) => b.home(),
            Self::Ios(b) => b.home(),
        }
    }

    fn recent(&mut self) -> Result<(), String> {
        match self {
            Self::Android(b) => b.recent(),
            Self::Ios(b) => b.recent(),
        }
    }

    fn open_app(&mut self, app: &str, activity: Option<&str>) -> Result<(), String> {
        match self {
            Self::Android(b) => b.open_app(app, activity),
            Self::Ios(b) => b.open_app(app, activity),
        }
    }
}

/// Maps an [`InteractError`] into a structured [`CliError`], preserving `stale_ref` fresh screens.
#[must_use]
pub fn map_interact_error(err: InteractError) -> CliError {
    match err {
        InteractError::StaleRef(stale) => CliError::from_stale_ref(*stale),
        InteractError::InvalidRef(msg) => CliError::bad_request("invalid_ref", msg),
        InteractError::InvalidTarget(msg) => CliError::bad_request("bad_request", msg),
        InteractError::NotFound(msg) => CliError::runtime("not_found", msg),
        InteractError::AmbiguousMatch { selector, count } => CliError::bad_request(
            "ambiguous_match",
            format!("{selector} matched {count} elements; pass --index <n> or use a snapshot ref"),
        ),
        InteractError::InvalidFrame(msg) => CliError::runtime("invalid_frame", msg),
        InteractError::Unsupported(msg) => CliError::bad_request("unsupported", msg),
        InteractError::Driver(msg) => {
            let is_pre_27 = msg.contains("ios_unsupported");
            let err = CliError::runtime("driver_error", msg);
            if is_pre_27 {
                if cfg!(target_os = "macos") {
                    err.with_hint(
                        "Run `phone wda start` on this Mac to auto-build and launch WebDriverAgent for pre-iOS 27 iPhones, or pass --wda-url <url>.",
                    )
                } else {
                    err.with_hint(
                        "Pre-iOS 27 iPhones require WebDriverAgent; run `phone wda start` on a Mac and pass --wda-url <url>, or use --cloud.",
                    )
                }
            } else {
                err
            }
        }
    }
}

/// Runs `snapshot` on an [`InteractEngine`], returning compact text and JSON payloads.
///
/// # Errors
///
/// Returns [`CliError`] on driver read failure.
pub fn execute_engine_snapshot<B: InteractBackend>(
    engine: &mut InteractEngine<B>,
    interactive: bool,
) -> Result<CommandOutput, CliError> {
    execute_engine_snapshot_with_format(engine, interactive, OutputFormat::Compact, false)
}

/// Formats a [`SnapshotScreen`] into compact or Markdown text plus structured JSON.
#[must_use]
pub fn format_snapshot_output(
    screen: &SnapshotScreen,
    interactive: bool,
    format: OutputFormat,
    include_markdown_field: bool,
) -> CommandOutput {
    let text = match format {
        OutputFormat::Markdown => format_snapshot_markdown(screen, interactive),
        OutputFormat::Compact | OutputFormat::Json => format_snapshot_compact(screen, interactive),
    };
    let mut json_val = snapshot_to_json(screen, interactive);
    if let Value::Object(map) = &mut json_val {
        map.insert("interactive".to_string(), json!(interactive));
        map.insert("format".to_string(), json!(format.as_str()));
        if include_markdown_field || format == OutputFormat::Markdown {
            map.insert(
                "markdown".to_string(),
                json!(format_snapshot_markdown(screen, interactive)),
            );
        }
    }
    CommandOutput::ok(text, json_val)
}

/// Runs `snapshot` or `read` on an [`InteractEngine`] using an explicit [`OutputFormat`].
///
/// # Errors
///
/// Returns [`CliError`] on driver read failure.
pub fn execute_engine_snapshot_with_format<B: InteractBackend>(
    engine: &mut InteractEngine<B>,
    interactive: bool,
    format: OutputFormat,
    include_markdown_field: bool,
) -> Result<CommandOutput, CliError> {
    let screen: SnapshotScreen = engine.state().map_err(map_interact_error)?;
    Ok(format_snapshot_output(
        &screen,
        interactive,
        format,
        include_markdown_field,
    ))
}

/// Parses `(width, height)` from a valid PNG IHDR chunk header.
#[must_use]
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if bytes.len() < 24 || bytes[..8] != PNG_SIG || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    (width > 0 && height > 0).then_some((width, height))
}

/// Saves (when requested) and attaches PNG screenshot metadata to a snapshot or read
/// [`CommandOutput`].
///
/// # Errors
///
/// Returns [`CliError`] on symlink violation or filesystem write failure.
pub fn attach_snapshot_screenshot(
    output: &mut CommandOutput,
    seq: u64,
    png_bytes: &[u8],
    spec: &SnapshotScreenshotSpec,
) -> Result<(), CliError> {
    attach_snapshot_screenshot_in_dir(output, seq, png_bytes, spec, Path::new("."))
}

pub(crate) fn attach_snapshot_screenshot_in_dir(
    output: &mut CommandOutput,
    seq: u64,
    png_bytes: &[u8],
    spec: &SnapshotScreenshotSpec,
    auto_dir: &Path,
) -> Result<(), CliError> {
    let written_path = if let Some(dest) = &spec.path {
        write_png_file(Path::new(dest), png_bytes)?;
        Some(dest.clone())
    } else if !spec.base64 {
        let stem = format!("snapshot-seq-{seq}");
        let created = write_private_file_auto_named(auto_dir, &stem, "png", png_bytes)?;
        Some(created.to_string_lossy().into_owned())
    } else {
        None
    };

    let b64 = spec.base64.then(|| encode_base64(png_bytes));
    let dims = png_dimensions(png_bytes);

    if let Some(path) = &written_path {
        let _ = write!(
            output.text,
            "\nscreenshot: {path} ({} bytes)",
            png_bytes.len()
        );
    } else {
        let _ = write!(
            output.text,
            "\nscreenshot: {} bytes (base64)",
            png_bytes.len()
        );
    }
    if let Some(encoded) = &b64 {
        let _ = write!(output.text, "\nscreenshot_base64: {encoded}");
    }

    let mut shot_obj = serde_json::Map::new();
    if let Some(path) = written_path {
        shot_obj.insert("path".to_string(), json!(path));
    }
    shot_obj.insert("mimeType".to_string(), json!("image/png"));
    shot_obj.insert("bytes".to_string(), json!(png_bytes.len()));
    if let Some((w, h)) = dims {
        shot_obj.insert("width".to_string(), json!(w));
        shot_obj.insert("height".to_string(), json!(h));
    }
    if let Some(encoded) = b64 {
        shot_obj.insert("base64".to_string(), json!(encoded));
    }

    if let Value::Object(map) = &mut output.json {
        map.insert("screenshot".to_string(), Value::Object(shot_obj));
    }
    Ok(())
}

/// Runs `tap` on an [`InteractEngine`], surfacing `stale_ref` + fresh snapshot when stale.
///
/// # Errors
///
/// Returns [`CliError`] on stale ref, missing target, ambiguous match, or driver error.
pub fn execute_engine_tap<B: InteractBackend>(
    engine: &mut InteractEngine<B>,
    spec: &TapSpec,
) -> Result<CommandOutput, CliError> {
    let resolved = engine.tap(&spec.target).map_err(map_interact_error)?;
    let label = match &spec.target {
        Target::Ref { r#ref, .. } => resolved.r#ref.clone().unwrap_or_else(|| r#ref.clone()),
        Target::Coords(p) => format!("({}, {})", p.x, p.y),
        Target::Selector(sel) => format!("{} \"{}\"", sel.kind.as_str(), sel.value),
    };
    let text = format!("ok: tapped {label}");
    Ok(CommandOutput::ok(
        text,
        json!({
            "action": "tap",
            "x": resolved.point.x,
            "y": resolved.point.y,
            "ref": resolved.r#ref,
            "label": resolved.semantic_label,
        }),
    ))
}

/// Runs `type` (direct or targeted `fill`) on an [`InteractEngine`], optionally submitting with Enter.
///
/// # Errors
///
/// Returns [`CliError`] on stale ref, invalid text, or driver failure.
pub fn execute_engine_type<B: InteractBackend>(
    engine: &mut InteractEngine<B>,
    spec: &TypeSpec,
) -> Result<CommandOutput, CliError> {
    let mut target_ref: Option<String> = None;
    let mut target_label: Option<String> = None;

    if let Some(target) = &spec.target {
        let dispatch = engine
            .fill(target, &spec.text, spec.clear)
            .map_err(map_interact_error)?;
        let resolved = match dispatch {
            FillDispatch::SetValue { resolved, .. } | FillDispatch::TapAndType { resolved } => {
                resolved
            }
        };
        target_ref = resolved.r#ref;
        target_label = resolved.semantic_label;
    } else {
        engine
            .type_text(&spec.text, spec.clear)
            .map_err(map_interact_error)?;
    }

    if spec.submit {
        engine
            .key(Some("Enter"), None)
            .map_err(map_interact_error)?;
    }

    let text = if let Some(r) = &target_ref {
        format!("ok: typed into {r}")
    } else if let Some(lbl) = &target_label {
        format!("ok: typed into \"{lbl}\"")
    } else {
        "ok: typed text".to_string()
    };

    Ok(CommandOutput::ok(
        text,
        json!({
            "action": "type",
            "ref": target_ref,
            "label": target_label,
            "clear": spec.clear,
            "submit": spec.submit,
        }),
    ))
}

/// Runs `swipe` on an [`InteractEngine`].
///
/// # Errors
///
/// Returns [`CliError`] on driver failure.
pub fn execute_engine_swipe<B: InteractBackend>(
    engine: &mut InteractEngine<B>,
    spec: &SwipeSpec,
) -> Result<CommandOutput, CliError> {
    let screen = active_or_default_screen(engine);
    let (start, end, duration_ms, desc) = match spec {
        SwipeSpec::Coords {
            start,
            end,
            duration_ms,
        } => (
            *start,
            *end,
            *duration_ms,
            format!(
                "({},{})->({},{}) in {duration_ms}ms",
                start.x, start.y, end.x, end.y
            ),
        ),
        SwipeSpec::Directed {
            direction,
            duration_ms,
        } => {
            let (s, e) = swipe_points_for_direction(*direction, screen, 0.65);
            (s, e, *duration_ms, direction.as_str().to_string())
        }
    };
    engine
        .swipe(start, end, duration_ms)
        .map_err(map_interact_error)?;
    Ok(CommandOutput::ok(
        format!("ok: swiped {desc}"),
        json!({
            "action": "swipe",
            "start": { "x": start.x, "y": start.y },
            "end": { "x": end.x, "y": end.y },
            "durationMs": duration_ms,
        }),
    ))
}

/// Runs `scroll` on an [`InteractEngine`].
///
/// # Errors
///
/// Returns [`CliError`] on driver failure.
pub fn execute_engine_scroll<B: InteractBackend>(
    engine: &mut InteractEngine<B>,
    direction: Direction,
    amount: f64,
) -> Result<CommandOutput, CliError> {
    let screen = active_or_default_screen(engine);
    let (start, end) = scroll_points_for_direction(direction, screen, amount);
    engine
        .swipe(start, end, DEFAULT_SCROLL_DURATION_MS)
        .map_err(map_interact_error)?;
    Ok(CommandOutput::ok(
        format!("ok: scrolled {}", direction.as_str()),
        json!({
            "action": "scroll",
            "direction": direction.as_str(),
            "amount": amount,
            "start": { "x": start.x, "y": start.y },
            "end": { "x": end.x, "y": end.y },
        }),
    ))
}

/// Runs `press` on an [`InteractEngine`].
///
/// # Errors
///
/// Returns [`CliError`] on unsupported key or driver failure.
pub fn execute_engine_press<B: InteractBackend>(
    engine: &mut InteractEngine<B>,
    key: &str,
) -> Result<CommandOutput, CliError> {
    match key {
        "home" => engine.home().map_err(map_interact_error)?,
        "back" => engine.back().map_err(map_interact_error)?,
        "recent" => engine.recent().map_err(map_interact_error)?,
        other => engine.key(Some(other), None).map_err(map_interact_error)?,
    }
    Ok(CommandOutput::ok(
        format!("ok: pressed {key}"),
        json!({
            "action": "press",
            "key": key,
        }),
    ))
}

/// Runs `open` on an [`InteractEngine`], resolving friendly app names for the active platform.
///
/// # Errors
///
/// Returns [`CliError`] on driver failure.
pub fn execute_engine_open<B: InteractBackend>(
    engine: &mut InteractEngine<B>,
    target: &str,
) -> Result<CommandOutput, CliError> {
    let resolved = resolve_app_target(target, engine.platform());
    engine
        .open_app(&resolved, None)
        .map_err(map_interact_error)?;
    Ok(CommandOutput::ok(
        format!("ok: opened {resolved}"),
        json!({
            "action": "open",
            "target": resolved,
        }),
    ))
}

pub(crate) fn active_or_default_screen<B: InteractBackend>(
    engine: &InteractEngine<B>,
) -> ScreenSize {
    if let Some(size) = engine.active_snapshot().and_then(|s| s.size) {
        if size.width > 0 && size.height > 0 {
            return size;
        }
    }
    match engine.platform() {
        Platform::Android => DEFAULT_ANDROID_SCREEN,
        Platform::Ios => DEFAULT_IOS_SCREEN,
    }
}

fn execute_local_snapshot_or_read(
    engine: &mut InteractEngine<BoxedLocalBackend>,
    interactive: bool,
    format: OutputFormat,
    include_markdown_field: bool,
    screenshot: Option<&SnapshotScreenshotSpec>,
) -> Result<CommandOutput, CliError> {
    let Some(shot_spec) = screenshot else {
        return execute_engine_snapshot_with_format(
            engine,
            interactive,
            format,
            include_markdown_field,
        );
    };

    let android_serial = engine.backend().android_serial().map(ToString::to_string);
    let (screen, png_bytes) = if let Some(serial) = android_serial {
        std::thread::scope(|scope| {
            let shot_handle = scope.spawn(|| adb_screencap(&serial));
            let screen_res = engine.state().map_err(map_interact_error);
            let shot_res = shot_handle.join().map_err(|_| {
                CliError::runtime("screenshot_error", "screenshot capture thread panicked")
            })?;
            Ok::<_, CliError>((screen_res?, shot_res?))
        })?
    } else {
        let screen = engine.state().map_err(map_interact_error)?;
        let png = engine.backend_mut().screenshot()?;
        (screen, png)
    };

    let mut out = format_snapshot_output(&screen, interactive, format, include_markdown_field);
    attach_snapshot_screenshot(&mut out, screen.seq, &png_bytes, shot_spec)?;
    Ok(out)
}

/// Executes local `phone snapshot`, honoring `--format` and optional `--screenshot`.
///
/// # Errors
///
/// Returns [`CliError`] if device routing, UI tree capture, or screenshot capture fails.
pub fn run_local_snapshot(
    global: &GlobalOptions,
    interactive: bool,
    screenshot: Option<&SnapshotScreenshotSpec>,
) -> Result<CommandOutput, CliError> {
    let fmt = global.output_format();
    with_local_engine(global, |engine, _| {
        execute_local_snapshot_or_read(engine, interactive, fmt, false, screenshot)
    })
}

/// Executes local `phone read` (Markdown by default unless overridden by `--format`/`--json`),
/// with optional simultaneous `--screenshot`.
///
/// # Errors
///
/// Returns [`CliError`] if device routing, UI tree capture, or screenshot capture fails.
pub fn run_local_read(
    global: &GlobalOptions,
    interactive: bool,
    screenshot: Option<&SnapshotScreenshotSpec>,
) -> Result<CommandOutput, CliError> {
    let fmt = global.read_output_format();
    with_local_engine(global, |engine, _| {
        execute_local_snapshot_or_read(engine, interactive, fmt, true, screenshot)
    })
}

/// Executes local `phone tap`.
///
/// # Errors
///
/// Returns [`CliError`] on stale ref, missing element, or driver failure.
pub fn run_local_tap(global: &GlobalOptions, spec: &TapSpec) -> Result<CommandOutput, CliError> {
    with_local_engine(global, |engine, _| execute_engine_tap(engine, spec))
}

/// Executes local `phone type`.
///
/// # Errors
///
/// Returns [`CliError`] on stale ref, missing target, or driver failure.
pub fn run_local_type(global: &GlobalOptions, spec: &TypeSpec) -> Result<CommandOutput, CliError> {
    with_local_engine(global, |engine, _| execute_engine_type(engine, spec))
}

/// Executes local `phone swipe`.
///
/// # Errors
///
/// Returns [`CliError`] on driver failure.
pub fn run_local_swipe(
    global: &GlobalOptions,
    spec: &SwipeSpec,
) -> Result<CommandOutput, CliError> {
    with_local_engine(global, |engine, _| execute_engine_swipe(engine, spec))
}

/// Executes local `phone scroll`.
///
/// # Errors
///
/// Returns [`CliError`] on driver failure.
pub fn run_local_scroll(
    global: &GlobalOptions,
    direction: Direction,
    amount: f64,
) -> Result<CommandOutput, CliError> {
    with_local_engine(global, |engine, _| {
        execute_engine_scroll(engine, direction, amount)
    })
}

/// Executes local `phone press`.
///
/// # Errors
///
/// Returns [`CliError`] on unsupported key or driver failure.
pub fn run_local_press(global: &GlobalOptions, key: &str) -> Result<CommandOutput, CliError> {
    with_local_engine(global, |engine, _| execute_engine_press(engine, key))
}

/// Executes local `phone open`.
///
/// # Errors
///
/// Returns [`CliError`] on driver failure.
pub fn run_local_open(global: &GlobalOptions, target: &str) -> Result<CommandOutput, CliError> {
    with_local_engine(global, |engine, _| execute_engine_open(engine, target))
}

/// Executes local `phone screenshot`.
///
/// # Errors
///
/// Returns [`CliError`] on device capture or file write failure.
pub fn run_local_screenshot(
    global: &GlobalOptions,
    path: Option<&str>,
    base64_flag: bool,
) -> Result<CommandOutput, CliError> {
    let target = resolve_local_target(global)?;
    let png_bytes = match target {
        ResolvedLocalTarget::Android { serial } => adb_screencap(&serial)?,
        ResolvedLocalTarget::IosNative {
            device_id,
            mut driver,
        } => driver.screenshot(Some(&device_id)).map_err(|e| {
            let is_pre_27 = e.contains("ios_unsupported");
            let err = CliError::runtime("screenshot_error", e);
            if is_pre_27 {
                if cfg!(target_os = "macos") {
                    err.with_hint(
                        "Run `phone wda start` on this Mac to auto-build and launch WebDriverAgent for pre-iOS 27 iPhones, or pass --wda-url <url>.",
                    )
                } else {
                    err.with_hint(
                        "Pre-iOS 27 iPhones require WebDriverAgent; run `phone wda start` on a Mac and pass --wda-url <url>, or use --cloud.",
                    )
                }
            } else {
                err
            }
        })?,
        ResolvedLocalTarget::IosWda {
            device_id,
            mut adapter,
        } => adapter
            .screenshot(Some(&device_id))
            .map_err(|e| CliError::runtime("screenshot_error", e))?,
    };

    finalize_screenshot_output(&png_bytes, path, base64_flag)
}

/// Formats and optionally writes PNG screenshot bytes to disk.
///
/// # Errors
///
/// Returns [`CliError`] if writing to `path` fails.
pub fn finalize_screenshot_output(
    png_bytes: &[u8],
    path: Option<&str>,
    base64_flag: bool,
) -> Result<CommandOutput, CliError> {
    let b64 = base64_flag.then(|| encode_base64(png_bytes));
    let written_path = if let Some(dest) = path {
        write_png_file(Path::new(dest), png_bytes)?;
        Some(dest.to_string())
    } else if !base64_flag {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let auto_name = format!("phone-screenshot-{ts}.png");
        write_png_file(Path::new(&auto_name), png_bytes)?;
        Some(auto_name)
    } else {
        None
    };

    let text = match (&written_path, &b64) {
        (Some(p), None) => format!("ok: saved screenshot to {p} ({} bytes)", png_bytes.len()),
        (Some(p), Some(encoded)) => {
            format!(
                "ok: saved screenshot to {p} ({} bytes)\n{encoded}",
                png_bytes.len()
            )
        }
        (None, Some(encoded)) => encoded.clone(),
        (None, None) => format!("ok: captured screenshot ({} bytes)", png_bytes.len()),
    };

    let mut payload = serde_json::Map::new();
    payload.insert("bytes".to_string(), json!(png_bytes.len()));
    payload.insert("mimeType".to_string(), json!("image/png"));
    if let Some((width, height)) = png_dimensions(png_bytes) {
        payload.insert("width".to_string(), json!(width));
        payload.insert("height".to_string(), json!(height));
    }
    if let Some(p) = written_path {
        payload.insert("path".to_string(), json!(p));
    }
    if let Some(encoded) = b64 {
        payload.insert("base64".to_string(), json!(encoded));
    }
    Ok(CommandOutput::ok(text, Value::Object(payload)))
}

fn write_png_file(path: &Path, bytes: &[u8]) -> Result<(), CliError> {
    write_private_file_atomic(path, bytes)
}

fn adb_screencap(serial: &str) -> Result<Vec<u8>, CliError> {
    let out = Command::new("adb")
        .args(["-s", serial, "exec-out", "screencap", "-p"])
        .output()
        .map_err(|err| {
            CliError::runtime("adb_error", format!("failed to run adb screencap: {err}"))
        })?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(CliError::runtime(
            "screenshot_error",
            format!("adb screencap failed: {}", stderr.trim()),
        ));
    }
    if !out.stdout.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Err(CliError::runtime(
            "screenshot_error",
            "adb screencap returned non-PNG output",
        ));
    }
    Ok(out.stdout)
}

pub(crate) fn single_quote_sh(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for ch in value.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

pub(crate) fn adb_open_url_args(serial: Option<&str>, url: &str) -> Result<Vec<String>, String> {
    if url.contains('\0') || url.chars().any(char::is_control) {
        return Err("URL contains invalid control characters".to_string());
    }
    validate_open_url(url).map_err(|err| err.to_string())?;
    let mut args = Vec::with_capacity(if serial.is_some() { 9 } else { 7 });
    if let Some(s) = serial {
        args.push("-s".to_string());
        args.push(s.to_string());
    }
    args.extend([
        "shell".to_string(),
        "am".to_string(),
        "start".to_string(),
        "-a".to_string(),
        "android.intent.action.VIEW".to_string(),
        "-d".to_string(),
        single_quote_sh(url),
    ]);
    Ok(args)
}

fn adb_open_url(serial: Option<&str>, url: &str) -> Result<(), String> {
    let args = adb_open_url_args(serial, url)?;
    let out = Command::new("adb")
        .args(&args)
        .output()
        .map_err(|err| format!("failed to run adb am start: {err}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("adb open URL failed: {}", stderr.trim()));
    }
    Ok(())
}
