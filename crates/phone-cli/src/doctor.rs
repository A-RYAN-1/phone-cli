//! `phone doctor [ios|android|cloud]` diagnostics.
//!
//! Local diagnostics (`doctor`, `doctor ios`, `doctor android`) make zero cloud network
//! requests. Cloud authentication is checked only when `doctor cloud` or `--cloud` is passed.

use std::fmt::Write as _;

use lusor_drivers::adb::{
    adb_recovery_steps, classify_apple_device, AdbClient, AdbError, DeviceOs, FormFactor,
};
use lusor_drivers::wda::WdaStatus;
use lusor_ios_native::same_udid;
use serde::Serialize;
use serde_json::json;

use crate::backend::resolve_local_device_id;
use crate::cli::{DoctorTarget, GlobalOptions, VERSION};
use crate::cloud::{
    fetch_cloud_devices, load_cloud_api_key, resolve_cloud_api_url, CloudConfig, CLOUD_SIGNUP_URL,
};
use crate::ios_native::{
    find_executable_on_path, probe_wda_ready, resolve_wda_url, IosNativeBackend, NativeIosDriver,
    WdaIosAdapter,
};
use crate::output::{CliError, CommandOutput, EXIT_OK, EXIT_RUNTIME};
use crate::vphone::{
    discover_vphone_devices, probe_vphone_endpoint, resolve_explicit_vphone_endpoint,
    validate_vphone_http_url, VPHONE_API_URL_ENV,
};
use crate::wda::{list_active_managed_wda, list_booted_simulators, SimulatorDevice};

/// Status of an individual diagnostic check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    /// Check passed.
    Ok,
    /// Optional or partial issue.
    Warn,
    /// Required check failed.
    Fail,
}

impl CheckStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Fail => "fail",
        }
    }
}

/// One diagnostic check item returned by `phone doctor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorCheck {
    /// Machine-readable check identifier.
    pub id: String,
    /// Check outcome (`ok`, `warn`, `fail`).
    pub status: CheckStatus,
    /// Human-readable status summary.
    pub detail: String,
    /// Optional actionable fix hint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

/// Executes `phone doctor [ios|android|cloud]`.
///
/// # Errors
///
/// Returns [`CliError`] if explicit flags such as `--wda-url` or `LUSOR_API_URL` are invalid.
pub fn run_doctor(global: &GlobalOptions, target: DoctorTarget) -> Result<CommandOutput, CliError> {
    let check_android =
        matches!(target, DoctorTarget::All | DoctorTarget::Android) && !global.cloud;
    let check_ios = matches!(target, DoctorTarget::All | DoctorTarget::Ios) && !global.cloud;
    let check_cloud = matches!(target, DoctorTarget::Cloud) || global.cloud;

    let mut checks: Vec<DoctorCheck> = Vec::new();
    let mut android_ready = false;
    let mut ios_ready = false;
    let mut cloud_ready = false;

    if check_android {
        let (ok, android_checks) = run_android_checks();
        android_ready = ok;
        checks.extend(android_checks);
    }

    if check_ios {
        let (ok, ios_checks) = run_ios_checks(
            global.wda_url.as_deref(),
            global.vphone_sock.as_deref(),
            global.vphone_url.as_deref(),
            global.device.as_deref(),
        )?;
        ios_ready = ok;
        checks.extend(ios_checks);
    }

    if check_cloud {
        let (ok, cloud_checks) = run_cloud_checks()?;
        cloud_ready = ok;
        checks.extend(cloud_checks);
    }

    let ok = match target {
        DoctorTarget::Android => android_ready,
        DoctorTarget::Ios => ios_ready,
        DoctorTarget::Cloud => cloud_ready,
        DoctorTarget::All if global.cloud => cloud_ready,
        DoctorTarget::All => android_ready || ios_ready,
    };

    let summary = if ok {
        match target {
            DoctorTarget::Cloud => "Lusor Cloud is ready.".to_string(),
            DoctorTarget::Ios => "iOS local driver is ready.".to_string(),
            DoctorTarget::Android => "Android adb driver is ready.".to_string(),
            DoctorTarget::All if global.cloud => "Lusor Cloud is ready.".to_string(),
            DoctorTarget::All => {
                "Ready for local phone control (zero LLM API key required).".to_string()
            }
        }
    } else if check_cloud {
        format!("Lusor Cloud is not ready. Get an API key at {CLOUD_SIGNUP_URL}")
    } else {
        "No ready local phone found. Connect an iPhone (USB, Wi-Fi, Tailscale, or WDA tunnel), start a local vphone-cli 3.x virtual device, connect Android (Wi-Fi, USB, or emulator), or use --cloud."
            .to_string()
    };

    let mut text = String::new();
    for check in &checks {
        let _ = writeln!(
            text,
            "[{}] {}: {}",
            check.status.as_str(),
            check.id,
            check.detail
        );
        if let Some(fix) = &check.fix {
            let _ = writeln!(text, "     fix: {fix}");
        }
    }
    let _ = write!(text, "{summary}");

    let exit_code = if ok { EXIT_OK } else { EXIT_RUNTIME };
    Ok(CommandOutput::ok(
        text,
        json!({
            "ok": ok,
            "version": VERSION,
            "platform": std::env::consts::OS,
            "summary": summary,
            "ready": {
                "android": android_ready,
                "ios": ios_ready,
                "cloud": cloud_ready,
            },
            "checks": checks,
        }),
    )
    .with_exit_code(exit_code))
}

