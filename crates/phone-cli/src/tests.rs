//! Comprehensive unit tests for `phone-cli`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread;

use lusor_drivers::interact::{
    Frame, InteractBackend, InteractElement, InteractEngine, Point, RawScreen, Selector, Target,
};
use lusor_drivers::uiautomator::ScreenSize;
use lusor_format::Platform;
use serde_json::{json, Value};

use crate::backend::{
    adb_open_url_args, execute_engine_open, execute_engine_press, execute_engine_scroll,
    execute_engine_snapshot, execute_engine_swipe, execute_engine_tap, execute_engine_type,
    is_url_target, resolve_app_target, scroll_points_for_direction, single_quote_sh,
    swipe_points_for_direction,
};
use crate::cdp::{cdp_ws_call, fetch_devtools_tabs, probe_devtools_ws_url};
use crate::cli::{
    parse_args, CdpAction, Command, Direction, DoctorTarget, GlobalOptions, SkillAction,
    SkillAgent, SkillScope, SwipeSpec, TapSpec, TypeSpec,
};
use crate::cloud::{
    build_cloud_interact_body, build_cloud_open_action, build_cloud_press_action,
    build_cloud_tap_action, build_cloud_type_actions, parse_cloud_snapshot_output,
    validate_cloud_api_url,
};
use crate::ios_native::{
    extract_webinspector_eval_value, ios_devices_from_entries, ios_doctor_from_report,
    map_ios_press_action, parse_native_snapshot_json, parse_raw_screen_json,
    resolve_ios_app_target, select_web_target, web_target_to_tab_json, InProcessIosNativeDriver,
    IosPressAction,
};
use crate::mcp::{handle_jsonrpc_line, mcp_tool_definitions};
use crate::output::{
    decode_base64, encode_base64, format_snapshot_compact, snapshot_to_json, CommandOutput,
};
use crate::session::{
    default_session_key, load_session_optional, save_session, PersistedSession, SessionLockGuard,
};
use crate::skill::{
    load_skill_markdown_from, resolve_install_path, run_skill, write_skill_bundle,
    BUILTIN_SIBLING_DOCS, BUILTIN_SKILL_MD,
};

fn s(slice: &[&str]) -> Vec<String> {
    slice.iter().map(|v| (*v).to_string()).collect()
}

#[derive(Debug, Default)]
struct MockBackend {
    platform: Option<Platform>,
    reads: usize,
    taps: Vec<Point>,
    typed: Vec<(String, bool)>,
    swipes: Vec<(Point, Point, u32)>,
    keys: Vec<String>,
    opened: Vec<String>,
    screen_elements: Vec<InteractElement>,
    app_name: String,
}

impl MockBackend {
    fn sample_android() -> Self {
        Self {
            platform: Some(Platform::Android),
            app_name: "com.android.settings".to_string(),
            screen_elements: vec![
                InteractElement {
                    r#ref: None,
                    frame: [0, 0, 1080, 120],
                    text: Some("Settings".to_string()),
                    desc: None,
                    id: Some("com.android.settings:id/title".to_string()),
                    class: "android.widget.TextView".to_string(),
                    value: None,
                    range: None,
                    checked: None,
                    selected: None,
                    disabled: None,
                },
                InteractElement {
                    r#ref: None,
                    frame: [40, 200, 1000, 120],
                    text: Some("Network & internet".to_string()),
                    desc: None,
                    id: Some("com.android.settings:id/network".to_string()),
                    class: "android.widget.Button".to_string(),
                    value: None,
                    range: None,
                    checked: None,
                    selected: None,
                    disabled: None,
                },
                InteractElement {
                    r#ref: None,
                    frame: [40, 360, 1000, 120],
                    text: Some("Search settings".to_string()),
                    desc: Some("Search".to_string()),
                    id: Some("com.android.settings:id/search_box".to_string()),
                    class: "android.widget.EditText".to_string(),
                    value: None,
                    range: None,
                    checked: None,
                    selected: None,
                    disabled: None,
                },
            ],
            ..Self::default()
        }
    }
}

impl InteractBackend for MockBackend {
    fn platform(&self) -> Platform {
        self.platform.unwrap_or(Platform::Android)
    }

    fn read_screen(&mut self) -> Result<RawScreen, String> {
        self.reads += 1;
        Ok(RawScreen {
            size: Some(ScreenSize::new(1080, 2400)),
            app: Some(self.app_name.clone()),
            elements: self.screen_elements.clone(),
            formatted: None,
        })
    }

    fn tap(&mut self, point: Point) -> Result<(), String> {
        self.taps.push(point);
        Ok(())
    }

    fn type_text(&mut self, text: &str, clear: bool) -> Result<(), String> {
        self.typed.push((text.to_string(), clear));
        Ok(())
    }

    fn set_value(&mut self, _frame: Frame, _value: &str) -> Result<(), String> {
        Ok(())
    }

    fn swipe(&mut self, start: Point, end: Point, duration_ms: u32) -> Result<(), String> {
        self.swipes.push((start, end, duration_ms));
        Ok(())
    }

    fn key(&mut self, key: Option<&str>, _key_code: Option<u32>) -> Result<(), String> {
        self.keys.push(key.unwrap_or("").to_string());
        Ok(())
    }

    fn back(&mut self) -> Result<(), String> {
        self.keys.push("back".to_string());
        Ok(())
    }

    fn home(&mut self) -> Result<(), String> {
        self.keys.push("home".to_string());
        Ok(())
    }

    fn recent(&mut self) -> Result<(), String> {
        self.keys.push("recent".to_string());
        Ok(())
    }

    fn open_app(&mut self, app: &str, _activity: Option<&str>) -> Result<(), String> {
        self.opened.push(app.to_string());
        Ok(())
    }
}

