//! Stdio JSON-RPC 2.0 MCP server (`phone mcp`).
//!
//! Handles `initialize`, `notifications/initialized`, `ping`, `tools/list`, and `tools/call`
//! for all 11 phone tools, working identically locally or with `--cloud`.

use std::io::{self, BufRead, Write};

use lusor_drivers::interact::{Point, Selector, Target};
use lusor_format::Platform;
use serde_json::{json, Value};

use crate::cli::{
    normalize_press_key_name, CdpAction, Command, Direction, DoctorTarget, GlobalOptions,
    SwipeSpec, TapSpec, TypeSpec, VERSION,
};
use crate::dispatch_command;
use crate::output::{CliError, CommandOutput, EXIT_OK};

const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

/// Runs the stdio MCP JSON-RPC 2.0 loop until EOF on stdin.
#[must_use]
pub fn run_mcp_stdio(defaults: &GlobalOptions) -> u8 {
    let _ios_scope = crate::ios_native::IosNativeSessionScope::enter();
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(reply) = handle_jsonrpc_line(trimmed, defaults, &dispatch_command) {
            if let Ok(encoded) = serde_json::to_string(&reply) {
                if writeln!(stdout, "{encoded}").is_err() || stdout.flush().is_err() {
                    return 1;
                }
            }
        }
    }
    EXIT_OK
}

/// Processes a single JSON-RPC 2.0 line and returns an optional JSON-RPC response object.
///
/// Notifications (messages without `"id"` or `notifications/*`) return `None`.
#[must_use]
pub fn handle_jsonrpc_line<F>(line: &str, defaults: &GlobalOptions, executor: &F) -> Option<Value>
where
    F: Fn(&GlobalOptions, &Command) -> Result<CommandOutput, CliError>,
{
    let parsed: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(err) => {
            return Some(jsonrpc_error(
                &Value::Null,
                -32700,
                &format!("Parse error: {err}"),
            ));
        }
    };

    let Some(obj) = parsed.as_object() else {
        return Some(jsonrpc_error(
            &Value::Null,
            -32600,
            "Invalid Request: expected JSON object",
        ));
    };

    let method = obj.get("method").and_then(Value::as_str);
    let id = obj.get("id").cloned();

    if method.is_some_and(|m| m.starts_with("notifications/")) || id.is_none() {
        return None;
    }
    let req_id = id.unwrap_or(Value::Null);
    let Some(method_name) = method else {
        return Some(jsonrpc_error(
            &req_id,
            -32600,
            "Invalid Request: missing method",
        ));
    };
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    match method_name {
        "initialize" => {
            let protocol_version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_PROTOCOL_VERSION);
            Some(jsonrpc_ok(
                &req_id,
                &json!({
                    "protocolVersion": protocol_version,
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "phone-cli",
                        "version": VERSION
                    }
                }),
            ))
        }
        "ping" => Some(jsonrpc_ok(&req_id, &json!({}))),
        "tools/list" => Some(jsonrpc_ok(
            &req_id,
            &json!({ "tools": mcp_tool_definitions() }),
        )),
        "tools/call" => Some(handle_tools_call(&req_id, &params, defaults, executor)),
        other => Some(jsonrpc_error(
            &req_id,
            -32601,
            &format!("Method not found: {other}"),
        )),
    }
}

fn handle_tools_call<F>(
    req_id: &Value,
    params: &Value,
    defaults: &GlobalOptions,
    executor: &F,
) -> Value
where
    F: Fn(&GlobalOptions, &Command) -> Result<CommandOutput, CliError>,
{
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return jsonrpc_error(req_id, -32602, "Invalid params: missing tool name");
    };
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let (global, cmd) = match parse_mcp_tool_call(name, &args, defaults) {
        Ok(pair) => pair,
        Err(err) => {
            let text = serde_json::to_string_pretty(&err.to_json_value())
                .unwrap_or_else(|_| err.to_compact_text());
            return jsonrpc_ok(
                req_id,
                &json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": true
                }),
            );
        }
    };

    match executor(&global, &cmd) {
        Ok(out) => {
            let is_error = out.exit_code != EXIT_OK;
            let structured = out.to_json_envelope();
            let text = if global.json {
                serde_json::to_string_pretty(&structured).unwrap_or(out.text)
            } else {
                out.text
            };
            let mut result = serde_json::Map::new();
            result.insert(
                "content".to_string(),
                json!([{ "type": "text", "text": text }]),
            );
            result.insert("structuredContent".to_string(), structured);
            if is_error {
                result.insert("isError".to_string(), json!(true));
            }
            jsonrpc_ok(req_id, &Value::Object(result))
        }
        Err(err) => {
            let text = serde_json::to_string_pretty(&err.to_json_value())
                .unwrap_or_else(|_| err.to_compact_text());
            jsonrpc_ok(
                req_id,
                &json!({
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": err.to_json_value(),
                    "isError": true
                }),
            )
        }
    }
}