fn run_android_checks() -> (bool, Vec<DoctorCheck>) {
    let mut checks = Vec::new();
    if find_executable_on_path("adb").is_none() {
        checks.push(DoctorCheck {
            id: "android.adb".to_string(),
            status: CheckStatus::Warn,
            detail: "adb not found on PATH".to_string(),
            fix: Some("Install Android Platform Tools (`brew install android-platform-tools` or system package manager).".to_string()),
        });
        return (false, checks);
    }

    match AdbClient::global().list_devices_detailed() {
        Ok(devices) => {
            let ready: Vec<_> = devices.iter().filter(|d| d.state.is_authorized()).collect();
            let ready_count = ready.len();
            if ready_count > 0 {
                let labels: Vec<String> = ready
                    .iter()
                    .take(3)
                    .filter_map(|d| {
                        let name = d
                            .model
                            .as_deref()
                            .or(d.device.as_deref())
                            .unwrap_or(&d.serial);
                        match (d.form_factor, d.device_os) {
                            (Some(ff), Some(os)) => Some(format!("{name} [{ff}/{os}]")),
                            (Some(ff), None) => Some(format!("{name} [{ff}]")),
                            (None, Some(os)) => Some(format!("{name} [{os}]")),
                            (None, None) => None,
                        }
                    })
                    .collect();
                let detail = if labels.is_empty() {
                    format!("{ready_count} authorized Android device(s) connected")
                } else {
                    let suffix = if ready_count > 3 {
                        format!(", +{} more", ready_count - 3)
                    } else {
                        String::new()
                    };
                    format!(
                        "{ready_count} authorized Android device(s) connected ({}{})",
                        labels.join(", "),
                        suffix
                    )
                };
                checks.push(DoctorCheck {
                    id: "android.devices".to_string(),
                    status: CheckStatus::Ok,
                    detail,
                    fix: None,
                });
                (true, checks)
            } else {
                let steps = adb_recovery_steps(&devices);
                let fix = if steps.is_empty() {
                    "Connect an Android phone over Wi-Fi (`adb connect`), USB, or launch an Android Emulator.".to_string()
                } else {
                    steps.join(" ")
                };
                checks.push(DoctorCheck {
                    id: "android.devices".to_string(),
                    status: CheckStatus::Warn,
                    detail: if devices.is_empty() {
                        "adb is installed, but no Android devices are connected".to_string()
                    } else {
                        format!(
                            "{} Android device(s) detected, none authorized yet",
                            devices.len()
                        )
                    },
                    fix: Some(fix),
                });
                (false, checks)
            }
        }
        Err(AdbError::NotFound) => {
            checks.push(DoctorCheck {
                id: "android.adb".to_string(),
                status: CheckStatus::Warn,
                detail: "adb not found on PATH".to_string(),
                fix: Some("Install Android Platform Tools.".to_string()),
            });
            (false, checks)
        }
        Err(err) => {
            checks.push(DoctorCheck {
                id: "android.adb".to_string(),
                status: CheckStatus::Fail,
                detail: format!("adb error: {err}"),
                fix: Some("Run `adb start-server` and retry `phone doctor android`.".to_string()),
            });
            (false, checks)
        }
    }
}