#[test]
fn parses_global_flags_anywhere_in_argv() {
    let parsed = parse_args(&s(&[
        "--json",
        "tap",
        "e2",
        "--seq",
        "3",
        "-d",
        "emulator-5554",
        "--platform=android",
        "--cloud",
        "--id",
        "my-sess",
    ]))
    .expect("parse");

    assert!(parsed.global.json);
    assert!(parsed.global.cloud);
    assert_eq!(parsed.global.device.as_deref(), Some("emulator-5554"));
    assert_eq!(parsed.global.platform, Some(Platform::Android));
    assert_eq!(parsed.global.session.as_deref(), Some("my-sess"));
    assert_eq!(
        parsed.command,
        Command::Tap(TapSpec {
            target: Target::Ref {
                r#ref: "e2".to_string(),
                seq: Some(3),
            }
        })
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn parses_all_thirteen_verbs_and_aliases() {
    assert_eq!(
        parse_args(&s(&["devices"])).expect("devices").command,
        Command::Devices
    );
    assert_eq!(
        parse_args(&s(&["doctor", "cloud"]))
            .expect("doctor")
            .command,
        Command::Doctor(DoctorTarget::Cloud)
    );
    assert_eq!(
        parse_args(&s(&["tree", "-i"])).expect("tree").command,
        Command::Snapshot { interactive: true }
    );
    assert_eq!(
        parse_args(&s(&["tap", "120", "340"]))
            .expect("tap xy")
            .command,
        Command::Tap(TapSpec {
            target: Target::Coords(Point { x: 120, y: 340 })
        })
    );
    assert_eq!(
        parse_args(&s(&["tap", "--text", "Allow", "--index", "1"]))
            .expect("tap text")
            .command,
        Command::Tap(TapSpec {
            target: Target::Selector(Selector::text("Allow").with_index(1))
        })
    );
    assert_eq!(
        parse_args(&s(&[
            "type",
            "hello world",
            "--ref",
            "e1",
            "--seq",
            "2",
            "--clear",
            "--submit"
        ]))
        .expect("type")
        .command,
        Command::Type(TypeSpec {
            text: "hello world".to_string(),
            target: Some(Target::Ref {
                r#ref: "e1".to_string(),
                seq: Some(2),
            }),
            clear: true,
            submit: true,
        })
    );
    assert_eq!(
        parse_args(&s(&["swipe", "up", "--ms", "450"]))
            .expect("swipe dir")
            .command,
        Command::Swipe(SwipeSpec::Directed {
            direction: Direction::Up,
            duration_ms: 450,
        })
    );
    assert_eq!(
        parse_args(&s(&["swipe", "10", "20", "30", "40"]))
            .expect("swipe coords")
            .command,
        Command::Swipe(SwipeSpec::Coords {
            start: Point { x: 10, y: 20 },
            end: Point { x: 30, y: 40 },
            duration_ms: 300,
        })
    );
    assert_eq!(
        parse_args(&s(&["scroll", "down", "--amount", "0.75"]))
            .expect("scroll")
            .command,
        Command::Scroll {
            direction: Direction::Down,
            amount: 0.75,
        }
    );
    assert_eq!(
        parse_args(&s(&["press", "volume-up"]))
            .expect("press")
            .command,
        Command::Press {
            key: "volume-up".to_string()
        }
    );
    assert_eq!(
        parse_args(&s(&["open", "https://example.com"]))
            .expect("open")
            .command,
        Command::Open {
            target: "https://example.com".to_string()
        }
    );
    assert_eq!(
        parse_args(&s(&["screenshot", "out.png", "--base64"]))
            .expect("screenshot")
            .command,
        Command::Screenshot {
            path: Some("out.png".to_string()),
            base64: true,
        }
    );
    assert_eq!(
        parse_args(&s(&["cdp", "eval", "document.title", "--port", "9222"]))
            .expect("cdp")
            .command,
        Command::Cdp(CdpAction::Eval {
            expression: "document.title".to_string(),
            port: Some(9222),
            tab: None,
        })
    );
    assert_eq!(
        parse_args(&s(&[
            "skill", "install", "--agent", "claude", "--scope", "project"
        ]))
        .expect("skill")
        .command,
        Command::Skill(SkillAction::Install {
            agent: Some(SkillAgent::Claude),
            scope: SkillScope::Project,
            target: None,
        })
    );
    assert_eq!(parse_args(&s(&["mcp"])).expect("mcp").command, Command::Mcp);
}

#[test]
fn rejects_invalid_cli_arguments() {
    assert!(parse_args(&s(&["scrape", "app://settings"])).is_err());
    assert!(parse_args(&s(&["tap", "--text", "A", "--desc", "B"])).is_err());
    assert!(parse_args(&s(&["tap", "not-a-ref"])).is_err());
    assert!(parse_args(&s(&["scroll", "down", "--amount", "0"])).is_err());
    assert!(parse_args(&s(&["scroll", "down", "--amount", "1.5"])).is_err());
    assert!(parse_args(&s(&["press", "unknown-key"])).is_err());
    assert!(parse_args(&s(&["cdp", "unknown"])).is_err());
}

#[test]
fn formats_compact_and_json_snapshots_preserving_refs_under_interactive_filter() {
    let mut engine = InteractEngine::new(MockBackend::sample_android());
    let screen = engine.state().expect("state");

    let compact_all = format_snapshot_compact(&screen, false);
    assert!(compact_all.contains("seq=1 app=com.android.settings screen=1080x2400"));
    assert!(compact_all.contains("[e0] text \"Settings\""));
    assert!(compact_all.contains("[e1] button \"Network & internet\""));
    assert!(compact_all.contains("[e2] input \"Search settings\""));

    let compact_interactive = format_snapshot_compact(&screen, true);
    assert!(!compact_interactive.contains("[e0]"));
    assert!(compact_interactive.contains("[e1] button \"Network & internet\""));
    assert!(compact_interactive.contains("[e2] input \"Search settings\""));

    let json_interactive = snapshot_to_json(&screen, true);
    let elems = json_interactive["elements"].as_array().expect("elements");
    assert_eq!(elems.len(), 2);
    assert_eq!(elems[0]["ref"], "e1");
    assert_eq!(elems[1]["ref"], "e2");
}

#[test]
fn generational_ref_tap_and_stale_ref_recovery_flow() {
    let mut engine = InteractEngine::new(MockBackend::sample_android());

    // 1. Snapshot stamps seq=1, e0..e2
    let snap = execute_engine_snapshot(&mut engine, false).expect("snapshot");
    assert_eq!(snap.json["seq"], 1);
    assert_eq!(engine.backend().reads, 1);

    // 2. Tap e1 at box center with zero extra screen reads
    let tap_out = execute_engine_tap(
        &mut engine,
        &TapSpec {
            target: Target::Ref {
                r#ref: "e1".to_string(),
                seq: Some(1),
            },
        },
    )
    .expect("tap e1");
    assert_eq!(tap_out.text, "ok: tapped e1");
    assert_eq!(engine.backend().reads, 1);
    assert_eq!(engine.backend().taps, vec![Point { x: 540, y: 260 }]);

    // 3. After tap, snapshot is invalidated: tapping e1 again returns stale_ref + fresh seq=2 screen
    let err = execute_engine_tap(
        &mut engine,
        &TapSpec {
            target: Target::Ref {
                r#ref: "e1".to_string(),
                seq: Some(1),
            },
        },
    )
    .expect_err("expected stale_ref");
    assert_eq!(err.code, "stale_ref");
    let fresh = err.screen.as_ref().expect("fresh screen carried");
    assert_eq!(fresh.seq, 2);
    let err_json = err.to_json_value();
    assert_eq!(err_json["ok"], false);
    assert_eq!(err_json["code"], "stale_ref");
    assert_eq!(err_json["screen"]["seq"], 2);

    // 4. Type into e2 with --clear --submit using the refreshed seq=2
    let type_out = execute_engine_type(
        &mut engine,
        &TypeSpec {
            text: "wifi".to_string(),
            target: Some(Target::Ref {
                r#ref: "e2".to_string(),
                seq: Some(2),
            }),
            clear: true,
            submit: true,
        },
    )
    .expect("type e2");
    assert_eq!(type_out.text, "ok: typed into e2");
    assert_eq!(engine.backend().typed, vec![("wifi".to_string(), true)]);
    assert_eq!(engine.backend().keys, vec!["Enter".to_string()]);
}

#[test]
fn engine_swipe_scroll_press_and_open_dispatch_correctly() {
    let mut engine = InteractEngine::new(MockBackend::sample_android());
    let _ = execute_engine_snapshot(&mut engine, false).expect("snap");

    execute_engine_swipe(
        &mut engine,
        &SwipeSpec::Directed {
            direction: Direction::Up,
            duration_ms: 250,
        },
    )
    .expect("swipe");
    execute_engine_scroll(&mut engine, Direction::Down, 0.5).expect("scroll");
    execute_engine_press(&mut engine, "home").expect("home");
    execute_engine_press(&mut engine, "back").expect("back");
    execute_engine_open(&mut engine, "settings").expect("open");

    assert_eq!(engine.backend().swipes.len(), 2);
    assert_eq!(engine.backend().swipes[0].2, 250);
    assert_eq!(engine.backend().keys, vec!["home", "back"]);
    assert_eq!(engine.backend().opened, vec!["com.android.settings"]);
}

#[test]
fn swipe_and_scroll_geometry_math_is_consistent() {
    let screen = ScreenSize::new(1000, 2000);

    let (su, eu) = swipe_points_for_direction(Direction::Up, screen, 0.6);
    assert_eq!(su.x, 500);
    assert_eq!(eu.x, 500);
    assert!(su.y > eu.y);

    // Scrolling down moves finger upward (start.y > end.y)
    let (down_start, down_end) = scroll_points_for_direction(Direction::Down, screen, 0.5);
    assert_eq!(down_start.x, 500);
    assert_eq!(down_end.x, 500);
    assert_eq!(down_start.y, 1500);
    assert_eq!(down_end.y, 500);

    // Scrolling right moves finger leftward (start.x > end.x)
    let (right_start, right_end) = scroll_points_for_direction(Direction::Right, screen, 0.5);
    assert_eq!(right_start.y, 1000);
    assert_eq!(right_end.y, 1000);
    assert!(right_start.x > right_end.x);
}

#[test]
fn session_persistence_and_locking_work_atomically() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let key = default_session_key(false, Platform::Android, "192.168.1.10:5555");
    assert_eq!(key, "android-192_168_1_10_5555");

    let lock = SessionLockGuard::acquire(tmp.path(), &key).expect("lock");
    let busy = SessionLockGuard::acquire(tmp.path(), &key).expect_err("contention");
    assert_eq!(busy.code, "busy");

    let session = PersistedSession {
        key: key.clone(),
        platform: Platform::Android,
        device: "192.168.1.10:5555".to_string(),
        cloud: false,
        cloud_task_id: None,
        seq: 4,
        snapshot: None,
    };
    save_session(tmp.path(), &session).expect("save");
    let loaded = load_session_optional(tmp.path(), &key)
        .expect("load")
        .expect("present");
    assert_eq!(loaded, session);
    drop(lock);

    // Re-acquiring succeeds after drop
    let _lock2 = SessionLockGuard::acquire(tmp.path(), &key).expect("relock");
}

#[test]
fn mcp_jsonrpc_handles_initialize_list_ping_notifications_and_tool_calls() {
    let defaults = GlobalOptions::default();
    let mock_exec = |_g: &GlobalOptions,
                     cmd: &Command|
     -> Result<CommandOutput, crate::output::CliError> {
        match cmd {
            Command::Devices => Ok(CommandOutput::ok(
                "no devices found",
                json!({ "devices": [] }),
            )),
            Command::Tap(spec) => Ok(CommandOutput::ok(
                format!("ok: tapped {:?}", spec.target),
                json!({ "action": "tap" }),
            )),
            Command::Scroll { direction, amount } => Ok(CommandOutput::ok(
                format!("ok: scrolled {}", direction.as_str()),
                json!({ "action": "scroll", "direction": direction.as_str(), "amount": amount }),
            )),
            _ => Ok(CommandOutput::ok("ok", json!({}))),
        }
    };

    // initialize
    let init = handle_jsonrpc_line(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
        &defaults,
        &mock_exec,
    )
    .expect("init reply");
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["serverInfo"]["name"], "phone-cli");
    assert_eq!(init["result"]["protocolVersion"], "2024-11-05");

    // notifications/initialized produces no response
    assert!(handle_jsonrpc_line(
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        &defaults,
        &mock_exec,
    )
    .is_none());

    // ping
    let ping = handle_jsonrpc_line(
        r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
        &defaults,
        &mock_exec,
    )
    .expect("ping reply");
    assert_eq!(ping["result"], json!({}));

    // tools/list returns all 11 tools
    let list = handle_jsonrpc_line(
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#,
        &defaults,
        &mock_exec,
    )
    .expect("tools/list reply");
    let tools = list["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 11);
    assert_eq!(mcp_tool_definitions().len(), 11);
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .collect();
    for expected in [
        "phone_devices",
        "phone_doctor",
        "phone_snapshot",
        "phone_tap",
        "phone_type",
        "phone_swipe",
        "phone_scroll",
        "phone_press",
        "phone_open",
        "phone_screenshot",
        "phone_cdp",
    ] {
        assert!(names.contains(&expected), "missing MCP tool {expected}");
    }

    // tools/call dispatch
    let call = handle_jsonrpc_line(
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"phone_scroll","arguments":{"direction":"down","amount":0.5}}}"#,
        &defaults,
        &mock_exec,
    )
    .expect("tools/call reply");
    assert_eq!(call["result"]["content"][0]["text"], "ok: scrolled down");
    assert_eq!(call["result"]["structuredContent"]["ok"], true);
    assert_eq!(call["result"]["structuredContent"]["direction"], "down");

    // unknown method -> -32601
    let unknown = handle_jsonrpc_line(
        r#"{"jsonrpc":"2.0","id":5,"method":"nope/method"}"#,
        &defaults,
        &mock_exec,
    )
    .expect("unknown reply");
    assert_eq!(unknown["error"]["code"], -32601);

    // parse error -> -32700
    let bad_json = handle_jsonrpc_line("{not valid json", &defaults, &mock_exec).expect("err");
    assert_eq!(bad_json["error"]["code"], -32700);
}