/// Parses an MCP `tools/call` invocation into `(GlobalOptions, Command)`.
///
/// # Errors
///
/// Returns [`CliError`] for unknown tool names or invalid tool arguments.
#[allow(clippy::too_many_lines)]
pub fn parse_mcp_tool_call(
    tool_name: &str,
    args: &Value,
    defaults: &GlobalOptions,
) -> Result<(GlobalOptions, Command), CliError> {
    let mut global = defaults.clone();
    if let Some(dev) = args.get("device").and_then(Value::as_str) {
        if !dev.trim().is_empty() {
            global.device = Some(dev.trim().to_string());
        }
    }
    if let Some(plat) = args.get("platform").and_then(Value::as_str) {
        global.platform = Some(match plat.trim().to_ascii_lowercase().as_str() {
            "ios" | "iphone" => Platform::Ios,
            "android" => Platform::Android,
            other => {
                return Err(CliError::bad_request(
                    "bad_request",
                    format!("unknown platform \"{other}\""),
                ));
            }
        });
    }
    if let Some(wda) = args.get("wdaUrl").and_then(Value::as_str) {
        if !wda.trim().is_empty() {
            global.wda_url = Some(wda.trim().to_string());
        }
    }
    if let Some(cloud) = args.get("cloud").and_then(Value::as_bool) {
        global.cloud = cloud;
    }
    if let Some(session) = args.get("session").and_then(Value::as_str) {
        if !session.trim().is_empty() {
            global.session = Some(session.trim().to_string());
        }
    }

    let cmd = match tool_name {
        "phone_devices" => Command::Devices,
        "phone_doctor" => {
            let target = match args.get("target").and_then(Value::as_str) {
                None | Some("" | "all") => DoctorTarget::All,
                Some("ios" | "iphone") => DoctorTarget::Ios,
                Some("android") => DoctorTarget::Android,
                Some("cloud") => DoctorTarget::Cloud,
                Some(other) => {
                    return Err(CliError::bad_request(
                        "bad_request",
                        format!("unknown doctor target \"{other}\""),
                    ));
                }
            };
            Command::Doctor(target)
        }
        "phone_snapshot" => {
            let interactive = args
                .get("interactive")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Command::Snapshot { interactive }
        }
        "phone_tap" => Command::Tap(parse_mcp_tap(args)?),
        "phone_type" => Command::Type(parse_mcp_type(args)?),
        "phone_swipe" => Command::Swipe(parse_mcp_swipe(args)?),
        "phone_scroll" => {
            let dir_str = args
                .get("direction")
                .and_then(Value::as_str)
                .ok_or_else(|| CliError::bad_request("bad_request", "direction is required"))?;
            let direction = Direction::parse(dir_str)?;
            let amount = args.get("amount").and_then(Value::as_f64).unwrap_or(0.6);
            if !amount.is_finite() || amount <= 0.0 || amount > 1.0 {
                return Err(CliError::bad_request(
                    "bad_request",
                    "amount must be in (0.0, 1.0]",
                ));
            }
            Command::Scroll { direction, amount }
        }
        "phone_press" => {
            let key_raw = args
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| CliError::bad_request("bad_request", "key is required"))?;
            Command::Press {
                key: normalize_press_key_name(key_raw)?,
            }
        }
        "phone_open" => {
            let target = args
                .get("target")
                .or_else(|| args.get("app"))
                .or_else(|| args.get("url"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| CliError::bad_request("bad_request", "target is required"))?;
            Command::Open {
                target: target.to_string(),
            }
        }
        "phone_screenshot" => {
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let base64 = args
                .get("base64")
                .and_then(Value::as_bool)
                .unwrap_or(path.is_none());
            Command::Screenshot { path, base64 }
        }
        "phone_cdp" => {
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| CliError::bad_request("bad_request", "action is required"))?;
            let port = args
                .get("port")
                .and_then(Value::as_u64)
                .and_then(|n| u16::try_from(n).ok())
                .filter(|&p| p > 0);
            let tab = args
                .get("tab")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let cdp = match action {
                "tabs" => CdpAction::Tabs { port },
                "ws" => CdpAction::Ws { port },
                "eval" => {
                    let expression = args
                        .get("expression")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| {
                            CliError::bad_request("bad_request", "expression is required for eval")
                        })?
                        .to_string();
                    CdpAction::Eval {
                        expression,
                        port,
                        tab,
                    }
                }
                "url" => {
                    let target_url = args
                        .get("url")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(ToString::to_string);
                    CdpAction::Url {
                        target_url,
                        port,
                        tab,
                    }
                }
                other => {
                    return Err(CliError::bad_request(
                        "bad_request",
                        format!("unknown cdp action \"{other}\""),
                    ));
                }
            };
            Command::Cdp(cdp)
        }
        other => {
            return Err(CliError::bad_request(
                "unknown_tool",
                format!("unknown MCP tool \"{other}\""),
            ));
        }
    };

    Ok((global, cmd))
}

