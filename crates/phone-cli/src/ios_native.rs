//! Native iOS backend trait and pluggable driver adapters.
//!
//! Defines [`IosNativeBackend`] with [`InProcessIosNativeDriver`] wired directly to
//! `lusor-ios-native` for zero-Xcode iOS 27+ control over USB, Wi-Fi, and Tailscale.
//! [`ExternalIosDriver`] keeps the `PHONE_IOS_DRIVER_BIN` override available for mock or
//! external binary tests, while [`WdaIosAdapter`] supports explicit `--wda-url`
//! (`WebDriverAgent` over tunnel, `iproxy`, or iOS Simulator).

use std::cell::{RefCell, RefMut};
use std::fmt;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use lusor_drivers::interact::{InteractElement, Point, RawScreen};
use lusor_drivers::uiautomator::ScreenSize;
use lusor_drivers::wda::{normalize_wda_url, parse_wda_a11y_tree, WdaClient, WdaStatus};
use lusor_format::{app_id_for, Platform};
use lusor_ios_native::webinspector::{parse_target_frame, wrap_target_message, TargetFrame};
use lusor_ios_native::{
    same_udid, Button, ConnectOptions, DeviceConnection, DeviceEntry, DoctorReport, Session,
    SwipeOpts, WebInspectorClient, WebTarget,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::backend::is_url_target;
use crate::output::decode_base64;

const DEFAULT_WDA_URL: &str = "http://127.0.0.1:8100";
const WDA_PROBE_TIMEOUT: Duration = Duration::from_millis(1_500);
const WDA_SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(15);
const WEBINSPECTOR_TARGET_WAIT: Duration = Duration::from_secs(3);
const WEBINSPECTOR_CMD_TIMEOUT: Duration = Duration::from_secs(10);
const SAFARI_LAUNCH_SETTLE: Duration = Duration::from_millis(400);

/// Common iOS system app aliases mapped to Apple bundle identifiers.
pub const IOS_APP_ALIASES: &[(&str, &str)] = &[
    ("settings", "com.apple.Preferences"),
    ("safari", "com.apple.mobilesafari"),
    ("messages", "com.apple.MobileSMS"),
    ("photos", "com.apple.mobileslideshow"),
    ("notes", "com.apple.mobilenotes"),
    ("calendar", "com.apple.mobilecal"),
    ("maps", "com.apple.Maps"),
    ("phone", "com.apple.mobilephone"),
    ("mail", "com.apple.mobilemail"),
    ("clock", "com.apple.mobiletimer"),
    ("calculator", "com.apple.calculator"),
    ("app-store", "com.apple.AppStore"),
    ("appstore", "com.apple.AppStore"),
];

/// An iOS device reported by an [`IosNativeBackend`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IosDeviceInfo {
    /// Device UDID, serial, or WDA endpoint URL.
    pub id: String,
    /// Human-readable device name or model when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Connection state (`device`, `paired`, `offline`, ...).
    pub state: String,
    /// Transport (`usb`, `wifi`, `tailscale`, `tunnel`, `simulator`, `wda`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    /// iOS version string when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ios_version: Option<String>,
    /// Driver source (`native` or `wda`).
    pub driver: String,
}

/// Diagnostic summary returned by [`IosNativeBackend::doctor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IosDoctorStatus {
    /// Whether the backend is ready to drive an iOS device.
    pub ok: bool,
    /// Driver name (`native` or `wda`).
    pub driver: String,
    /// Human-readable status summary.
    pub detail: String,
    /// Optional remediation hint when not ready.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

/// Request forwarded to [`IosNativeBackend::cdp`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IosCdpRequest {
    /// Subcommand (`tabs`, `ws`, `eval`, or `url`).
    pub action: String,
    /// Optional expression (for `eval`) or target URL (for `url`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arg: Option<String>,
    /// Optional tab identifier or 0-based index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
    /// Optional local port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

/// Mapped native iOS action for a `phone press <key>` input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IosPressAction {
    /// Hardware button dispatched via [`Session::press_button`].
    Button(Button),
    /// Keyboard key dispatched via [`Session::press_key`].
    Key(&'static str),
}

/// Unified native iOS control contract implemented by native iOS 27 drivers and WDA adapters.
pub trait IosNativeBackend {
    /// Lists discoverable iOS devices (USB, Wi-Fi, Tailscale, tunnel, or simulator).
    ///
    /// # Errors
    ///
    /// Returns an error description when device discovery fails.
    fn list_devices(&self) -> Result<Vec<IosDeviceInfo>, String>;

    /// Reports driver readiness and actionable setup diagnostics.
    fn doctor(&self) -> IosDoctorStatus;

    /// Reports driver readiness scoped to an optional device UDID.
    fn doctor_for(&self, _device: Option<&str>) -> IosDoctorStatus {
        self.doctor()
    }

    /// Captures the current accessibility tree and screen bounds.
    ///
    /// # Errors
    ///
    /// Returns an error description when capturing the UI tree fails.
    fn snapshot(&mut self, device: Option<&str>) -> Result<RawScreen, String>;

    /// Taps a screen coordinate in points.
    ///
    /// # Errors
    ///
    /// Returns an error description on driver failure.
    fn tap(&mut self, device: Option<&str>, point: Point) -> Result<(), String>;

    /// Types text into the focused field, optionally clearing existing contents first.
    ///
    /// # Errors
    ///
    /// Returns an error description on driver failure.
    fn type_text(&mut self, device: Option<&str>, text: &str, clear: bool) -> Result<(), String>;

    /// Swipes from `start` to `end` over `duration_ms` milliseconds.
    ///
    /// # Errors
    ///
    /// Returns an error description on driver failure.
    fn swipe(
        &mut self,
        device: Option<&str>,
        start: Point,
        end: Point,
        duration_ms: u32,
    ) -> Result<(), String>;

    /// Presses a named key (`home`, `enter`, `backspace`, `tab`, `escape`, arrow keys,
    /// `volume-up`, `volume-down`, `power`).
    ///
    /// # Errors
    ///
    /// Returns an error description on unsupported key or driver failure.
    fn press_key(&mut self, device: Option<&str>, key: &str) -> Result<(), String>;

    /// Launches an app by alias or bundle identifier, or opens a URL.
    ///
    /// # Errors
    ///
    /// Returns an error description on driver failure.
    fn open_app(&mut self, device: Option<&str>, app_or_url: &str) -> Result<(), String>;

    /// Captures a PNG screenshot and returns raw PNG bytes.
    ///
    /// # Errors
    ///
    /// Returns an error description on driver failure.
    fn screenshot(&mut self, device: Option<&str>) -> Result<Vec<u8>, String>;

    /// Runs a Web Inspector / CDP inspection subcommand (`tabs`, `ws`, `eval`, `url`).
    ///
    /// # Errors
    ///
    /// Returns an error description when CDP/Web Inspector is unavailable or fails.
    fn cdp(&mut self, device: Option<&str>, request: &IosCdpRequest) -> Result<Value, String>;
}

/// Maps a common iOS app alias (such as `settings`, `notes`, or `app-store`) to its bundle ID.
#[must_use]
pub fn ios_app_alias(name: &str) -> Option<&'static str> {
    let lower = name.trim().to_ascii_lowercase();
    IOS_APP_ALIASES
        .iter()
        .find_map(|(alias, bundle)| (*alias == lower).then_some(*bundle))
}