#[test]
fn skill_show_and_install_to_temp_dir() {
    let show = run_skill(&SkillAction::Show).expect("show");
    assert!(show.text.contains("phone snapshot"));
    assert!(!show.text.to_ascii_lowercase().contains("usb only"));
    assert!(!BUILTIN_SKILL_MD.contains('—'));
    assert!(BUILTIN_SKILL_MD.contains("phone mcp"));

    let tmp = tempfile::tempdir().expect("tempdir");
    let target = tmp.path().to_string_lossy().into_owned();
    let installed = run_skill(&SkillAction::Install {
        agent: None,
        scope: SkillScope::User,
        target: Some(target),
    })
    .expect("install");

    let expected_path = tmp.path().join("phone").join("SKILL.md");
    assert!(expected_path.is_file());
    let written = std::fs::read_to_string(&expected_path).expect("read");
    assert!(written.contains("phone-cli"));
    assert_eq!(installed.json["path"], expected_path.display().to_string());

    // Verify sibling companion docs copy alongside SKILL.md when present
    let src_dir = tempfile::tempdir().expect("src_dir");
    std::fs::write(src_dir.path().join("onboarding.md"), "# Onboarding\n").expect("write");
    std::fs::write(src_dir.path().join("install.md"), "# Install\n").expect("write");
    std::fs::write(src_dir.path().join("setup-prompt.md"), "# Prompt\n").expect("write");
    let dst_dir = tempfile::tempdir().expect("dst_dir");
    let dst_skill = dst_dir.path().join("phone").join("SKILL.md");
    let files =
        write_skill_bundle(&dst_skill, "# Skill\n", Some(src_dir.path())).expect("write bundle");
    assert_eq!(files.len(), 4);
    assert!(dst_dir.path().join("phone").join("onboarding.md").is_file());
    assert!(dst_dir.path().join("phone").join("install.md").is_file());
    assert!(dst_dir
        .path()
        .join("phone")
        .join("setup-prompt.md")
        .is_file());

    // Check agent path resolution
    let p_pi_proj =
        resolve_install_path(Some(SkillAgent::Pi), SkillScope::Project, None).expect("pi");
    assert!(p_pi_proj.ends_with(".pi/skills/phone/SKILL.md"));
    let p_claude_proj =
        resolve_install_path(Some(SkillAgent::Claude), SkillScope::Project, None).expect("claude");
    assert!(p_claude_proj.ends_with(".claude/skills/phone/SKILL.md"));
}