fn parse_mcp_tap(args: &Value) -> Result<TapSpec, CliError> {
    let seq = args.get("seq").and_then(Value::as_u64);
    let index = args
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok());

    if let Some(r) = args.get("ref").and_then(Value::as_str) {
        return Ok(TapSpec {
            target: Target::Ref {
                r#ref: r.to_string(),
                seq,
            },
        });
    }
    if let (Some(x), Some(y)) = (
        args.get("x").and_then(Value::as_i64),
        args.get("y").and_then(Value::as_i64),
    ) {
        let xi =
            i32::try_from(x).map_err(|_| CliError::bad_request("bad_request", "x out of range"))?;
        let yi =
            i32::try_from(y).map_err(|_| CliError::bad_request("bad_request", "y out of range"))?;
        return Ok(TapSpec {
            target: Target::Coords(Point { x: xi, y: yi }),
        });
    }
    if let Some(text) = args.get("text").and_then(Value::as_str) {
        let mut sel = Selector::text(text);
        if let Some(i) = index {
            sel = sel.with_index(i);
        }
        return Ok(TapSpec {
            target: Target::Selector(sel),
        });
    }
    if let Some(desc) = args.get("desc").and_then(Value::as_str) {
        let mut sel = Selector::desc(desc);
        if let Some(i) = index {
            sel = sel.with_index(i);
        }
        return Ok(TapSpec {
            target: Target::Selector(sel),
        });
    }
    if let Some(res) = args.get("res").and_then(Value::as_str) {
        let mut sel = Selector::res(res);
        if let Some(i) = index {
            sel = sel.with_index(i);
        }
        return Ok(TapSpec {
            target: Target::Selector(sel),
        });
    }
    Err(CliError::bad_request(
        "bad_request",
        "phone_tap requires ref, x+y, or one of text/desc/res",
    ))
}