/// Resolves an iOS `open` target (alias, catalog app name, raw bundle ID, or URL).
#[must_use]
pub fn resolve_ios_app_target(target: &str) -> String {
    let trimmed = target.trim();
    if is_url_target(trimmed) {
        return trimmed.to_string();
    }
    if let Some(bundle) = ios_app_alias(trimmed) {
        return bundle.to_string();
    }
    if let Some(bundle) = app_id_for(trimmed, Platform::Ios) {
        return bundle.to_string();
    }
    trimmed.to_string()
}

/// Maps a CLI press key name into a native iOS hardware button or keyboard key action.
///
/// # Errors
///
/// Returns an error description if the key is unsupported on native iOS.
pub fn map_ios_press_action(key: &str) -> Result<IosPressAction, String> {
    match key.trim().to_ascii_lowercase().as_str() {
        "home" => Ok(IosPressAction::Button(Button::Home)),
        "volume-up" | "volume_up" | "vol-up" | "volup" => {
            Ok(IosPressAction::Button(Button::VolumeUp))
        }
        "volume-down" | "volume_down" | "vol-down" | "voldown" => {
            Ok(IosPressAction::Button(Button::VolumeDown))
        }
        "power" | "lock" => Ok(IosPressAction::Button(Button::Lock)),
        "enter" | "return" | "search" => Ok(IosPressAction::Key("enter")),
        "backspace" | "delete" | "del" => Ok(IosPressAction::Key("backspace")),
        "tab" => Ok(IosPressAction::Key("tab")),
        "escape" | "esc" => Ok(IosPressAction::Key("escape")),
        "up" | "arrow-up" | "arrow_up" | "arrowup" => Ok(IosPressAction::Key("up")),
        "down" | "arrow-down" | "arrow_down" | "arrowdown" => Ok(IosPressAction::Key("down")),
        "left" | "arrow-left" | "arrow_left" | "arrowleft" => Ok(IosPressAction::Key("left")),
        "right" | "arrow-right" | "arrow_right" | "arrowright" => Ok(IosPressAction::Key("right")),
        "back" => Err(
            "iOS has no hardware back button; tap an in-app Back button by ref or swipe right from the left edge"
                .to_string(),
        ),
        "recent" | "recents" | "app_switcher" | "app-switcher" => Err(
            "app switcher key is not supported on native iOS; use `phone press home` or `phone open <app>`"
                .to_string(),
        ),
        other => Err(format!("unsupported iOS key \"{other}\"")),
    }
}

/// Converts a single [`lusor_ios_native::DeviceEntry`] into [`IosDeviceInfo`].
#[must_use]
pub fn ios_device_from_entry(entry: &DeviceEntry) -> IosDeviceInfo {
    let transport = match &entry.connection {
        DeviceConnection::Usb => "usb".to_string(),
        DeviceConnection::Network { .. } => "wifi".to_string(),
        DeviceConnection::Unknown { description } if !description.is_empty() => description.clone(),
        DeviceConnection::Unknown { .. } => "unknown".to_string(),
    };
    IosDeviceInfo {
        id: entry.udid.clone(),
        name: None,
        state: "device".to_string(),
        transport: Some(transport),
        ios_version: None,
        driver: "native".to_string(),
    }
}

/// Converts and deduplicates [`DeviceEntry`] rows by UDID, preferring USB over Wi-Fi.
#[must_use]
pub fn ios_devices_from_entries(entries: &[DeviceEntry]) -> Vec<IosDeviceInfo> {
    let mut deduped: Vec<IosDeviceInfo> = Vec::with_capacity(entries.len());
    for entry in entries {
        let info = ios_device_from_entry(entry);
        if let Some(existing) = deduped.iter_mut().find(|d| same_udid(&d.id, &info.id)) {
            if entry.is_usb() && existing.transport.as_deref() != Some("usb") {
                *existing = info;
            }
        } else {
            deduped.push(info);
        }
    }
    deduped
}

/// Converts a [`lusor_ios_native::DoctorReport`] into [`IosDoctorStatus`].
#[must_use]
pub fn ios_doctor_from_report(report: &DoctorReport) -> IosDoctorStatus {
    if !report.usbmuxd_reachable {
        return IosDoctorStatus {
            ok: false,
            driver: "native".to_string(),
            detail: format!("built-in iOS 27+ driver active; {}", report.summary),
            fix: Some(
                "Start usbmuxd (built-in on macOS; `usbmuxd` service on Linux; Apple Mobile Device Service on Windows), or pass --wda-url <url>."
                    .to_string(),
            ),
        };
    }

    if report.devices.is_empty() {
        return IosDoctorStatus {
            ok: false,
            driver: "native".to_string(),
            detail: format!("built-in iOS 27+ driver active; {}", report.summary),
            fix: Some(
                "Connect an iOS 27+ iPhone over USB, Wi-Fi, or Tailscale, or pass --wda-url <url>."
                    .to_string(),
            ),
        };
    }

    let device_notes: Vec<String> = report
        .devices
        .iter()
        .map(|d| {
            let label = d
                .device_name
                .as_deref()
                .or(d.model.as_deref())
                .unwrap_or(&d.udid);
            let ver = d.ios_version.as_deref().unwrap_or("unknown");
            let transport = match &d.connection {
                DeviceConnection::Usb => "usb",
                DeviceConnection::Network { .. } => "wifi",
                DeviceConnection::Unknown { .. } => "unknown",
            };
            format!("{label} (iOS {ver}, {transport})")
        })
        .collect();

    let detail = format!(
        "built-in iOS 27+ driver: {} [{}]",
        report.summary,
        device_notes.join("; ")
    );

    let fix = if report.ready {
        None
    } else {
        let mut issues: Vec<String> = Vec::new();
        for dev in &report.devices {
            for issue in &dev.issues {
                if !issues.contains(issue) {
                    issues.push(issue.clone());
                }
            }
        }
        if issues.is_empty() {
            Some(
                "Verify pairing and Developer Mode on your iPhone, then rerun `phone doctor ios`."
                    .to_string(),
            )
        } else {
            Some(issues.join(" "))
        }
    };

    IosDoctorStatus {
        ok: report.ready,
        driver: "native".to_string(),
        detail,
        fix,
    }
}

/// Converts a [`WebTarget`] into the JSON tab shape emitted by `phone cdp tabs`.
#[must_use]
pub fn web_target_to_tab_json(target: &WebTarget) -> Value {
    json!({
        "id": target.target_id(),
        "appId": target.app_id,
        "bundleId": target.app_bundle_id,
        "appName": target.app_name,
        "pageId": target.page_id,
        "title": target.title,
        "url": target.url,
        "type": target.target_type,
        "inspectable": target.is_inspectable(),
    })
}