#[test]
fn cloud_request_payload_serialization_and_output_parsing() {
    let tap_ref = build_cloud_tap_action(&TapSpec {
        target: Target::Ref {
            r#ref: "e3".to_string(),
            seq: Some(2),
        },
    });
    assert_eq!(tap_ref, json!({ "type": "tap", "ref": "e3", "seq": 2 }));

    let tap_text = build_cloud_tap_action(&TapSpec {
        target: Target::Selector(Selector::text("Sign in").with_index(0)),
    });
    assert_eq!(
        tap_text,
        json!({ "type": "tap", "text": "Sign in", "index": 0 })
    );

    let type_fill = build_cloud_type_actions(&TypeSpec {
        text: "hello".to_string(),
        target: Some(Target::Ref {
            r#ref: "e1".to_string(),
            seq: Some(4),
        }),
        clear: true,
        submit: true,
    });
    assert_eq!(
        type_fill,
        json!([
            { "type": "fill", "ref": "e1", "seq": 4, "text": "hello", "clear": true },
            { "type": "key", "key": "Enter" }
        ])
    );

    assert_eq!(
        build_cloud_press_action("home").expect("home"),
        json!({ "type": "home" })
    );
    assert_eq!(
        build_cloud_press_action("enter").expect("enter"),
        json!({ "type": "key", "key": "Enter" })
    );
    assert_eq!(
        build_cloud_open_action("https://lusor.ai"),
        json!({ "type": "openUrl", "url": "https://lusor.ai" })
    );
    assert_eq!(
        build_cloud_open_action("com.android.settings"),
        json!({ "type": "openApp", "app": "com.android.settings" })
    );
    assert!(is_url_target("https://example.com"));
    assert!(!is_url_target("com.apple.Preferences"));

    let initial = build_cloud_interact_body(Some("dev-1"), false, json!({ "type": "state" }));
    assert_eq!(
        initial,
        json!({ "device": "dev-1", "direct": { "type": "state" } })
    );
    let cont = build_cloud_interact_body(Some("dev-1"), true, json!({ "type": "home" }));
    assert_eq!(cont, json!({ "direct": { "type": "home" } }));

    // URL security validation
    assert!(validate_cloud_api_url("https://api.lusor.ai").is_ok());
    assert!(validate_cloud_api_url("http://127.0.0.1:8787").is_ok());
    assert!(validate_cloud_api_url("http://api.example.com").is_err());

    // Cloud snapshot output parsing (including nested stale_ref screen)
    let raw = r#"{"code":"stale_ref","screen":{"seq":5,"app":"com.example","size":{"width":390,"height":844},"elements":[{"ref":"e0","frame":[10,20,100,40],"text":"OK","class":"Button"}]}}"#;
    let parsed = parse_cloud_snapshot_output(raw).expect("screen");
    assert_eq!(parsed.seq, 5);
    assert_eq!(parsed.elements.len(), 1);
    assert_eq!(parsed.elements[0].r#ref.as_deref(), Some("e0"));
}

#[test]
fn base64_and_ios_raw_screen_json_parsing() {
    let data = b"\x89PNG\r\n\x1a\nhello-phone-cli";
    let encoded = encode_base64(data);
    let decoded = decode_base64(&encoded).expect("decode");
    assert_eq!(decoded, data);
    assert!(decode_base64("abc").is_err());

    let val = json!({
        "app": "com.apple.Preferences",
        "screen": { "width": 390, "height": 844 },
        "elements": [
            { "frame": [16, 100, 358, 44], "text": "Wi-Fi", "class": "XCUIElementTypeCell" }
        ]
    });
    let raw = parse_raw_screen_json(&val).expect("parse raw");
    assert_eq!(raw.app.as_deref(), Some("com.apple.Preferences"));
    assert_eq!(raw.size, Some(ScreenSize::new(390, 844)));
    assert_eq!(raw.elements.len(), 1);
}

#[test]
fn cdp_http_and_websocket_eval_against_local_mock() {
    // 1. Mock /json/version + /json/list HTTP server
    let http_listener = TcpListener::bind("127.0.0.1:0").expect("bind http");
    let http_port = http_listener.local_addr().expect("addr").port();
    let http_server = thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = http_listener.accept().expect("accept");
            let mut req_buf = [0u8; 512];
            let n = stream.read(&mut req_buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&req_buf[..n]);
            let body = if req.contains("/json/list") {
                r#"[{"id":"t1","title":"Example","url":"https://example.com","type":"page","webSocketDebuggerUrl":"ws://localhost:9222/devtools/page/t1"}]"#
            } else {
                r#"{"Browser":"Chrome/131","webSocketDebuggerUrl":"ws://localhost:9222/devtools/browser/abc"}"#
            };
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });

    let ws_url = probe_devtools_ws_url(http_port).expect("ws url");
    assert_eq!(
        ws_url,
        format!("ws://127.0.0.1:{http_port}/devtools/browser/abc")
    );
    let tabs = fetch_devtools_tabs(http_port).expect("tabs");
    assert_eq!(tabs.len(), 1);
    assert_eq!(
        tabs[0].web_socket_debugger_url.as_deref(),
        Some(format!("ws://127.0.0.1:{http_port}/devtools/page/t1").as_str())
    );
    http_server.join().expect("http join");

    // 2. Mock RFC 6455 WebSocket server for cdp_ws_call
    let ws_listener = TcpListener::bind("127.0.0.1:0").expect("bind ws");
    let ws_port = ws_listener.local_addr().expect("addr").port();
    let ws_server = thread::spawn(move || {
        let (mut stream, _) = ws_listener.accept().expect("accept ws");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).expect("read header");
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
        }
        stream
            .write_all(
                b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: dummy\r\n\r\n",
            )
            .expect("upgrade");

        // Read masked client frame
        let mut hdr = [0u8; 2];
        reader.read_exact(&mut hdr).expect("hdr");
        let len = usize::from(hdr[1] & 0x7f);
        let mut mask = [0u8; 4];
        reader.read_exact(&mut mask).expect("mask");
        let mut payload = vec![0u8; len];
        reader.read_exact(&mut payload).expect("payload");

        // Send unmasked server text frame
        let resp = br#"{"id":1,"result":{"result":{"type":"number","value":42}}}"#;
        let mut out = vec![0x81, u8::try_from(resp.len()).expect("len")];
        out.extend_from_slice(resp);
        stream.write_all(&out).expect("send frame");
    });

    let eval_res = cdp_ws_call(
        &format!("ws://127.0.0.1:{ws_port}/devtools/page/t1"),
        "Runtime.evaluate",
        &json!({ "expression": "21 * 2" }),
    )
    .expect("cdp eval");
    assert_eq!(eval_res["result"]["value"], 42);
    ws_server.join().expect("ws join");
}