/// Builds the `ios.simulator` diagnostic check when one or more iOS Simulators are booted.
#[must_use]
pub fn build_simulator_doctor_check(
    booted: &[SimulatorDevice],
    wda_ready: Option<&WdaStatus>,
    managed_sim_udid: Option<&str>,
) -> Option<DoctorCheck> {
    if booted.is_empty() {
        return None;
    }
    let names: Vec<String> = booted
        .iter()
        .take(3)
        .map(|s| format!("{} ({})", s.name, s.runtime))
        .collect();
    let suffix = if booted.len() > 3 {
        format!(", +{} more", booted.len() - 3)
    } else {
        String::new()
    };
    let served = wda_ready.is_some_and(|st| {
        managed_sim_udid.is_some_and(|u| booted.iter().any(|sim| same_udid(&sim.udid, u)))
            || st
                .udid
                .as_deref()
                .is_some_and(|u| booted.iter().any(|sim| same_udid(&sim.udid, u)))
            || st
                .model
                .as_deref()
                .is_some_and(|m| m.to_ascii_lowercase().contains("simulator"))
    });
    if served {
        Some(DoctorCheck {
            id: "ios.simulator".to_string(),
            status: CheckStatus::Ok,
            detail: format!(
                "{} booted iOS Simulator(s) ({}{}); WebDriverAgent ready",
                booted.len(),
                names.join(", "),
                suffix
            ),
            fix: None,
        })
    } else {
        Some(DoctorCheck {
            id: "ios.simulator".to_string(),
            status: CheckStatus::Warn,
            detail: format!(
                "{} booted iOS Simulator(s) detected ({}{})",
                booted.len(),
                names.join(", "),
                suffix
            ),
            fix: Some(
                "Run `phone wda start --simulator` to auto-build and launch WebDriverAgent for a booted iOS Simulator."
                    .to_string(),
            ),
        })
    }
}

fn run_ios_checks(
    explicit_wda: Option<&str>,
    explicit_vphone_sock: Option<&str>,
    explicit_vphone_url: Option<&str>,
    explicit_device: Option<&str>,
) -> Result<(bool, Vec<DoctorCheck>), CliError> {
    let mut checks = Vec::new();
    let mut ios_ready = false;

    let explicit_vphone =
        resolve_explicit_vphone_endpoint(explicit_vphone_sock, explicit_vphone_url)
            .map_err(|e| CliError::bad_request("bad_request", e))?;

    let resolved_device = match explicit_device {
        Some(raw) => Some(resolve_local_device_id(
            raw,
            Some(lusor_format::Platform::Ios),
        )?),
        None => None,
    };

    match NativeIosDriver::discover() {
        Ok(driver) => {
            let status = driver.doctor_for(resolved_device.as_deref());
            if status.ok {
                ios_ready = true;
            }
            checks.push(DoctorCheck {
                id: "ios.native".to_string(),
                status: if status.ok {
                    CheckStatus::Ok
                } else {
                    CheckStatus::Warn
                },
                detail: status.detail,
                fix: status.fix,
            });
        }
        Err(err) => {
            checks.push(DoctorCheck {
                id: "ios.native".to_string(),
                status: CheckStatus::Fail,
                detail: err,
                fix: Some(
                    "Rerun `phone doctor ios` or pass --wda-url <url> for WebDriverAgent."
                        .to_string(),
                ),
            });
        }
    }

    let mut wda_url =
        resolve_wda_url(explicit_wda).map_err(|e| CliError::bad_request("bad_request", e))?;
    let mut active_wda_status = probe_wda_ready(&wda_url);
    let mut managed_sim_udid: Option<String> = None;

    if explicit_wda.is_none() {
        let managed = list_active_managed_wda();
        if let Some(found) = managed.iter().find(|st| st.wda_url == wda_url) {
            if found.mode == "simulator" {
                managed_sim_udid = Some(found.udid.clone());
            }
        }
        if active_wda_status.is_none() {
            for st in managed {
                if let Some(probed) = probe_wda_ready(&st.wda_url) {
                    wda_url = st.wda_url;
                    if st.mode == "simulator" {
                        managed_sim_udid = Some(st.udid);
                    }
                    active_wda_status = Some(probed);
                    break;
                }
            }
        }
    }

    if let Ok(adapter) = WdaIosAdapter::new(&wda_url) {
        let status = adapter.doctor();
        if status.ok {
            ios_ready = true;
        }
        checks.push(DoctorCheck {
            id: "ios.wda".to_string(),
            status: if status.ok {
                CheckStatus::Ok
            } else {
                CheckStatus::Warn
            },
            detail: status.detail,
            fix: status.fix,
        });
    }

    let booted_sims = list_booted_simulators();
    if let Some(sim_check) = build_simulator_doctor_check(
        &booted_sims,
        active_wda_status.as_ref(),
        managed_sim_udid.as_deref(),
    ) {
        checks.push(sim_check);
    }

    let (vphone_ready, vphone_checks) = run_vphone_doctor_checks(explicit_vphone.as_ref());
    if vphone_ready {
        ios_ready = true;
    }
    checks.extend(vphone_checks);

    Ok((ios_ready, checks))
}

fn classify_vphone_info(info: &crate::vphone::VphoneDeviceInfo) -> (FormFactor, DeviceOs) {
    classify_apple_device(
        info.model.as_deref(),
        info.device_type.as_deref(),
        None,
        info.name.as_deref().or(info.vm_name.as_deref()),
    )
    .unwrap_or((FormFactor::Phone, DeviceOs::Ios))
}