/// Selects a [`WebTarget`] by exact `<appId>:<pageId>`, 0-based index, `pageId`, or Safari default.
///
/// # Errors
///
/// Returns an error if no inspectable target exists or `selector` matches none.
pub fn select_web_target<'a>(
    targets: &'a [WebTarget],
    selector: Option<&str>,
) -> Result<&'a WebTarget, String> {
    let inspectable: Vec<&WebTarget> = targets.iter().filter(|t| t.is_inspectable()).collect();
    if inspectable.is_empty() {
        return Err(
            "no inspectable Safari or WebView tabs found; open a page and enable Settings > Apps > Safari > Advanced > Web Inspector"
                .to_string(),
        );
    }

    if let Some(sel) = selector {
        if let Some(found) = inspectable.iter().find(|t| t.target_id() == sel) {
            return Ok(found);
        }
        if let Ok(idx) = sel.parse::<usize>() {
            if let Some(found) = inspectable.get(idx) {
                return Ok(found);
            }
        }
        if let Ok(page_id) = sel.parse::<u64>() {
            if let Some(found) = inspectable.iter().find(|t| t.page_id == page_id) {
                return Ok(found);
            }
        }
        return Err(format!("tab \"{sel}\" not found; run `phone cdp tabs`"));
    }

    if let Some(safari) = select_safari_target(targets) {
        return Ok(safari);
    }
    Ok(inspectable
        .iter()
        .copied()
        .find(|t| t.uses_target_routing())
        .unwrap_or(inspectable[0]))
}

fn select_safari_target(targets: &[WebTarget]) -> Option<&WebTarget> {
    targets
        .iter()
        .find(|t| {
            t.is_inspectable()
                && t.app_bundle_id == "com.apple.mobilesafari"
                && t.uses_target_routing()
                && !t.url.is_empty()
        })
        .or_else(|| {
            targets
                .iter()
                .find(|t| t.is_inspectable() && t.app_bundle_id == "com.apple.mobilesafari")
        })
}

/// Extracts the JS result value from a `WebKit` Inspector `Runtime.evaluate` reply frame.
///
/// # Errors
///
/// Returns an error if the page threw a JavaScript exception.
pub fn extract_webinspector_eval_value(message: &Value) -> Result<Value, String> {
    let result = message.get("result").unwrap_or(message);
    if let Some(exc) = result.get("exceptionDetails") {
        return Err(format!("JavaScript exception: {exc}"));
    }
    if result.get("wasThrown").and_then(Value::as_bool) == Some(true) {
        let desc = result
            .pointer("/result/description")
            .or_else(|| result.pointer("/result/value"))
            .and_then(Value::as_str)
            .map_or_else(|| result.to_string(), ToString::to_string);
        return Err(format!("JavaScript exception: {desc}"));
    }
    if let Some(val) = result.pointer("/result/value") {
        return Ok(val.clone());
    }
    if let Some(desc) = result
        .pointer("/result/description")
        .and_then(Value::as_str)
    {
        return Ok(Value::String(desc.to_string()));
    }
    Ok(Value::Null)
}

struct ActiveNativeSession {
    requested_udid: Option<String>,
    session: Session,
    webinspector: Option<WebInspectorClient>,
}

impl ActiveNativeSession {
    fn close_all(mut self) -> impl std::future::Future<Output = ()> {
        if let Some(client) = self.webinspector.take() {
            client.close();
        }
        self.session.close()
    }
}

/// Built-in in-process zero-Xcode iOS 27+ driver backed directly by `lusor-ios-native`.
pub struct InProcessIosNativeDriver {
    rt: tokio::runtime::Runtime,
    session: Option<ActiveNativeSession>,
}

impl fmt::Debug for InProcessIosNativeDriver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InProcessIosNativeDriver")
            .field("connected", &self.session.is_some())
            .field(
                "udid",
                &self.session.as_ref().map(|s| s.session.phone.udid.as_str()),
            )
            .finish_non_exhaustive()
    }
}

impl Drop for InProcessIosNativeDriver {
    fn drop(&mut self) {
        if let Some(active) = self.session.take() {
            self.rt.block_on(active.close_all());
        }
    }
}

impl InProcessIosNativeDriver {
    /// Creates a new in-process native iOS 27+ driver with a dedicated Tokio runtime.
    ///
    /// # Errors
    ///
    /// Returns an error if the Tokio runtime cannot be initialized.
    pub fn new() -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|err| format!("failed to initialize iOS async runtime: {err}"))?;
        Ok(Self { rt, session: None })
    }

    /// Long-presses a screen coordinate in points for `duration_ms` milliseconds.
    ///
    /// # Errors
    ///
    /// Returns an error description on connect or HID failure.
    pub fn long_press(
        &mut self,
        device: Option<&str>,
        point: Point,
        duration_ms: u32,
    ) -> Result<(), String> {
        let session = ensure_native_session(&self.rt, &mut self.session, device)?;
        self.rt
            .block_on(session.long_press(f64::from(point.x), f64::from(point.y), duration_ms))
            .map_err(|e| e.to_string())
    }
}

fn ensure_active_session<'a>(
    rt: &tokio::runtime::Runtime,
    slot: &'a mut Option<ActiveNativeSession>,
    device: Option<&str>,
) -> Result<&'a mut ActiveNativeSession, String> {
    let reuse = slot.as_ref().is_some_and(|active| {
        if !active.session.tunnel_alive() {
            return false;
        }
        match device {
            Some(want) => {
                same_udid(&active.session.phone.udid, want)
                    || active
                        .requested_udid
                        .as_deref()
                        .is_some_and(|req| same_udid(req, want))
            }
            None => active.requested_udid.is_none(),
        }
    });

    if !reuse {
        if let Some(old) = slot.take() {
            rt.block_on(old.close_all());
        }
        let mut opts = ConnectOptions::system();
        opts.udid = device.map(ToString::to_string);
        let session = rt
            .block_on(lusor_ios_native::connect(opts))
            .map_err(|e| e.to_string())?;
        *slot = Some(ActiveNativeSession {
            requested_udid: device.map(ToString::to_string),
            session,
            webinspector: None,
        });
    }

    slot.as_mut()
        .ok_or_else(|| "iOS native session unavailable".to_string())
}

fn ensure_native_session<'a>(
    rt: &tokio::runtime::Runtime,
    slot: &'a mut Option<ActiveNativeSession>,
    device: Option<&str>,
) -> Result<&'a mut Session, String> {
    ensure_active_session(rt, slot, device).map(|active| &mut active.session)
}

impl IosNativeBackend for InProcessIosNativeDriver {
    fn list_devices(&self) -> Result<Vec<IosDeviceInfo>, String> {
        let entries = self
            .rt
            .block_on(lusor_ios_native::list_devices())
            .map_err(|e| e.to_string())?;
        Ok(ios_devices_from_entries(&entries))
    }

    fn doctor(&self) -> IosDoctorStatus {
        self.doctor_for(None)
    }

    fn doctor_for(&self, device: Option<&str>) -> IosDoctorStatus {
        let report = self.rt.block_on(lusor_ios_native::doctor(device));
        ios_doctor_from_report(&report)
    }

    fn snapshot(&mut self, device: Option<&str>) -> Result<RawScreen, String> {
        let session = ensure_native_session(&self.rt, &mut self.session, device)?;
        let raw = self
            .rt
            .block_on(session.snapshot(false, None))
            .map_err(|e| e.to_string())?;
        let (w, h) = session.phone.points();
        let fallback_size = points_to_screen_size(w, h);
        let _guard = self.rt.enter();
        let front_bundle = session
            .front_reader()
            .front_app()
            .ok()
            .flatten()
            .map(|app| app.bundle_id);
        parse_native_snapshot_json(&raw, fallback_size, front_bundle.as_deref())
    }