#[test]
fn interactive_filter_ignores_false_android_checked_selected_flags() {
    let layout = InteractElement {
        r#ref: Some("e0".to_string()),
        frame: [0, 0, 1080, 2400],
        text: None,
        desc: None,
        id: Some("android:id/content".to_string()),
        class: "android.widget.FrameLayout".to_string(),
        value: None,
        range: None,
        checked: Some(false),
        selected: Some(false),
        disabled: Some(false),
    };
    let button = InteractElement {
        r#ref: Some("e1".to_string()),
        frame: [10, 10, 100, 44],
        text: Some("Save".to_string()),
        desc: None,
        id: None,
        class: "android.widget.Button".to_string(),
        value: None,
        range: None,
        checked: Some(false),
        selected: Some(false),
        disabled: Some(false),
    };
    let selected_text = InteractElement {
        r#ref: Some("e2".to_string()),
        frame: [10, 60, 100, 44],
        text: Some("Tab".to_string()),
        desc: None,
        id: None,
        class: "android.widget.TextView".to_string(),
        value: None,
        range: None,
        checked: Some(false),
        selected: Some(true),
        disabled: Some(false),
    };
    assert!(!crate::output::is_element_interactive(&layout));
    assert!(crate::output::is_element_interactive(&button));
    assert!(crate::output::is_element_interactive(&selected_text));
}

#[test]
fn webinspector_navigate_expression_json_escapes_url() {
    let expr = crate::ios_native::build_webinspector_navigate_expression(
        "https://example.com/?q=\"a\\b\"&x=1",
    )
    .expect("expr");
    assert_eq!(
        expr,
        r#"window.location.href = "https://example.com/?q=\"a\\b\"&x=1"; "https://example.com/?q=\"a\\b\"&x=1""#
    );
}

#[test]
fn ios_native_session_scope_reuses_driver_and_cleans_up_on_drop() {
    use crate::ios_native::{IosNativeSessionScope, NativeIosDriver};
    use std::rc::Rc;

    {
        let _scope = IosNativeSessionScope::enter();
        let first = NativeIosDriver::discover().expect("first");
        let second = NativeIosDriver::discover().expect("second");
        match (first, second) {
            (NativeIosDriver::SharedInProcess(a), NativeIosDriver::SharedInProcess(b)) => {
                assert!(Rc::ptr_eq(&a, &b));
            }
            other => panic!("expected SharedInProcess pair inside scope, got {other:?}"),
        }
    }

    let after = NativeIosDriver::discover().expect("after drop");
    assert!(matches!(after, NativeIosDriver::InProcess(_)));
}

#[test]
fn ios_app_alias_and_target_resolution_covers_system_apps_bundles_and_urls() {
    let cases = [
        ("settings", "com.apple.Preferences"),
        ("Settings", "com.apple.Preferences"),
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
        ("com.example.custom", "com.example.custom"),
        ("https://lusor.ai/docs", "https://lusor.ai/docs"),
        ("http://127.0.0.1:8080/test", "http://127.0.0.1:8080/test"),
    ];
    for (input, expected) in cases {
        assert_eq!(resolve_ios_app_target(input), expected, "input={input}");
        assert_eq!(
            resolve_app_target(input, Platform::Ios),
            expected,
            "platform=ios input={input}"
        );
    }
}

#[test]
fn ios_press_key_and_button_mapping_covers_hardware_keyboard_and_errors() {
    use lusor_ios_native::Button;

    assert_eq!(
        map_ios_press_action("home").expect("home"),
        IosPressAction::Button(Button::Home)
    );
    assert_eq!(
        map_ios_press_action("volume-up").expect("vol-up"),
        IosPressAction::Button(Button::VolumeUp)
    );
    assert_eq!(
        map_ios_press_action("volume-down").expect("vol-down"),
        IosPressAction::Button(Button::VolumeDown)
    );
    assert_eq!(
        map_ios_press_action("power").expect("power"),
        IosPressAction::Button(Button::Lock)
    );
    assert_eq!(
        map_ios_press_action("lock").expect("lock"),
        IosPressAction::Button(Button::Lock)
    );

    assert_eq!(
        map_ios_press_action("Enter").expect("enter"),
        IosPressAction::Key("enter")
    );
    assert_eq!(
        map_ios_press_action("return").expect("return"),
        IosPressAction::Key("enter")
    );
    assert_eq!(
        map_ios_press_action("backspace").expect("backspace"),
        IosPressAction::Key("backspace")
    );
    assert_eq!(
        map_ios_press_action("tab").expect("tab"),
        IosPressAction::Key("tab")
    );
    assert_eq!(
        map_ios_press_action("escape").expect("escape"),
        IosPressAction::Key("escape")
    );
    assert_eq!(
        map_ios_press_action("arrow-up").expect("up"),
        IosPressAction::Key("up")
    );
    assert_eq!(
        map_ios_press_action("down").expect("down"),
        IosPressAction::Key("down")
    );
    assert_eq!(
        map_ios_press_action("left").expect("left"),
        IosPressAction::Key("left")
    );
    assert_eq!(
        map_ios_press_action("arrow-right").expect("right"),
        IosPressAction::Key("right")
    );

    assert!(map_ios_press_action("back").is_err());
    assert!(map_ios_press_action("recent").is_err());
    assert!(map_ios_press_action("bogus").is_err());

    assert_eq!(
        parse_args(&s(&["press", "arrow-up"]))
            .expect("press arrow-up")
            .command,
        Command::Press {
            key: "up".to_string()
        }
    );
}