fn parse_mcp_type(args: &Value) -> Result<TypeSpec, CliError> {
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CliError::bad_request("bad_request", "text is required"))?
        .to_string();
    let clear = args.get("clear").and_then(Value::as_bool).unwrap_or(false);
    let submit = args.get("submit").and_then(Value::as_bool).unwrap_or(false);
    let seq = args.get("seq").and_then(Value::as_u64);
    let index = args
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok());

    let target = if let Some(r) = args.get("ref").and_then(Value::as_str) {
        Some(Target::Ref {
            r#ref: r.to_string(),
            seq,
        })
    } else if let Some(sel_text) = args.get("targetText").and_then(Value::as_str) {
        let mut sel = Selector::text(sel_text);
        if let Some(i) = index {
            sel = sel.with_index(i);
        }
        Some(Target::Selector(sel))
    } else if let Some(desc) = args.get("desc").and_then(Value::as_str) {
        let mut sel = Selector::desc(desc);
        if let Some(i) = index {
            sel = sel.with_index(i);
        }
        Some(Target::Selector(sel))
    } else if let Some(res) = args.get("res").and_then(Value::as_str) {
        let mut sel = Selector::res(res);
        if let Some(i) = index {
            sel = sel.with_index(i);
        }
        Some(Target::Selector(sel))
    } else {
        None
    };

    Ok(TypeSpec {
        text,
        target,
        clear,
        submit,
    })
}

fn parse_mcp_swipe(args: &Value) -> Result<SwipeSpec, CliError> {
    let duration_ms = args
        .get("ms")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| (1..=60_000).contains(&n))
        .unwrap_or(300);

    if let Some(dir) = args.get("direction").and_then(Value::as_str) {
        return Ok(SwipeSpec::Directed {
            direction: Direction::parse(dir)?,
            duration_ms,
        });
    }
    if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
        args.get("x1").and_then(Value::as_i64),
        args.get("y1").and_then(Value::as_i64),
        args.get("x2").and_then(Value::as_i64),
        args.get("y2").and_then(Value::as_i64),
    ) {
        let p1 = Point {
            x: i32::try_from(x1)
                .map_err(|_| CliError::bad_request("bad_request", "x1 out of range"))?,
            y: i32::try_from(y1)
                .map_err(|_| CliError::bad_request("bad_request", "y1 out of range"))?,
        };
        let p2 = Point {
            x: i32::try_from(x2)
                .map_err(|_| CliError::bad_request("bad_request", "x2 out of range"))?,
            y: i32::try_from(y2)
                .map_err(|_| CliError::bad_request("bad_request", "y2 out of range"))?,
        };
        return Ok(SwipeSpec::Coords {
            start: p1,
            end: p2,
            duration_ms,
        });
    }
    Err(CliError::bad_request(
        "bad_request",
        "phone_swipe requires direction or x1, y1, x2, y2",
    ))
}