    fn tap(&mut self, device: Option<&str>, point: Point) -> Result<(), String> {
        let session = ensure_native_session(&self.rt, &mut self.session, device)?;
        self.rt
            .block_on(session.tap(f64::from(point.x), f64::from(point.y)))
            .map_err(|e| e.to_string())
    }

    fn type_text(&mut self, device: Option<&str>, text: &str, clear: bool) -> Result<(), String> {
        let session = ensure_native_session(&self.rt, &mut self.session, device)?;
        self.rt
            .block_on(session.type_text(text, clear, None))
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn swipe(
        &mut self,
        device: Option<&str>,
        start: Point,
        end: Point,
        duration_ms: u32,
    ) -> Result<(), String> {
        let session = ensure_native_session(&self.rt, &mut self.session, device)?;
        let opts = SwipeOpts {
            duration_ms: Some(f64::from(duration_ms)),
            ..SwipeOpts::default()
        };
        self.rt
            .block_on(session.swipe(
                f64::from(start.x),
                f64::from(start.y),
                f64::from(end.x),
                f64::from(end.y),
                opts,
            ))
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn press_key(&mut self, device: Option<&str>, key: &str) -> Result<(), String> {
        let action = map_ios_press_action(key)?;
        let session = ensure_native_session(&self.rt, &mut self.session, device)?;
        match action {
            IosPressAction::Button(button) => self
                .rt
                .block_on(session.press_button(button))
                .map_err(|e| e.to_string()),
            IosPressAction::Key(name) => self
                .rt
                .block_on(session.press_key(name))
                .map(|_| ())
                .map_err(|e| e.to_string()),
        }
    }

    fn open_app(&mut self, device: Option<&str>, app_or_url: &str) -> Result<(), String> {
        let resolved = resolve_ios_app_target(app_or_url);
        let active = ensure_active_session(&self.rt, &mut self.session, device)?;
        if is_url_target(&resolved) {
            return self.rt.block_on(open_ios_url(active, &resolved));
        }
        self.rt
            .block_on(active.session.open_app(&resolved))
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn screenshot(&mut self, device: Option<&str>) -> Result<Vec<u8>, String> {
        let session = ensure_native_session(&self.rt, &mut self.session, device)?;
        self.rt
            .block_on(session.screenshot())
            .map_err(|e| e.to_string())
    }

    fn cdp(&mut self, device: Option<&str>, request: &IosCdpRequest) -> Result<Value, String> {
        let active = ensure_active_session(&self.rt, &mut self.session, device)?;
        self.rt
            .block_on(run_native_webinspector_cdp(active, request))
    }
}

/// Builds a `Runtime.evaluate` expression that navigates Safari/WKWebView safely.
///
/// iOS 27 `WebKit` Inspector rejects `Page.navigate` with `-32601`, so URL navigation
/// runs via `window.location.href` with a JSON-escaped URL literal.
pub(crate) fn build_webinspector_navigate_expression(url: &str) -> Result<String, String> {
    let encoded = serde_json::to_string(url).map_err(|e| format!("failed to encode URL: {e}"))?;
    Ok(format!("window.location.href = {encoded}; {encoded}"))
}

async fn ensure_webinspector_client(
    active: &mut ActiveNativeSession,
) -> Result<&WebInspectorClient, String> {
    let alive = active
        .webinspector
        .as_ref()
        .is_some_and(|client| !client.is_closed());
    if !alive {
        if let Some(old) = active.webinspector.take() {
            old.close();
        }
        let client = active.session.cdp().await.map_err(|e| e.to_string())?;
        active.webinspector = Some(client);
    }
    active
        .webinspector
        .as_ref()
        .ok_or_else(|| "webinspector client unavailable".to_string())
}

async fn navigate_webinspector_url(
    client: &WebInspectorClient,
    target: &WebTarget,
    url: &str,
) -> Result<Value, String> {
    let expr = build_webinspector_navigate_expression(url)?;
    let raw = send_webinspector_command(
        client,
        target,
        "Runtime.evaluate",
        json!({
            "expression": expr,
            "returnByValue": true,
        }),
    )
    .await?;
    let _ = extract_webinspector_eval_value(&raw)?;
    Ok(raw)
}

async fn open_ios_url(active: &mut ActiveNativeSession, url: &str) -> Result<(), String> {
    if url.contains('\0') || url.chars().any(char::is_control) {
        return Err("URL contains invalid control characters".to_string());
    }
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(format!(
            "native iOS open supports app aliases, bundle IDs, and http(s):// URLs (got \"{url}\")"
        ));
    }

    active
        .session
        .open_app("com.apple.mobilesafari")
        .await
        .map_err(|e| e.to_string())?;

    let Ok(client) = ensure_webinspector_client(active).await else {
        return Ok(());
    };

    let mut targets = client.list_targets().await.unwrap_or_default();
    if select_safari_target(&targets).is_none() {
        tokio::time::sleep(SAFARI_LAUNCH_SETTLE).await;
        targets = client.list_targets().await.unwrap_or_default();
    }

    let outcome = if let Some(target) = select_safari_target(&targets) {
        navigate_webinspector_url(client, target, url)
            .await
            .map(|_| ())
    } else {
        Ok(())
    };
    if outcome.is_err()
        && active
            .webinspector
            .as_ref()
            .is_some_and(WebInspectorClient::is_closed)
    {
        if let Some(old) = active.webinspector.take() {
            old.close();
        }
    }
    outcome
}

async fn run_native_webinspector_cdp(
    active: &mut ActiveNativeSession,
    request: &IosCdpRequest,
) -> Result<Value, String> {
    if request.action == "ws" {
        return Err(
            "iOS WebInspector runs directly over the CoreDevice RSD tunnel without a WebSocket port; use `phone cdp tabs`, `phone cdp eval`, or `phone cdp url`"
                .to_string(),
        );
    }

    let udid = active.session.phone.udid.clone();
    let client = ensure_webinspector_client(active).await?;
    let outcome = execute_webinspector_request(client, &udid, request).await;
    if outcome.is_err()
        && active
            .webinspector
            .as_ref()
            .is_some_and(WebInspectorClient::is_closed)
    {
        if let Some(old) = active.webinspector.take() {
            old.close();
        }
    }
    outcome
}

async fn execute_webinspector_request(
    client: &WebInspectorClient,
    udid: &str,
    request: &IosCdpRequest,
) -> Result<Value, String> {
    let targets = client.list_targets().await.map_err(|e| e.to_string())?;
    match request.action.as_str() {
        "tabs" => {
            let tabs: Vec<Value> = targets
                .iter()
                .filter(|t| t.is_inspectable())
                .map(web_target_to_tab_json)
                .collect();
            Ok(json!({
                "mode": "local",
                "platform": "ios",
                "device": udid,
                "tabs": tabs,
            }))
        }
        "eval" => {
            let expr = request
                .arg
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "cdp eval requires a JavaScript expression".to_string())?;
            let target = select_web_target(&targets, request.tab.as_deref())?;
            let raw = send_webinspector_command(
                client,
                target,
                "Runtime.evaluate",
                json!({
                    "expression": expr,
                    "returnByValue": true,
                    "awaitPromise": true,
                }),
            )
            .await?;
            let value = extract_webinspector_eval_value(&raw)?;
            Ok(json!({
                "action": "eval",
                "tabId": target.target_id(),
                "value": value,
                "raw": raw,
            }))
        }
        "url" => {
            let target = select_web_target(&targets, request.tab.as_deref())?;
            if let Some(new_url) = request.arg.as_deref() {
                if new_url.contains('\0') || new_url.chars().any(char::is_control) {
                    return Err("URL contains invalid control characters".to_string());
                }
                let res = navigate_webinspector_url(client, target, new_url).await?;
                Ok(json!({
                    "action": "url",
                    "tabId": target.target_id(),
                    "url": new_url,
                    "result": res,
                }))
            } else {
                Ok(json!({
                    "action": "url",
                    "tabId": target.target_id(),
                    "title": target.title,
                    "url": target.url,
                }))
            }
        }
        other => Err(format!("unsupported iOS cdp action \"{other}\"")),
    }
}

async fn send_webinspector_command(
    client: &WebInspectorClient,
    target: &WebTarget,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    let (sender_key, mut rx) = client
        .attach_target(&target.app_id, target.page_id)
        .await
        .map_err(|e| format!("webinspector attach: {e}"))?;

    let result =
        send_webinspector_attached(client, target, &sender_key, &mut rx, method, params).await;

    let _ = client
        .detach_target(&target.app_id, target.page_id, &sender_key)
        .await;
    result
}

async fn send_webinspector_attached(
    client: &WebInspectorClient,
    target: &WebTarget,
    sender_key: &str,
    rx: &mut tokio::sync::mpsc::Receiver<Vec<u8>>,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    let mut webkit_target_id: Option<String> = None;

    if target.uses_target_routing() {
        let wait_until = Instant::now() + WEBINSPECTOR_TARGET_WAIT;
        while webkit_target_id.is_none() {
            let Some(remaining) = wait_until.checked_duration_since(Instant::now()) else {
                break;
            };
            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Some(bytes)) => {
                    if let Ok(TargetFrame::TargetCreated {
                        target_id,
                        target_type,
                        is_provisional,
                        ..
                    }) = parse_target_frame(&bytes)
                    {
                        if (target_type == "page" || target_type.is_empty())
                            && (!is_provisional || webkit_target_id.is_none())
                        {
                            webkit_target_id = Some(target_id);
                        }
                    }
                }
                Ok(None) => {
                    return Err("webinspector target stream closed before ready".to_string())
                }
                Err(_) => break,
            }
        }
    }

    let inner_id = 1u64;
    let outer_id = 1001u64;
    let inner = json!({ "id": inner_id, "method": method, "params": params }).to_string();
    let (wire, sent_outer_id) = match webkit_target_id.as_deref() {
        Some(tid) => (wrap_target_message(outer_id, tid, &inner), Some(outer_id)),
        None => (inner.into_bytes(), None),
    };

    client
        .send_json(&target.app_id, target.page_id, sender_key, &wire)
        .await
        .map_err(|e| format!("{method} send failed: {e}"))?;

    let deadline = Instant::now() + WEBINSPECTOR_CMD_TIMEOUT;
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(format!("{method} timed out"));
        };
        let bytes = tokio::time::timeout(remaining, rx.recv())
            .await
            .map_err(|_| format!("{method} timed out"))?
            .ok_or_else(|| format!("{method}: webinspector target closed"))?;

        match parse_target_frame(&bytes).map_err(|e| e.to_string())? {
            TargetFrame::TargetCreated {
                target_id,
                target_type,
                ..
            } if target_type == "page" && webkit_target_id.is_none() => {
                webkit_target_id = Some(target_id);
            }
            TargetFrame::ProvisionalCommitted { new_target_id, .. } => {
                webkit_target_id = Some(new_target_id);
            }
            TargetFrame::DispatchedMessage { message, .. } => {
                if message.get("id").and_then(Value::as_u64) == Some(inner_id) {
                    if let Some(err) = message.get("error") {
                        return Err(format!("{method} error: {err}"));
                    }
                    return Ok(message);
                }
            }
            TargetFrame::Direct(message) => {
                let msg_id = message.get("id").and_then(Value::as_u64);
                if sent_outer_id.is_some() && msg_id == sent_outer_id {
                    if let Some(err) = message.get("error") {
                        return Err(format!("{method} target envelope error: {err}"));
                    }
                    continue;
                }
                if msg_id == Some(inner_id) {
                    if let Some(err) = message.get("error") {
                        return Err(format!("{method} error: {err}"));
                    }
                    return Ok(message);
                }
            }
            TargetFrame::TargetDestroyed { .. } | TargetFrame::TargetCreated { .. } => {}
        }
    }
}