#[test]
fn ios_native_device_and_doctor_conversions() {
    use lusor_ios_native::{DeviceConnection, DeviceEntry, DoctorDevice, DoctorReport};

    let entries = vec![
        DeviceEntry {
            udid: "00008110-001a2b3c".to_string(),
            device_id: 1,
            connection: DeviceConnection::Network {
                address: "192.168.1.42".to_string(),
            },
        },
        DeviceEntry {
            udid: "00008110001A2B3C".to_string(),
            device_id: 2,
            connection: DeviceConnection::Usb,
        },
        DeviceEntry {
            udid: "00008120-00998877".to_string(),
            device_id: 3,
            connection: DeviceConnection::Network {
                address: "100.64.0.9".to_string(),
            },
        },
    ];
    let devices = ios_devices_from_entries(&entries);
    assert_eq!(devices.len(), 2);
    assert_eq!(devices[0].id, "00008110001A2B3C");
    assert_eq!(devices[0].transport.as_deref(), Some("usb"));
    assert_eq!(devices[0].driver, "native");
    assert_eq!(devices[1].id, "00008120-00998877");
    assert_eq!(devices[1].transport.as_deref(), Some("wifi"));

    let ready_report = DoctorReport {
        usbmuxd_reachable: true,
        usbmuxd_error: None,
        devices: vec![DoctorDevice {
            udid: "00008110-001A2B3C".to_string(),
            device_id: 2,
            connection: DeviceConnection::Usb,
            ios_version: Some("27.2".to_string()),
            model: Some("iPhone16,2".to_string()),
            ios_supported: Some(true),
            paired: true,
            device_name: Some("Test iPhone".to_string()),
            developer_mode: Some(true),
            ddi_ready: Some(true),
            webinspector_ready: Some(true),
            issues: Vec::new(),
        }],
        ready: true,
        summary: "ready: 1 device(s) discovered via usbmuxd".to_string(),
    };
    let ok_status = ios_doctor_from_report(&ready_report);
    assert!(ok_status.ok);
    assert_eq!(ok_status.driver, "native");
    assert!(ok_status.detail.contains("Test iPhone"));
    assert!(ok_status.detail.contains("27.2"));
    assert!(ok_status.fix.is_none());
    assert!(!ok_status.detail.contains("phone-ios"));

    let no_mux_report = DoctorReport {
        usbmuxd_reachable: false,
        usbmuxd_error: Some("connection refused".to_string()),
        devices: Vec::new(),
        ready: false,
        summary: "usbmuxd is not reachable: connection refused".to_string(),
    };
    let warn_status = ios_doctor_from_report(&no_mux_report);
    assert!(!warn_status.ok);
    assert!(warn_status.detail.contains("built-in iOS 27+ driver"));
    assert!(!warn_status.detail.contains("phone-ios"));
    assert!(warn_status
        .fix
        .as_deref()
        .is_some_and(|f| f.contains("usbmuxd")));
}

#[test]
fn ios_native_snapshot_and_driver_init() {
    let native_state = json!({
        "a11y_tree": "Application, label: 'Settings', {{0, 0}, {390, 844}}\n  Button, {{16, 100}, {358, 44}}, label: 'Wi-Fi'",
        "phone_state": {
            "currentApp": "Settings",
            "packageName": "",
            "keyboardVisible": false,
            "isEditable": false,
            "focusedElement": null
        },
        "device_context": {
            "screen_bounds": { "width": 390, "height": 844 }
        }
    });
    let screen = parse_native_snapshot_json(
        &native_state,
        Some(ScreenSize::new(390, 844)),
        Some("com.apple.Preferences"),
    )
    .expect("parse native snapshot");
    assert_eq!(screen.size, Some(ScreenSize::new(390, 844)));
    assert_eq!(screen.app.as_deref(), Some("com.apple.Preferences"));
    assert!(!screen.elements.is_empty());
    assert!(screen
        .elements
        .iter()
        .any(|el| el.text.as_deref() == Some("Wi-Fi")));

    let driver = InProcessIosNativeDriver::new().expect("driver init");
    assert!(format!("{driver:?}").contains("InProcessIosNativeDriver"));
}

#[test]
fn ios_native_webinspector_target_and_eval_conversions() {
    use lusor_ios_native::WebTarget;

    let targets = vec![
        WebTarget {
            app_id: "PID:10".to_string(),
            app_bundle_id: "com.apple.WebKit.WebContent".to_string(),
            app_name: "WebView".to_string(),
            page_id: 1,
            title: "Automation".to_string(),
            url: String::new(),
            target_type: "WIRTypeAutomation".to_string(),
        },
        WebTarget {
            app_id: "PID:20".to_string(),
            app_bundle_id: "com.apple.mobilesafari".to_string(),
            app_name: "Safari".to_string(),
            page_id: 5,
            title: "Example Domain".to_string(),
            url: "https://example.com/".to_string(),
            target_type: "WIRTypeWebPage".to_string(),
        },
        WebTarget {
            app_id: "PID:30".to_string(),
            app_bundle_id: "com.example.app".to_string(),
            app_name: "App".to_string(),
            page_id: 9,
            title: "Embedded".to_string(),
            url: "https://embedded.test/".to_string(),
            target_type: "WIRTypeWebPage".to_string(),
        },
    ];
    let default_target = select_web_target(&targets, None).expect("default safari");
    assert_eq!(default_target.target_id(), "PID:20:5");
    assert_eq!(
        select_web_target(&targets, Some("1"))
            .expect("by index")
            .target_id(),
        "PID:30:9"
    );
    assert_eq!(
        select_web_target(&targets, Some("PID:30:9"))
            .expect("by target_id")
            .title,
        "Embedded"
    );
    assert!(select_web_target(&targets, Some("missing")).is_err());

    let tab_json = web_target_to_tab_json(default_target);
    assert_eq!(tab_json["id"], "PID:20:5");
    assert_eq!(tab_json["bundleId"], "com.apple.mobilesafari");
    assert_eq!(tab_json["url"], "https://example.com/");

    assert_eq!(
        extract_webinspector_eval_value(&json!({
            "id": 1,
            "result": { "result": { "type": "string", "value": "Example Domain" }, "wasThrown": false }
        }))
        .expect("eval ok"),
        json!("Example Domain")
    );
    assert!(extract_webinspector_eval_value(&json!({
        "id": 1,
        "result": { "result": { "description": "ReferenceError: x" }, "wasThrown": true }
    }))
    .is_err());
}