/// Returns the list of 11 MCP tool definitions exposed by `phone mcp`.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn mcp_tool_definitions() -> Vec<Value> {
    vec![
        tool_def(
            "phone_devices",
            "List connected local iPhones, Android devices, or Lusor Cloud phones.",
            json!({
                "type": "object",
                "properties": {
                    "platform": { "type": "string", "enum": ["ios", "android"] },
                    "cloud": { "type": "boolean" },
                    "wdaUrl": { "type": "string" }
                }
            }),
        ),
        tool_def(
            "phone_doctor",
            "Check local iOS/Android drivers or Lusor Cloud authentication.",
            json!({
                "type": "object",
                "properties": {
                    "target": { "type": "string", "enum": ["all", "ios", "android", "cloud"] },
                    "cloud": { "type": "boolean" },
                    "wdaUrl": { "type": "string" }
                }
            }),
        ),
        tool_def(
            "phone_snapshot",
            "Read the current phone UI tree stamped with generational seq and e0..eN refs.",
            json!({
                "type": "object",
                "properties": {
                    "interactive": { "type": "boolean" },
                    "device": { "type": "string" },
                    "platform": { "type": "string", "enum": ["ios", "android"] },
                    "cloud": { "type": "boolean" },
                    "session": { "type": "string" }
                }
            }),
        ),
        tool_def(
            "phone_tap",
            "Tap an element by generational ref (e0), coordinates (x, y), or selector (text, desc, res).",
            json!({
                "type": "object",
                "properties": {
                    "ref": { "type": "string" },
                    "seq": { "type": "integer" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "text": { "type": "string" },
                    "desc": { "type": "string" },
                    "res": { "type": "string" },
                    "index": { "type": "integer" },
                    "device": { "type": "string" },
                    "platform": { "type": "string", "enum": ["ios", "android"] },
                    "cloud": { "type": "boolean" },
                    "session": { "type": "string" }
                }
            }),
        ),
        tool_def(
            "phone_type",
            "Type text into the focused field or a target element by ref or selector.",
            json!({
                "type": "object",
                "required": ["text"],
                "properties": {
                    "text": { "type": "string" },
                    "ref": { "type": "string" },
                    "seq": { "type": "integer" },
                    "targetText": { "type": "string" },
                    "desc": { "type": "string" },
                    "res": { "type": "string" },
                    "index": { "type": "integer" },
                    "clear": { "type": "boolean" },
                    "submit": { "type": "boolean" },
                    "device": { "type": "string" },
                    "platform": { "type": "string", "enum": ["ios", "android"] },
                    "cloud": { "type": "boolean" },
                    "session": { "type": "string" }
                }
            }),
        ),
        tool_def(
            "phone_swipe",
            "Swipe by cardinal direction or explicit start/end coordinates.",
            json!({
                "type": "object",
                "properties": {
                    "direction": { "type": "string", "enum": ["up", "down", "left", "right"] },
                    "x1": { "type": "integer" },
                    "y1": { "type": "integer" },
                    "x2": { "type": "integer" },
                    "y2": { "type": "integer" },
                    "ms": { "type": "integer" },
                    "device": { "type": "string" },
                    "platform": { "type": "string", "enum": ["ios", "android"] },
                    "cloud": { "type": "boolean" },
                    "session": { "type": "string" }
                }
            }),
        ),
        tool_def(
            "phone_scroll",
            "Scroll the current screen in a direction (up, down, left, right).",
            json!({
                "type": "object",
                "required": ["direction"],
                "properties": {
                    "direction": { "type": "string", "enum": ["up", "down", "left", "right"] },
                    "amount": { "type": "number" },
                    "device": { "type": "string" },
                    "platform": { "type": "string", "enum": ["ios", "android"] },
                    "cloud": { "type": "boolean" },
                    "session": { "type": "string" }
                }
            }),
        ),
        tool_def(
            "phone_press",
            "Press a hardware or keyboard key (home, back, enter, backspace, tab, escape, recent, search, volume-up, volume-down, power).",
            json!({
                "type": "object",
                "required": ["key"],
                "properties": {
                    "key": { "type": "string" },
                    "device": { "type": "string" },
                    "platform": { "type": "string", "enum": ["ios", "android"] },
                    "cloud": { "type": "boolean" },
                    "session": { "type": "string" }
                }
            }),
        ),
        tool_def(
            "phone_open",
            "Launch an app by name, bundle ID, or package name, or open a URL.",
            json!({
                "type": "object",
                "required": ["target"],
                "properties": {
                    "target": { "type": "string" },
                    "device": { "type": "string" },
                    "platform": { "type": "string", "enum": ["ios", "android"] },
                    "cloud": { "type": "boolean" },
                    "session": { "type": "string" }
                }
            }),
        ),
        tool_def(
            "phone_screenshot",
            "Capture a PNG screenshot of the phone screen (save to path or return base64).",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "base64": { "type": "boolean" },
                    "device": { "type": "string" },
                    "platform": { "type": "string", "enum": ["ios", "android"] },
                    "cloud": { "type": "boolean" },
                    "session": { "type": "string" }
                }
            }),
        ),
        tool_def(
            "phone_cdp",
            "Inspect or evaluate Android Chrome/WebView or iOS CDP (tabs, ws, eval, url).",
            json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["tabs", "ws", "eval", "url"] },
                    "expression": { "type": "string" },
                    "url": { "type": "string" },
                    "tab": { "type": "string" },
                    "port": { "type": "integer" },
                    "device": { "type": "string" },
                    "platform": { "type": "string", "enum": ["ios", "android"] },
                    "cloud": { "type": "boolean" }
                }
            }),
        ),
    ]
}

fn tool_def(name: &str, description: &str, input_schema: Value) -> Value {
    let mut obj = serde_json::Map::with_capacity(3);
    obj.insert("name".to_string(), json!(name));
    obj.insert("description".to_string(), json!(description));
    obj.insert("inputSchema".to_string(), input_schema);
    Value::Object(obj)
}

fn jsonrpc_ok(id: &Value, result: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_error(id: &Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}