thread_local! {
    static SCOPED_IOS_DRIVER: RefCell<Option<Rc<RefCell<InProcessIosNativeDriver>>>> =
        const { RefCell::new(None) };
}

/// RAII guard that keeps one in-process [`InProcessIosNativeDriver`] alive across
/// multiple commands on the current thread (used by `phone mcp` so `CoreDevice` tunnels
/// and `WebInspectorClient` stay hot across consecutive tool calls, then close cleanly on drop).
pub struct IosNativeSessionScope {
    active: bool,
}

impl IosNativeSessionScope {
    /// Starts a scoped in-process native iOS driver reuse window on the current thread.
    ///
    /// When `PHONE_IOS_DRIVER_BIN` is set or a scope is already active, returns an inert guard.
    #[must_use]
    pub fn enter() -> Self {
        if ExternalIosDriver::from_env().is_some() {
            return Self { active: false };
        }
        let already_active = SCOPED_IOS_DRIVER.with(|slot| slot.borrow().is_some());
        if already_active {
            return Self { active: false };
        }
        match InProcessIosNativeDriver::new() {
            Ok(driver) => {
                let shared = Rc::new(RefCell::new(driver));
                SCOPED_IOS_DRIVER.with(|slot| {
                    *slot.borrow_mut() = Some(shared);
                });
                Self { active: true }
            }
            Err(_) => Self { active: false },
        }
    }
}

impl Drop for IosNativeSessionScope {
    fn drop(&mut self) {
        if self.active {
            let driver = SCOPED_IOS_DRIVER.with(|slot| slot.borrow_mut().take());
            drop(driver);
        }
    }
}

/// Resolved native iOS 27+ driver (in-process by default, or external when
/// `PHONE_IOS_DRIVER_BIN` is set).
#[derive(Debug)]
pub enum NativeIosDriver {
    /// Built-in in-process `lusor-ios-native` driver (owned by a single CLI invocation).
    InProcess(Box<InProcessIosNativeDriver>),
    /// Scoped shared in-process `lusor-ios-native` driver (reused across `phone mcp` calls).
    SharedInProcess(Rc<RefCell<InProcessIosNativeDriver>>),
    /// External driver binary configured via `PHONE_IOS_DRIVER_BIN`.
    External(ExternalIosDriver),
}

impl NativeIosDriver {
    /// Resolves the active native iOS driver.
    ///
    /// Uses `PHONE_IOS_DRIVER_BIN` when set to an existing file, reuses the active
    /// [`IosNativeSessionScope`] driver when inside `phone mcp`, and defaults to a fresh
    /// [`InProcessIosNativeDriver`] otherwise.
    ///
    /// # Errors
    ///
    /// Returns an error if the built-in driver runtime fails to initialize.
    pub fn discover() -> Result<Self, String> {
        if let Some(ext) = ExternalIosDriver::from_env() {
            return Ok(Self::External(ext));
        }
        if let Some(shared) = SCOPED_IOS_DRIVER.with(|slot| slot.borrow().clone()) {
            return Ok(Self::SharedInProcess(shared));
        }
        InProcessIosNativeDriver::new().map(|driver| Self::InProcess(Box::new(driver)))
    }
}