#[test]
fn adb_open_url_quotes_shell_metacharacters_and_validates_input() {
    assert_eq!(
        single_quote_sh("https://example.com/; id"),
        "'https://example.com/; id'"
    );
    assert_eq!(
        single_quote_sh("https://example.com/$(id)`id`&|"),
        "'https://example.com/$(id)`id`&|'"
    );
    assert_eq!(
        single_quote_sh("https://example.com/it's'ok"),
        "'https://example.com/it'\\''s'\\''ok'"
    );

    let metachar_urls = [
        ("https://example.com/;id", "'https://example.com/;id'"),
        ("https://example.com/$(id)", "'https://example.com/$(id)'"),
        ("https://example.com/`id`", "'https://example.com/`id`'"),
        ("https://example.com/it's", "'https://example.com/it'\\''s'"),
        (
            "https://example.com/?a=1&b=2|id",
            "'https://example.com/?a=1&b=2|id'",
        ),
    ];
    for (url, expected_quoted) in metachar_urls {
        let args = adb_open_url_args(Some("emulator-5554"), url).expect("valid url");
        assert_eq!(
            args,
            vec![
                "-s",
                "emulator-5554",
                "shell",
                "am",
                "start",
                "-a",
                "android.intent.action.VIEW",
                "-d",
                expected_quoted,
            ]
        );
    }

    let no_serial = adb_open_url_args(None, "https://example.com/a?x=1&y=2").expect("no serial");
    assert_eq!(
        no_serial,
        vec![
            "shell",
            "am",
            "start",
            "-a",
            "android.intent.action.VIEW",
            "-d",
            "'https://example.com/a?x=1&y=2'",
        ]
    );

    for invalid in [
        "",
        "https://example.com/; id",
        "https://example.com/\0bad",
        "https://example.com/\n;id",
        "https://example.com/\r;id",
        "https://example.com/\u{0085}bad",
        "not-a-url",
        "https:",
    ] {
        assert!(
            adb_open_url_args(None, invalid).is_err(),
            "expected rejection for {invalid:?}"
        );
    }
}

#[test]
fn builtin_skill_bundle_embeds_and_installs_all_four_real_docs() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mono_skills = manifest_dir
        .join("..")
        .join("..")
        .join("packages")
        .join("phone-cli")
        .join("skills")
        .join("phone");
    let repo_skills = if mono_skills.is_dir() {
        mono_skills
    } else {
        manifest_dir
            .join("..")
            .join("..")
            .join("skills")
            .join("phone")
    };

    assert_eq!(
        BUILTIN_SKILL_MD,
        std::fs::read_to_string(repo_skills.join("SKILL.md")).expect("read repo SKILL.md")
    );
    assert_eq!(BUILTIN_SIBLING_DOCS.len(), 3);
    for &(name, embedded) in BUILTIN_SIBLING_DOCS {
        assert_eq!(
            embedded,
            std::fs::read_to_string(repo_skills.join(name)).expect("read repo sibling doc"),
            "embedded {name} drifted from repo"
        );
    }

    let dst_builtin = tempfile::tempdir().expect("dst_builtin");
    let dst_skill = dst_builtin.path().join("phone").join("SKILL.md");
    let files = write_skill_bundle(&dst_skill, BUILTIN_SKILL_MD, None).expect("builtin install");
    assert_eq!(files.len(), 4);
    assert_eq!(
        std::fs::read_to_string(&dst_skill).expect("read installed SKILL.md"),
        BUILTIN_SKILL_MD
    );
    for &(name, embedded) in BUILTIN_SIBLING_DOCS {
        let path = dst_builtin.path().join("phone").join(name);
        assert!(path.is_file(), "missing {name}");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read installed sibling"),
            embedded
        );
    }

    let partial_src = tempfile::tempdir().expect("partial_src");
    std::fs::write(
        partial_src.path().join("onboarding.md"),
        "# Custom Onboarding\n",
    )
    .expect("write custom onboarding");
    let dst_partial = tempfile::tempdir().expect("dst_partial");
    let partial_skill = dst_partial.path().join("phone").join("SKILL.md");
    let partial_files =
        write_skill_bundle(&partial_skill, "# Custom Skill\n", Some(partial_src.path()))
            .expect("partial install");
    assert_eq!(partial_files.len(), 4);
    assert_eq!(
        std::fs::read_to_string(dst_partial.path().join("phone").join("onboarding.md"))
            .expect("read custom"),
        "# Custom Onboarding\n"
    );
    assert_eq!(
        std::fs::read_to_string(dst_partial.path().join("phone").join("install.md"))
            .expect("read fallback install.md"),
        BUILTIN_SIBLING_DOCS[1].1
    );
    assert_eq!(
        std::fs::read_to_string(dst_partial.path().join("phone").join("setup-prompt.md"))
            .expect("read fallback setup-prompt.md"),
        BUILTIN_SIBLING_DOCS[2].1
    );
}

#[test]
fn load_skill_markdown_prefers_env_dir_over_candidates_and_falls_back_to_builtin() {
    let env_dir = tempfile::tempdir().expect("env_dir");
    let cand_dir = tempfile::tempdir().expect("cand_dir");
    std::fs::write(env_dir.path().join("SKILL.md"), "# From Env\n").expect("write env");
    std::fs::write(cand_dir.path().join("SKILL.md"), "# From Candidate\n").expect("write cand");

    let from_env =
        load_skill_markdown_from(Some(env_dir.path()), &[cand_dir.path().join("SKILL.md")]);
    assert_eq!(from_env.source, "file");
    assert_eq!(from_env.content, "# From Env\n");
    assert_eq!(from_env.source_dir.as_deref(), Some(env_dir.path()));

    let missing_dir = env_dir.path().join("nonexistent");
    let from_cand =
        load_skill_markdown_from(Some(&missing_dir), &[cand_dir.path().join("SKILL.md")]);
    assert_eq!(from_cand.source, "file");
    assert_eq!(from_cand.content, "# From Candidate\n");
    assert_eq!(from_cand.source_dir.as_deref(), Some(cand_dir.path()));

    let from_builtin = load_skill_markdown_from(Some(&missing_dir), &[]);
    assert_eq!(from_builtin.source, "builtin");
    assert_eq!(from_builtin.content, BUILTIN_SKILL_MD);
    assert!(from_builtin.source_dir.is_none());
}