fn run_vphone_doctor_checks(
    explicit_vphone: Option<&crate::vphone::VphoneEndpoint>,
) -> (bool, Vec<DoctorCheck>) {
    let mut checks = Vec::new();
    if let Some(endpoint) = explicit_vphone {
        return match probe_vphone_endpoint(endpoint, None) {
            Ok(info) => {
                let label = info
                    .name
                    .as_deref()
                    .or(info.vm_name.as_deref())
                    .unwrap_or(&info.id);
                let (ff, os) = classify_vphone_info(&info);
                checks.push(DoctorCheck {
                    id: "ios.vphone".to_string(),
                    status: CheckStatus::Ok,
                    detail: format!(
                        "local vphone ready: {} ({}, [{ff}/{os}], {})",
                        label,
                        info.id,
                        info.transport()
                    ),
                    fix: None,
                });
                (true, checks)
            }
            Err(err) => {
                checks.push(DoctorCheck {
                    id: "ios.vphone".to_string(),
                    status: CheckStatus::Fail,
                    detail: format!("vphone endpoint {} failed: {err}", endpoint.display_target()),
                    fix: Some(
                        "Ensure the local vphone-cli 3.x VM is running and its socket or loopback HTTP API is active."
                            .to_string(),
                    ),
                });
                (false, checks)
            }
        };
    }

    if let Ok(raw_env_url) = std::env::var(VPHONE_API_URL_ENV) {
        let trimmed = raw_env_url.trim();
        if !trimmed.is_empty() {
            if let Err(err) = validate_vphone_http_url(trimmed) {
                checks.push(DoctorCheck {
                    id: "ios.vphone".to_string(),
                    status: CheckStatus::Fail,
                    detail: format!("{VPHONE_API_URL_ENV} rejected: {err}"),
                    fix: Some(
                        "Point VPHONE_API_URL to a loopback http://127.0.0.1:<port> endpoint."
                            .to_string(),
                    ),
                });
            }
        }
    }
    let vphones = discover_vphone_devices();
    if vphones.is_empty() {
        return (false, checks);
    }

    let labels: Vec<String> = vphones
        .iter()
        .take(3)
        .map(|v| {
            let display = v.name.as_deref().unwrap_or(&v.id);
            let (ff, os) = classify_vphone_info(v);
            if let Some(ver) = v.ios_version.as_deref() {
                format!(
                    "{display} ({} {ver}, {ff}, {})",
                    os.display_label(),
                    v.transport()
                )
            } else {
                format!("{display} ([{ff}/{os}], {})", v.transport())
            }
        })
        .collect();
    let suffix = if vphones.len() > 3 {
        format!(", +{} more", vphones.len() - 3)
    } else {
        String::new()
    };
    checks.push(DoctorCheck {
        id: "ios.vphone".to_string(),
        status: CheckStatus::Ok,
        detail: format!(
            "{} local vphone-cli 3.x device(s) ready ({}{})",
            vphones.len(),
            labels.join(", "),
            suffix
        ),
        fix: None,
    });
    (true, checks)
}

fn run_cloud_checks() -> Result<(bool, Vec<DoctorCheck>), CliError> {
    let api_url = resolve_cloud_api_url()?;
    let Some(api_key) = load_cloud_api_key() else {
        return Ok((
            false,
            vec![DoctorCheck {
                id: "cloud.auth".to_string(),
                status: CheckStatus::Fail,
                detail: "LUSOR_API_KEY is not configured".to_string(),
                fix: Some(format!(
                    "Create an API key at {CLOUD_SIGNUP_URL} and export LUSOR_API_KEY=<key> (or save apiKey in ~/.lusor/config.json)."
                )),
            }],
        ));
    };

    let cfg = CloudConfig { api_url, api_key };
    match fetch_cloud_devices(&cfg) {
        Ok(devices) => {
            let connected = devices.iter().filter(|d| d.state == "connected").count();
            Ok((
                true,
                vec![DoctorCheck {
                    id: "cloud.auth".to_string(),
                    status: CheckStatus::Ok,
                    detail: format!(
                        "authenticated against {} ({} cloud phone(s), {} connected)",
                        cfg.api_url,
                        devices.len(),
                        connected
                    ),
                    fix: None,
                }],
            ))
        }
        Err(err) => Ok((
            false,
            vec![DoctorCheck {
                id: "cloud.auth".to_string(),
                status: CheckStatus::Fail,
                detail: err.message,
                fix: Some(format!("Verify LUSOR_API_KEY at {CLOUD_SIGNUP_URL}")),
            }],
        )),
    }
}