fn borrow_shared_driver(
    shared: &Rc<RefCell<InProcessIosNativeDriver>>,
) -> Result<RefMut<'_, InProcessIosNativeDriver>, String> {
    shared
        .try_borrow_mut()
        .map_err(|_| "iOS native driver is already in use".to_string())
}

impl IosNativeBackend for NativeIosDriver {
    fn list_devices(&self) -> Result<Vec<IosDeviceInfo>, String> {
        match self {
            Self::InProcess(d) => d.list_devices(),
            Self::SharedInProcess(shared) => borrow_shared_driver(shared)?.list_devices(),
            Self::External(d) => d.list_devices(),
        }
    }

    fn doctor(&self) -> IosDoctorStatus {
        match self {
            Self::InProcess(d) => d.doctor(),
            Self::SharedInProcess(shared) => match borrow_shared_driver(shared) {
                Ok(d) => d.doctor(),
                Err(msg) => IosDoctorStatus {
                    ok: false,
                    driver: "native".to_string(),
                    detail: msg,
                    fix: None,
                },
            },
            Self::External(d) => d.doctor(),
        }
    }

    fn doctor_for(&self, device: Option<&str>) -> IosDoctorStatus {
        match self {
            Self::InProcess(d) => d.doctor_for(device),
            Self::SharedInProcess(shared) => match borrow_shared_driver(shared) {
                Ok(d) => d.doctor_for(device),
                Err(msg) => IosDoctorStatus {
                    ok: false,
                    driver: "native".to_string(),
                    detail: msg,
                    fix: None,
                },
            },
            Self::External(d) => d.doctor_for(device),
        }
    }

    fn snapshot(&mut self, device: Option<&str>) -> Result<RawScreen, String> {
        match self {
            Self::InProcess(d) => d.snapshot(device),
            Self::SharedInProcess(shared) => borrow_shared_driver(shared)?.snapshot(device),
            Self::External(d) => d.snapshot(device),
        }
    }

    fn tap(&mut self, device: Option<&str>, point: Point) -> Result<(), String> {
        match self {
            Self::InProcess(d) => d.tap(device, point),
            Self::SharedInProcess(shared) => borrow_shared_driver(shared)?.tap(device, point),
            Self::External(d) => d.tap(device, point),
        }
    }

    fn type_text(&mut self, device: Option<&str>, text: &str, clear: bool) -> Result<(), String> {
        match self {
            Self::InProcess(d) => d.type_text(device, text, clear),
            Self::SharedInProcess(shared) => {
                borrow_shared_driver(shared)?.type_text(device, text, clear)
            }
            Self::External(d) => d.type_text(device, text, clear),
        }
    }

    fn swipe(
        &mut self,
        device: Option<&str>,
        start: Point,
        end: Point,
        duration_ms: u32,
    ) -> Result<(), String> {
        match self {
            Self::InProcess(d) => d.swipe(device, start, end, duration_ms),
            Self::SharedInProcess(shared) => {
                borrow_shared_driver(shared)?.swipe(device, start, end, duration_ms)
            }
            Self::External(d) => d.swipe(device, start, end, duration_ms),
        }
    }

    fn press_key(&mut self, device: Option<&str>, key: &str) -> Result<(), String> {
        match self {
            Self::InProcess(d) => d.press_key(device, key),
            Self::SharedInProcess(shared) => borrow_shared_driver(shared)?.press_key(device, key),
            Self::External(d) => d.press_key(device, key),
        }
    }

    fn open_app(&mut self, device: Option<&str>, app_or_url: &str) -> Result<(), String> {
        match self {
            Self::InProcess(d) => d.open_app(device, app_or_url),
            Self::SharedInProcess(shared) => {
                borrow_shared_driver(shared)?.open_app(device, app_or_url)
            }
            Self::External(d) => d.open_app(device, app_or_url),
        }
    }

    fn screenshot(&mut self, device: Option<&str>) -> Result<Vec<u8>, String> {
        match self {
            Self::InProcess(d) => d.screenshot(device),
            Self::SharedInProcess(shared) => borrow_shared_driver(shared)?.screenshot(device),
            Self::External(d) => d.screenshot(device),
        }
    }

    fn cdp(&mut self, device: Option<&str>, request: &IosCdpRequest) -> Result<Value, String> {
        match self {
            Self::InProcess(d) => d.cdp(device, request),
            Self::SharedInProcess(shared) => borrow_shared_driver(shared)?.cdp(device, request),
            Self::External(d) => d.cdp(device, request),
        }
    }
}

/// Finds an executable binary by name on `PATH`.
#[must_use]
pub fn find_executable_on_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

/// External binary adapter delegating [`IosNativeBackend`] calls to `PHONE_IOS_DRIVER_BIN`
/// (or an explicit binary path).
#[derive(Debug, Clone)]
pub struct ExternalIosDriver {
    bin_path: PathBuf,
}

impl ExternalIosDriver {
    /// Creates an adapter pointing at a specific binary path.
    #[must_use]
    pub fn new(bin_path: PathBuf) -> Self {
        Self { bin_path }
    }

    /// Discovers an external iOS driver override exclusively from `PHONE_IOS_DRIVER_BIN`.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        let raw = std::env::var("PHONE_IOS_DRIVER_BIN").ok()?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let candidate = PathBuf::from(trimmed);
        candidate.is_file().then(|| Self::new(candidate))
    }

    /// Discovers an external iOS driver via `PHONE_IOS_DRIVER_BIN` or `phone-ios` on `PATH`.
    #[must_use]
    pub fn discover() -> Option<Self> {
        Self::from_env().or_else(|| find_executable_on_path("phone-ios").map(Self::new))
    }

    /// Returns the resolved binary path.
    #[must_use]
    pub fn bin_path(&self) -> &std::path::Path {
        &self.bin_path
    }

    fn run_json(&self, device: Option<&str>, args: &[&str]) -> Result<Value, String> {
        let mut cmd = Command::new(&self.bin_path);
        cmd.arg("--json");
        if let Some(dev) = device {
            cmd.args(["--device", dev]);
        }
        cmd.args(args);

        let output = cmd.output().map_err(|err| {
            format!(
                "failed to spawn iOS native driver {}: {err}",
                self.bin_path.display()
            )
        })?;
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

        if !output.status.success() {
            if let Ok(parsed) = serde_json::from_str::<Value>(&stdout) {
                if let Some(msg) = parsed.get("error").and_then(Value::as_str) {
                    return Err(msg.to_string());
                }
            }
            let detail = if !stderr.is_empty() {
                stderr
            } else if !stdout.is_empty() {
                stdout
            } else {
                format!("exited with status {}", output.status)
            };
            return Err(format!("iOS native driver error: {detail}"));
        }

        if stdout.is_empty() {
            return Ok(json!({ "ok": true }));
        }
        serde_json::from_str(&stdout)
            .map_err(|err| format!("invalid JSON from iOS native driver: {err}"))
    }
}