#[test]
fn snapshot_interactive_filter_keeps_clickable_textviews_and_drops_inert_wrappers() {
    use lusor_drivers::interact::SnapshotScreen;
    use lusor_drivers::uiautomator::parse_uiautomator_hierarchy;
    use lusor_format::{format_elements, FormatOptions};

    let xml = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node index="0" text="" resource-id="android:id/content" class="android.widget.FrameLayout" package="com.android.settings" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[0,0][1080,2400]">
    <node index="0" text="Settings" resource-id="com.android.settings:id/header" class="android.widget.TextView" package="com.android.settings" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[48,80][1032,160]" />
    <node index="1" text="Wi-Fi" resource-id="com.android.settings:id/title" class="android.widget.TextView" package="com.android.settings" content-desc="" checkable="false" checked="false" clickable="true" enabled="true" focusable="true" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[48,200][1032,320]" />
    <node index="2" text="Connected&#10;Tap for details" resource-id="com.android.settings:id/summary" class="android.widget.TextView" package="com.android.settings" content-desc="" checkable="false" checked="false" clickable="true" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[48,340][1032,460]" />
    <node index="3" text="" resource-id="com.android.settings:id/more" class="android.widget.ImageView" package="com.android.settings" content-desc="More options" checkable="false" checked="false" clickable="true" enabled="true" focusable="true" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[960,80][1040,160]" />
    <node index="4" text="Search" resource-id="com.android.settings:id/search" class="android.widget.AutoCompleteTextView" package="com.android.settings" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[48,500][1032,600]" />
  </node>
</hierarchy>"#;

    let screen_size = ScreenSize::new(1080, 2400);
    let parsed = parse_uiautomator_hierarchy(xml, Some(screen_size));
    let formatted = format_elements(&parsed.nodes, &FormatOptions::default());
    assert!(formatted.elements.starts_with("Text escapes: "));

    let elements: Vec<InteractElement> = parsed
        .nodes
        .iter()
        .enumerate()
        .map(|(idx, node)| {
            let mut el = InteractElement::from_structured_node(node);
            el.r#ref = Some(format!("e{idx}"));
            el
        })
        .collect();

    let snap = SnapshotScreen {
        seq: 1,
        size: parsed.screen,
        app: parsed.package_name,
        elements,
        formatted: Some(formatted.elements),
    };

    let compact = format_snapshot_compact(&snap, true);
    assert!(
        !compact.contains("[e0]"),
        "inert FrameLayout leaked: {compact}"
    );
    assert!(
        !compact.contains("[e1]"),
        "static TextView leaked: {compact}"
    );
    assert!(
        compact.contains("[e2] text \"Wi-Fi\""),
        "clickable TextView dropped: {compact}"
    );
    assert!(
        compact.contains("[e3] text \"Connected\\nTap for details\""),
        "clickable multiline TextView dropped: {compact}"
    );
    assert!(
        compact.contains("[e4] image \"More options\""),
        "clickable ImageView dropped: {compact}"
    );
    assert!(
        compact.contains("[e5] input \"Search\""),
        "AutoCompleteTextView dropped: {compact}"
    );

    let json_val = snapshot_to_json(&snap, true);
    let refs: Vec<&str> = json_val["elements"]
        .as_array()
        .expect("elements array")
        .iter()
        .filter_map(|item| item.get("ref").and_then(Value::as_str))
        .collect();
    assert_eq!(refs, vec!["e2", "e3", "e4", "e5"]);

    let ios_text_view = InteractElement {
        r#ref: Some("e0".to_string()),
        frame: [0, 0, 300, 120],
        text: Some("Notes".to_string()),
        desc: None,
        id: None,
        class: "XCUIElementTypeTextView".to_string(),
        value: None,
        range: None,
        checked: Some(false),
        selected: Some(false),
        disabled: Some(false),
    };
    let inert_text_view = InteractElement {
        r#ref: Some("e1".to_string()),
        frame: [0, 0, 300, 44],
        text: Some("Header".to_string()),
        desc: None,
        id: None,
        class: "android.widget.TextView".to_string(),
        value: None,
        range: None,
        checked: Some(false),
        selected: Some(false),
        disabled: Some(false),
    };
    assert!(crate::output::is_element_interactive(&ios_text_view));
    assert!(!crate::output::is_element_interactive(&inert_text_view));
}

#[test]
fn write_skill_bundle_same_source_and_dest_preserves_all_files() {
    let tmp = tempfile::tempdir().expect("tmp");
    let dest_dir = tmp.path().join("skills").join("phone");
    let dst_skill = dest_dir.join("SKILL.md");

    let initial = write_skill_bundle(&dst_skill, BUILTIN_SKILL_MD, None).expect("initial install");
    assert_eq!(initial.len(), 4);

    let custom_onboarding = "# Custom User Onboarding\nKeep this edit intact.\n";
    std::fs::write(dest_dir.join("onboarding.md"), custom_onboarding)
        .expect("write custom onboarding");

    for _ in 0..2 {
        let files = write_skill_bundle(&dst_skill, BUILTIN_SKILL_MD, Some(&dest_dir))
            .expect("reinstall in place");
        assert_eq!(files.len(), 4);
    }

    assert_eq!(
        std::fs::read_to_string(&dst_skill).expect("read SKILL.md"),
        BUILTIN_SKILL_MD
    );
    assert_eq!(
        std::fs::read_to_string(dest_dir.join("onboarding.md")).expect("read onboarding.md"),
        custom_onboarding
    );
    assert_eq!(
        std::fs::read_to_string(dest_dir.join("install.md")).expect("read install.md"),
        BUILTIN_SIBLING_DOCS[1].1
    );
    assert_eq!(
        std::fs::read_to_string(dest_dir.join("setup-prompt.md")).expect("read setup-prompt.md"),
        BUILTIN_SIBLING_DOCS[2].1
    );
}

#[test]
fn write_skill_bundle_blank_companion_falls_back_to_builtin() {
    let src_dir = tempfile::tempdir().expect("src_dir");
    std::fs::write(src_dir.path().join("onboarding.md"), "").expect("write empty onboarding");
    std::fs::write(src_dir.path().join("install.md"), "   \n\t\n").expect("write blank install");
    std::fs::write(src_dir.path().join("setup-prompt.md"), "# Custom Setup\n")
        .expect("write custom setup");

    let dst_root = tempfile::tempdir().expect("dst_root");
    let dest_dir = dst_root.path().join("phone");
    let dst_skill = dest_dir.join("SKILL.md");

    let files = write_skill_bundle(&dst_skill, "# Custom Skill\n", Some(src_dir.path()))
        .expect("install with blank companions");
    assert_eq!(files.len(), 4);
    assert_eq!(
        std::fs::read_to_string(dest_dir.join("onboarding.md")).expect("read onboarding.md"),
        BUILTIN_SIBLING_DOCS[0].1
    );
    assert_eq!(
        std::fs::read_to_string(dest_dir.join("install.md")).expect("read install.md"),
        BUILTIN_SIBLING_DOCS[1].1
    );
    assert_eq!(
        std::fs::read_to_string(dest_dir.join("setup-prompt.md")).expect("read setup-prompt.md"),
        "# Custom Setup\n"
    );

    std::fs::write(dest_dir.join("install.md"), "  \n").expect("blank out install in place");
    write_skill_bundle(&dst_skill, "# Custom Skill\n", Some(&dest_dir))
        .expect("reinstall restores blank companion");
    assert_eq!(
        std::fs::read_to_string(dest_dir.join("install.md")).expect("read restored install.md"),
        BUILTIN_SIBLING_DOCS[1].1
    );
    assert_eq!(
        std::fs::read_to_string(dest_dir.join("setup-prompt.md"))
            .expect("read preserved setup-prompt.md"),
        "# Custom Setup\n"
    );
}