impl IosNativeBackend for ExternalIosDriver {
    fn list_devices(&self) -> Result<Vec<IosDeviceInfo>, String> {
        let val = self.run_json(None, &["devices"])?;
        let arr = val
            .get("devices")
            .and_then(Value::as_array)
            .or_else(|| val.as_array())
            .cloned()
            .unwrap_or_default();
        let mut devices = Vec::with_capacity(arr.len());
        for item in arr {
            let Some(id) = item
                .get("id")
                .or_else(|| item.get("udid"))
                .or_else(|| item.get("serial"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            devices.push(IosDeviceInfo {
                id: id.to_string(),
                name: item
                    .get("name")
                    .or_else(|| item.get("model"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                state: item
                    .get("state")
                    .and_then(Value::as_str)
                    .unwrap_or("device")
                    .to_string(),
                transport: item
                    .get("transport")
                    .or_else(|| item.get("connection"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                ios_version: item
                    .get("iosVersion")
                    .or_else(|| item.get("ios_version"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                driver: "native".to_string(),
            });
        }
        Ok(devices)
    }

    fn doctor(&self) -> IosDoctorStatus {
        self.doctor_for(None)
    }

    fn doctor_for(&self, device: Option<&str>) -> IosDoctorStatus {
        match self.run_json(device, &["doctor"]) {
            Ok(val) => {
                let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(true);
                let detail = val
                    .get("detail")
                    .or_else(|| val.get("summary"))
                    .and_then(Value::as_str)
                    .map_or_else(
                        || format!("native driver found at {}", self.bin_path.display()),
                        ToString::to_string,
                    );
                let fix = val
                    .get("fix")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                IosDoctorStatus {
                    ok,
                    driver: "native".to_string(),
                    detail,
                    fix,
                }
            }
            Err(err) => IosDoctorStatus {
                ok: false,
                driver: "native".to_string(),
                detail: err,
                fix: Some(
                    "Verify your iPhone pairing over USB, Wi-Fi, or Tailscale and rerun `phone doctor ios`."
                        .to_string(),
                ),
            },
        }
    }

    fn snapshot(&mut self, device: Option<&str>) -> Result<RawScreen, String> {
        let val = self.run_json(device, &["snapshot"])?;
        parse_raw_screen_json(&val)
    }

    fn tap(&mut self, device: Option<&str>, point: Point) -> Result<(), String> {
        let xs = point.x.to_string();
        let ys = point.y.to_string();
        self.run_json(device, &["tap", &xs, &ys])?;
        Ok(())
    }

    fn type_text(&mut self, device: Option<&str>, text: &str, clear: bool) -> Result<(), String> {
        let mut args = vec!["type", text];
        if clear {
            args.push("--clear");
        }
        self.run_json(device, &args)?;
        Ok(())
    }

    fn swipe(
        &mut self,
        device: Option<&str>,
        start: Point,
        end: Point,
        duration_ms: u32,
    ) -> Result<(), String> {
        let x1 = start.x.to_string();
        let y1 = start.y.to_string();
        let x2 = end.x.to_string();
        let y2 = end.y.to_string();
        let ms = duration_ms.to_string();
        self.run_json(device, &["swipe", &x1, &y1, &x2, &y2, "--ms", &ms])?;
        Ok(())
    }

    fn press_key(&mut self, device: Option<&str>, key: &str) -> Result<(), String> {
        self.run_json(device, &["press", key])?;
        Ok(())
    }

    fn open_app(&mut self, device: Option<&str>, app_or_url: &str) -> Result<(), String> {
        self.run_json(device, &["open", app_or_url])?;
        Ok(())
    }

    fn screenshot(&mut self, device: Option<&str>) -> Result<Vec<u8>, String> {
        let val = self.run_json(device, &["screenshot", "--base64"])?;
        let b64 = val
            .get("base64")
            .or_else(|| val.get("data"))
            .or_else(|| val.get("screenshot"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                "iOS native driver screenshot response missing base64 data".to_string()
            })?;
        let stripped = b64.strip_prefix("data:image/png;base64,").unwrap_or(b64);
        decode_base64(stripped)
    }

    fn cdp(&mut self, device: Option<&str>, request: &IosCdpRequest) -> Result<Value, String> {
        let mut args: Vec<String> = vec!["cdp".to_string(), request.action.clone()];
        if let Some(arg) = &request.arg {
            args.push(arg.clone());
        }
        if let Some(tab) = &request.tab {
            args.push("--tab".to_string());
            args.push(tab.clone());
        }
        if let Some(port) = request.port {
            args.push("--port".to_string());
            args.push(port.to_string());
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        self.run_json(device, &refs)
    }
}

/// Parses a JSON screen payload returned by an external or in-process native iOS driver into
/// [`RawScreen`].
///
/// # Errors
///
/// Returns an error if the JSON payload omits both `elements` and `a11y_tree`.
pub fn parse_raw_screen_json(val: &Value) -> Result<RawScreen, String> {
    parse_native_snapshot_json(val, None, None)
}

/// Parses a native iOS `/state` or snapshot JSON payload into [`RawScreen`], applying optional
/// fallback screen dimensions and foreground app bundle identifier.
///
/// # Errors
///
/// Returns an error if the payload omits both `elements` and `a11y_tree`.
pub fn parse_native_snapshot_json(
    val: &Value,
    fallback_size: Option<ScreenSize>,
    fallback_app: Option<&str>,
) -> Result<RawScreen, String> {
    let root = val
        .get("screen")
        .filter(|v| v.get("elements").is_some() || v.get("a11y_tree").is_some())
        .unwrap_or(val);

    let size = root
        .pointer("/device_context/screen_bounds")
        .or_else(|| root.get("size"))
        .or_else(|| root.get("screen"))
        .and_then(parse_screen_size_json)
        .or(fallback_size);

    let app = root
        .pointer("/phone_state/packageName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| fallback_app.filter(|s| !s.is_empty()))
        .or_else(|| {
            root.pointer("/phone_state/currentApp")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            root.get("app")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .map(ToString::to_string);

    if let Some(elems_val) = root.get("elements").and_then(Value::as_array) {
        let mut elements = Vec::with_capacity(elems_val.len());
        for item in elems_val {
            let el: InteractElement = serde_json::from_value(item.clone())
                .map_err(|err| format!("invalid element in iOS snapshot: {err}"))?;
            elements.push(el);
        }
        return Ok(RawScreen {
            size,
            app,
            elements,
            formatted: root
                .get("formatted")
                .and_then(Value::as_str)
                .map(ToString::to_string),
        });
    }

    if let Some(tree) = root.get("a11y_tree").and_then(Value::as_str) {
        return Ok(RawScreen {
            size,
            app,
            elements: parse_wda_a11y_tree(tree),
            formatted: Some(tree.to_string()),
        });
    }

    Err("iOS native driver snapshot response missing `elements` or `a11y_tree`".to_string())
}

fn parse_screen_size_json(val: &Value) -> Option<ScreenSize> {
    let w = val.get("width")?.as_f64()?;
    let h = val.get("height")?.as_f64()?;
    points_to_screen_size(w, h)
}

fn points_to_screen_size(w: f64, h: f64) -> Option<ScreenSize> {
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some(ScreenSize::new(w.round() as u32, h.round() as u32))
}

/// Resolves the configured WDA URL from explicit flag, `PHONE_WDA_URL`, `LUSOR_WDA_URL`, or default.
///
/// # Errors
///
/// Returns an error string if an explicit or env URL fails WDA URL validation.
pub fn resolve_wda_url(explicit: Option<&str>) -> Result<String, String> {
    if let Some(raw) = explicit {
        return normalize_wda_url(raw).map_err(|e| e.to_string());
    }
    for env_key in ["PHONE_WDA_URL", "LUSOR_WDA_URL"] {
        if let Ok(raw) = std::env::var(env_key) {
            if !raw.trim().is_empty() {
                return normalize_wda_url(&raw).map_err(|e| format!("{env_key}: {e}"));
            }
        }
    }
    Ok(DEFAULT_WDA_URL.to_string())
}

/// Probes a `WebDriverAgent` URL with a short timeout, returning `Some` only when ready.
#[must_use]
pub fn probe_wda_ready(url: &str) -> Option<WdaStatus> {
    let client = WdaClient::with_timeout(url, WDA_PROBE_TIMEOUT).ok()?;
    let status = client.status().ok()?;
    status.ready.then_some(status)
}

/// [`IosNativeBackend`] implementation backed by `lusor_drivers::WdaClient`.
#[derive(Debug)]
pub struct WdaIosAdapter {
    url: String,
    client: WdaClient,
}

impl WdaIosAdapter {
    /// Creates a WDA adapter targeting `wda_url`.
    ///
    /// # Errors
    ///
    /// Returns an error if `wda_url` is invalid or rejected by WDA safety checks.
    pub fn new(wda_url: &str) -> Result<Self, String> {
        let normalized = normalize_wda_url(wda_url).map_err(|e| e.to_string())?;
        let client = WdaClient::new(&normalized).map_err(|e| e.to_string())?;
        Ok(Self {
            url: normalized,
            client,
        })
    }

    /// Returns the normalized WDA base URL.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Borrows the underlying [`WdaClient`].
    #[must_use]
    pub const fn client(&self) -> &WdaClient {
        &self.client
    }
}

impl IosNativeBackend for WdaIosAdapter {
    fn list_devices(&self) -> Result<Vec<IosDeviceInfo>, String> {
        let Some(status) = probe_wda_ready(&self.url) else {
            return Ok(Vec::new());
        };
        Ok(vec![IosDeviceInfo {
            id: status.udid.unwrap_or_else(|| self.url.clone()),
            name: status.model,
            state: "device".to_string(),
            transport: Some("wda".to_string()),
            ios_version: status.ios_version,
            driver: "wda".to_string(),
        }])
    }

    fn doctor(&self) -> IosDoctorStatus {
        match probe_wda_ready(&self.url) {
            Some(status) => {
                let model = status.model.as_deref().unwrap_or("iPhone");
                let ver = status.ios_version.as_deref().unwrap_or("unknown");
                IosDoctorStatus {
                    ok: true,
                    driver: "wda".to_string(),
                    detail: format!("WebDriverAgent ready at {} ({model}, iOS {ver})", self.url),
                    fix: None,
                }
            }
            None => IosDoctorStatus {
                ok: false,
                driver: "wda".to_string(),
                detail: format!("WebDriverAgent did not respond at {}", self.url),
                fix: Some(
                    "Connect an iPhone over a CoreDevice tunnel, SSH loopback forward, USB iproxy, or iOS Simulator and pass --wda-url <url>, or use the built-in zero-Xcode iOS 27+ driver."
                        .to_string(),
                ),
            },
        }
    }

    fn snapshot(&mut self, _device: Option<&str>) -> Result<RawScreen, String> {
        let state = self.client.state().map_err(|e| e.to_string())?;
        let elements = parse_wda_a11y_tree(&state.a11y_tree);
        Ok(RawScreen {
            size: state.screen_bounds,
            app: state.app,
            elements,
            formatted: Some(state.a11y_tree),
        })
    }

    fn tap(&mut self, _device: Option<&str>, point: Point) -> Result<(), String> {
        self.client
            .tap(point.x, point.y)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn type_text(&mut self, _device: Option<&str>, text: &str, clear: bool) -> Result<(), String> {
        self.client
            .type_text(text, clear)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn swipe(
        &mut self,
        _device: Option<&str>,
        start: Point,
        end: Point,
        duration_ms: u32,
    ) -> Result<(), String> {
        self.client
            .swipe(start.x, start.y, end.x, end.y, duration_ms)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn press_key(&mut self, _device: Option<&str>, key: &str) -> Result<(), String> {
        let mapped = match key {
            "recent" => "app_switcher",
            "volume-up" => "volume_up",
            "volume-down" => "volume_down",
            "power" => "lock",
            other => other,
        };
        self.client
            .press_key(mapped)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn open_app(&mut self, _device: Option<&str>, app_or_url: &str) -> Result<(), String> {
        let resolved = resolve_ios_app_target(app_or_url);
        if is_url_target(&resolved) {
            let agent = ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(WDA_SCREENSHOT_TIMEOUT))
                .build()
                .new_agent();
            let endpoint = format!("{}/url", self.url.trim_end_matches('/'));
            let mut resp = agent
                .post(&endpoint)
                .send_json(json!({ "url": resolved }))
                .map_err(|e| format!("WDA open URL failed: {e}"))?;
            let status = resp.status().as_u16();
            if !(200..300).contains(&status) {
                let body = resp.body_mut().read_to_string().unwrap_or_default();
                return Err(format!("WDA open URL returned HTTP {status}: {body}"));
            }
            return Ok(());
        }
        self.client
            .launch_app(&resolved)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn screenshot(&mut self, _device: Option<&str>) -> Result<Vec<u8>, String> {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(WDA_SCREENSHOT_TIMEOUT))
            .build()
            .new_agent();
        let endpoint = format!("{}/screenshot", self.url.trim_end_matches('/'));
        let mut resp = agent
            .get(&endpoint)
            .call()
            .map_err(|e| format!("WDA screenshot failed: {e}"))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let body = resp.body_mut().read_to_string().unwrap_or_default();
            return Err(format!("WDA screenshot returned HTTP {status}: {body}"));
        }
        let is_png = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("image/png"));
        let raw = resp
            .body_mut()
            .read_to_vec()
            .map_err(|e| format!("failed to read WDA screenshot body: {e}"))?;
        if is_png || raw.starts_with(&[0x89, b'P', b'N', b'G']) {
            return Ok(raw);
        }
        let parsed: Value = serde_json::from_slice(&raw)
            .map_err(|e| format!("invalid WDA screenshot JSON: {e}"))?;
        let b64 = parsed
            .get("value")
            .or_else(|| parsed.get("screenshot"))
            .or_else(|| parsed.get("data"))
            .and_then(Value::as_str)
            .ok_or_else(|| "WDA screenshot JSON missing base64 value".to_string())?;
        decode_base64(b64.strip_prefix("data:image/png;base64,").unwrap_or(b64))
    }

    fn cdp(&mut self, _device: Option<&str>, _request: &IosCdpRequest) -> Result<Value, String> {
        Err(
            "WebDriverAgent does not expose WebInspector CDP; remove --wda-url to use the built-in iOS 27+ WebInspector driver"
                .to_string(),
        )
    }
}
