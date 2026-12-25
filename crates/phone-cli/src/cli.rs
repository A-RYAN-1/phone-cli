//! Command-line argument parsing for `phone` / `phone-cli`.
//!
//! Global flags (`--device`/`-d`, `--platform`, `--wda-url`, `--cloud`, `--session`/`--id`,
//! `--json`, `--version`/`-V`, `--help`/`-h`) may appear anywhere on the command line.

use lusor_drivers::interact::{parse_snapshot_ref, Point, Selector, Target};
use lusor_format::Platform;

use crate::output::CliError;

/// Package version reported by `--version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Top-level help message printed by `phone --help`.
pub const ROOT_USAGE: &str = "\
phone: unified zero-LLM-key CLI and MCP server for iPhone (built-in zero-Xcode iOS 27+) and Android

Usage:
  phone [global options] <command> [args]

Commands:
  devices                      List local iPhones, Androids, or Cloud phones
  doctor [ios|android|cloud]   Check built-in iOS 27+, Android adb, or Lusor Cloud
  snapshot (tree) [-i]         Read UI tree with generational seq + e0..eN refs
  tap <ref|x y|--text|...>     Tap by snapshot ref, coordinates, or selector
  type <text> [options]        Type text into focused field or target element
  swipe <dir|x1 y1 x2 y2>      Swipe by direction or coordinates
  scroll <up|down|left|right>  Scroll the screen by direction and amount
  press <key>                  Press a hardware or keyboard key
  open <app-or-url>            Open an app alias, bundle/package ID, or URL
  screenshot [path] [--base64] Capture the screen as PNG
  cdp <tabs|ws|eval|url>       Inspect Android Chrome/WebView or iOS 27+ Safari/WebView
  skill [show|install]         Print or install the agent SKILL.md
  mcp                          Run the stdio JSON-RPC 2.0 MCP server

Global Options (accepted anywhere):
  -d, --device <id>            Target device serial, UDID, or cloud device ID
  --platform <ios|android>     Force mobile platform
  --wda-url <url>              Optional iPhone WebDriverAgent URL (tunnel, iproxy, simulator)
  --cloud                      Run against Lusor Cloud Phones (requires LUSOR_API_KEY)
  --session, --id <name>       Session name (auto-defaults per device)
  --json                       Output structured JSON on every command
  -V, --version                Print version
  -h, --help                   Show help
";

/// Global options parsed from anywhere in argv.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GlobalOptions {
    /// Target device identifier (Android serial, iOS UDID, or cloud device ID).
    pub device: Option<String>,
    /// Explicit platform override (`ios` or `android`).
    pub platform: Option<Platform>,
    /// Explicit iPhone `WebDriverAgent` URL.
    pub wda_url: Option<String>,
    /// Route commands to Lusor Cloud instead of local drivers.
    pub cloud: bool,
    /// Session identifier persisted in `~/.phone-cli/sessions/<key>.json`.
    pub session: Option<String>,
    /// Emit structured JSON output instead of compact text.
    pub json: bool,
}

/// Cardinal direction used by `swipe` and `scroll`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Upward direction.
    Up,
    /// Downward direction.
    Down,
    /// Leftward direction.
    Left,
    /// Rightward direction.
    Right,
}

impl Direction {
    /// Parses a direction string (`up`, `down`, `left`, `right`), case-insensitively.
    ///
    /// # Errors
    ///
    /// Returns [`CliError`] if the token is not a recognized direction.
    pub fn parse(raw: &str) -> Result<Self, CliError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "up" => Ok(Self::Up),
            "down" => Ok(Self::Down),
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            other => Err(CliError::bad_request(
                "bad_request",
                format!("unknown direction \"{other}\": expected up, down, left, or right"),
            )),
        }
    }

    /// Returns the lowercase canonical direction label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

/// Optional target scope for `phone doctor [ios|android|cloud]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoctorTarget {
    /// Check all local drivers (and cloud if `--cloud` is set).
    All,
    /// Check iOS drivers only.
    Ios,
    /// Check Android `adb` driver only.
    Android,
    /// Check Lusor Cloud auth and connectivity only.
    Cloud,
}

/// Parsed `phone tap` specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapSpec {
    /// Resolved target (`Ref`, `Selector`, or `Coords`).
    pub target: Target,
}

/// Parsed `phone type` specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeSpec {
    /// Text to type into the field.
    pub text: String,
    /// Optional target element to focus/fill (`--ref` or `--text`/`--desc`/`--res`).
    pub target: Option<Target>,
    /// Whether to clear the field before typing.
    pub clear: bool,
    /// Whether to press Enter after typing.
    pub submit: bool,
}

/// Parsed `phone swipe` specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwipeSpec {
    /// Explicit coordinate swipe `(start -> end)`.
    Coords {
        /// Starting screen point.
        start: Point,
        /// Ending screen point.
        end: Point,
        /// Swipe duration in milliseconds.
        duration_ms: u32,
    },
    /// Directional swipe computed from screen dimensions.
    Directed {
        /// Swipe direction.
        direction: Direction,
        /// Swipe duration in milliseconds.
        duration_ms: u32,
    },
}

/// Parsed `phone cdp` subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CdpAction {
    /// List open Chrome/WebView tabs.
    Tabs {
        /// Optional local TCP port.
        port: Option<u16>,
    },
    /// Print the `DevTools` WebSocket debugger URL.
    Ws {
        /// Optional local TCP port.
        port: Option<u16>,
    },
    /// Evaluate a JavaScript expression in the active or selected tab.
    Eval {
        /// JavaScript expression to evaluate.
        expression: String,
        /// Optional local TCP port.
        port: Option<u16>,
        /// Optional tab ID or 0-based tab index.
        tab: Option<String>,
    },
    /// Read the active tab URL, or navigate it when `target_url` is provided.
    Url {
        /// Optional URL to navigate to.
        target_url: Option<String>,
        /// Optional local TCP port.
        port: Option<u16>,
        /// Optional tab ID or 0-based tab index.
        tab: Option<String>,
    },
}

/// Agent target for `phone skill install --agent <agent>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillAgent {
    /// Claude Code.
    Claude,
    /// `OpenAI` Codex.
    Codex,
    /// Cursor IDE.
    Cursor,
    /// `OpenClaw`.
    OpenClaw,
    /// Hermes agent.
    Hermes,
    /// Pi coding agent.
    Pi,
}

impl SkillAgent {
    /// Parses a supported agent name.
    ///
    /// # Errors
    ///
    /// Returns [`CliError`] when the name is unrecognized.
    pub fn parse(raw: &str) -> Result<Self, CliError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            "cursor" => Ok(Self::Cursor),
            "openclaw" => Ok(Self::OpenClaw),
            "hermes" => Ok(Self::Hermes),
            "pi" => Ok(Self::Pi),
            other => Err(CliError::bad_request(
                "bad_request",
                format!(
                    "unknown --agent \"{other}\": expected claude, codex, cursor, openclaw, hermes, or pi"
                ),
            )),
        }
    }

    /// Returns the canonical lowercase agent identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::OpenClaw => "openclaw",
            Self::Hermes => "hermes",
            Self::Pi => "pi",
        }
    }
}

/// Install scope for `phone skill install`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SkillScope {
    /// Install into the user's home directory (`~/.claude/skills/...`).
    #[default]
    User,
    /// Install into the current working directory (`./.claude/skills/...`).
    Project,
}

impl SkillScope {
    /// Parses `user` or `project`.
    ///
    /// # Errors
    ///
    /// Returns [`CliError`] for any other value.
    pub fn parse(raw: &str) -> Result<Self, CliError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "user" => Ok(Self::User),
            "project" => Ok(Self::Project),
            other => Err(CliError::bad_request(
                "bad_request",
                format!("unknown --scope \"{other}\": expected user or project"),
            )),
        }
    }

    /// Returns the canonical lowercase scope name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Project => "project",
        }
    }
}

/// Sub-action for `phone skill`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillAction {
    /// Print the `SKILL.md` text.
    Show,
    /// Write `SKILL.md` into the resolved agent or target directory.
    Install {
        /// Optional named agent destination.
        agent: Option<SkillAgent>,
        /// Install scope (`user` or `project`).
        scope: SkillScope,
        /// Optional explicit target directory.
        target: Option<String>,
    },
}

/// Parsed CLI command.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Show usage help.
    Help(Option<String>),
    /// Show CLI version.
    Version,
    /// `phone devices`
    Devices,
    /// `phone doctor [ios|android|cloud]`
    Doctor(DoctorTarget),
    /// `phone snapshot` (alias `tree`)
    Snapshot {
        /// Filter output to interactive elements while preserving stamped refs.
        interactive: bool,
    },
    /// `phone tap ...`
    Tap(TapSpec),
    /// `phone type ...`
    Type(TypeSpec),
    /// `phone swipe ...`
    Swipe(SwipeSpec),
    /// `phone scroll <dir> [--amount <f>]`
    Scroll {
        /// Direction to scroll content.
        direction: Direction,
        /// Fraction of screen dimension to travel (`0.05..=0.95`, default `0.6`).
        amount: f64,
    },
    /// `phone press <key>`
    Press {
        /// Canonical key name.
        key: String,
    },
    /// `phone open <app-or-url>`
    Open {
        /// App name, package/bundle ID, or URL.
        target: String,
    },
    /// `phone screenshot [path] [--base64]`
    Screenshot {
        /// Optional file path to save PNG bytes.
        path: Option<String>,
        /// Include base64-encoded PNG data in output.
        base64: bool,
    },
    /// `phone cdp <tabs|ws|eval|url>`
    Cdp(CdpAction),
    /// `phone skill [show|install]`
    Skill(SkillAction),
    /// `phone mcp`
    Mcp,
}

/// Fully parsed CLI invocation.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedCli {
    /// Extracted global options.
    pub global: GlobalOptions,
    /// Parsed command to execute.
    pub command: Command,
}

/// Parses a slice of CLI arguments (excluding `argv[0]`).
///
/// # Errors
///
/// Returns exit-2 [`CliError`] on unrecognized flags, missing values, or malformed arguments.
#[allow(clippy::too_many_lines)]
pub fn parse_args(args: &[String]) -> Result<ParsedCli, CliError> {
    let mut global = GlobalOptions::default();
    let mut rest: Vec<String> = Vec::with_capacity(args.len());
    let mut want_help = false;
    let mut want_version = false;
    let mut after_double_dash = false;
    let mut idx = 0usize;

    while idx < args.len() {
        let arg = args[idx].as_str();
        if after_double_dash {
            rest.push(args[idx].clone());
            idx += 1;
            continue;
        }
        if arg == "--" {
            after_double_dash = true;
            rest.push(args[idx].clone());
            idx += 1;
            continue;
        }

        match arg {
            "-h" | "--help" => {
                want_help = true;
                idx += 1;
            }
            "-V" | "--version" => {
                want_version = true;
                idx += 1;
            }
            "--cloud" => {
                global.cloud = true;
                idx += 1;
            }
            "--json" => {
                global.json = true;
                idx += 1;
            }
            "-d" | "--device" => {
                let val = take_next_value(args, &mut idx, arg)?;
                set_unique(&mut global.device, val, "--device")?;
            }
            "--platform" => {
                let val = take_next_value(args, &mut idx, arg)?;
                let plat = parse_platform(&val)?;
                if global.platform.is_some() {
                    return Err(CliError::bad_request(
                        "bad_request",
                        "--platform is given more than once",
                    ));
                }
                global.platform = Some(plat);
            }
            "--wda-url" => {
                let val = take_next_value(args, &mut idx, arg)?;
                set_unique(&mut global.wda_url, val, "--wda-url")?;
            }
            "--session" | "--id" => {
                let val = take_next_value(args, &mut idx, arg)?;
                set_unique(&mut global.session, val, "--session")?;
            }
            _ => {
                if let Some(val) = arg
                    .strip_prefix("--device=")
                    .or_else(|| arg.strip_prefix("-d="))
                {
                    set_unique(
                        &mut global.device,
                        require_non_empty(val, "--device")?,
                        "--device",
                    )?;
                    idx += 1;
                } else if let Some(val) = arg.strip_prefix("--platform=") {
                    let plat = parse_platform(val)?;
                    if global.platform.is_some() {
                        return Err(CliError::bad_request(
                            "bad_request",
                            "--platform is given more than once",
                        ));
                    }
                    global.platform = Some(plat);
                    idx += 1;
                } else if let Some(val) = arg.strip_prefix("--wda-url=") {
                    set_unique(
                        &mut global.wda_url,
                        require_non_empty(val, "--wda-url")?,
                        "--wda-url",
                    )?;
                    idx += 1;
                } else if let Some(val) = arg
                    .strip_prefix("--session=")
                    .or_else(|| arg.strip_prefix("--id="))
                {
                    set_unique(
                        &mut global.session,
                        require_non_empty(val, "--session")?,
                        "--session",
                    )?;
                    idx += 1;
                } else {
                    rest.push(args[idx].clone());
                    idx += 1;
                }
            }
        }
    }

    if want_version {
        return Ok(ParsedCli {
            global,
            command: Command::Version,
        });
    }

    let first_verb = rest.first().filter(|s| !s.starts_with('-')).cloned();
    if want_help || rest.is_empty() {
        return Ok(ParsedCli {
            global,
            command: Command::Help(first_verb),
        });
    }

    let verb = rest[0].as_str();
    let tail = &rest[1..];
    let command = match verb {
        "devices" => parse_devices(tail)?,
        "doctor" => parse_doctor(tail)?,
        "snapshot" | "tree" => parse_snapshot(tail)?,
        "tap" => Command::Tap(parse_tap(tail)?),
        "type" => Command::Type(parse_type(tail)?),
        "swipe" => Command::Swipe(parse_swipe(tail)?),
        "scroll" => parse_scroll(tail)?,
        "press" => parse_press(tail)?,
        "open" => parse_open(tail)?,
        "screenshot" => parse_screenshot(tail)?,
        "cdp" => Command::Cdp(parse_cdp(tail)?),
        "skill" => Command::Skill(parse_skill(tail)?),
        "mcp" => parse_mcp(tail)?,
        other if other.starts_with('-') => {
            return Err(CliError::bad_request(
                "unsupported_option",
                format!("unknown option \"{other}\""),
            ));
        }
        other => {
            return Err(CliError::bad_request(
                "unknown_command",
                format!("unknown command \"{other}\"; run `phone --help` to list commands"),
            ));
        }
    };

    Ok(ParsedCli { global, command })
}

/// Returns help text for the root command or a specific subcommand.
#[must_use]
pub fn usage_for(verb: Option<&str>) -> &'static str {
    match verb {
        Some("devices") => "Usage: phone devices [--cloud] [--wda-url <url>] [--json]\n",
        Some("doctor") => "Usage: phone doctor [ios|android|cloud] [--wda-url <url>] [--cloud] [--json]\n",
        Some("snapshot" | "tree") => "Usage: phone snapshot [--interactive|-i] [--device <id>] [--platform <ios|android>] [--cloud] [--json]\n",
        Some("tap") => "Usage: phone tap <ref> [--seq <n>]\n       phone tap <x> <y>\n       phone tap --text|--desc|--res <val> [--index <n>]\n",
        Some("type") => "Usage: phone type <text> [--ref <eN> [--seq <n>] | --text|--desc|--res <val> [--index <n>]] [--clear] [--submit]\n",
        Some("swipe") => "Usage: phone swipe <up|down|left|right> [--ms <n>]\n       phone swipe <x1> <y1> <x2> <y2> [--ms <n>]\n",
        Some("scroll") => "Usage: phone scroll <up|down|left|right> [--amount <0.05..0.95>]\n",
        Some("press") => "Usage: phone press <home|back|enter|backspace|tab|escape|up|down|left|right|recent|search|volume-up|volume-down|power>\n",
        Some("open") => "Usage: phone open <app-name|bundle-id|package-name|url>\n",
        Some("screenshot") => "Usage: phone screenshot [path] [--base64]\n",
        Some("cdp") => "Usage: phone cdp <tabs|ws|url [new-url]|eval <js>> [--port <n>] [--tab <id-or-index>]\n",
        Some("skill") => "Usage: phone skill [show|install] [--agent claude|codex|cursor|openclaw|hermes|pi] [--scope user|project] [--target <dir>]\n",
        Some("mcp") => "Usage: phone mcp [--device <id>] [--platform <ios|android>] [--wda-url <url>] [--cloud]\n",
        _ => ROOT_USAGE,
    }
}

fn take_next_value(args: &[String], idx: &mut usize, flag: &str) -> Result<String, CliError> {
    let Some(val) = args.get(*idx + 1) else {
        return Err(CliError::bad_request(
            "bad_request",
            format!("{flag} requires a value"),
        ));
    };
    *idx += 2;
    require_non_empty(val, flag)
}

fn take_opt_value(args: &[String], idx: &mut usize, flag: &str) -> Result<String, CliError> {
    let arg = args[*idx].as_str();
    if let Some((_, val)) = arg.split_once('=') {
        *idx += 1;
        return require_non_empty(val, flag);
    }
    take_next_value(args, idx, flag)
}

fn require_non_empty(val: &str, flag: &str) -> Result<String, CliError> {
    if val.trim().is_empty() {
        return Err(CliError::bad_request(
            "bad_request",
            format!("{flag} requires a non-empty value"),
        ));
    }
    Ok(val.to_string())
}

fn set_unique(slot: &mut Option<String>, value: String, flag: &str) -> Result<(), CliError> {
    if slot.is_some() {
        return Err(CliError::bad_request(
            "bad_request",
            format!("{flag} is given more than once"),
        ));
    }
    *slot = Some(value);
    Ok(())
}

fn parse_platform(raw: &str) -> Result<Platform, CliError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ios" | "iphone" => Ok(Platform::Ios),
        "android" => Ok(Platform::Android),
        other => Err(CliError::bad_request(
            "bad_request",
            format!("unknown --platform \"{other}\": expected ios or android"),
        )),
    }
}

fn parse_devices(args: &[String]) -> Result<Command, CliError> {
    if let Some(first) = args.first() {
        return Err(CliError::bad_request(
            "bad_request",
            format!("devices takes no arguments (got \"{first}\")"),
        ));
    }
    Ok(Command::Devices)
}

fn parse_mcp(args: &[String]) -> Result<Command, CliError> {
    if let Some(first) = args.first() {
        return Err(CliError::bad_request(
            "bad_request",
            format!("mcp takes no positional arguments (got \"{first}\")"),
        ));
    }
    Ok(Command::Mcp)
}

fn parse_doctor(args: &[String]) -> Result<Command, CliError> {
    if args.is_empty() {
        return Ok(Command::Doctor(DoctorTarget::All));
    }
    if args.len() > 1 {
        return Err(CliError::bad_request(
            "bad_request",
            format!("doctor accepts at most one target (got \"{}\")", args[1]),
        ));
    }
    let target = match args[0].trim().to_ascii_lowercase().as_str() {
        "ios" | "iphone" => DoctorTarget::Ios,
        "android" => DoctorTarget::Android,
        "cloud" => DoctorTarget::Cloud,
        other => {
            return Err(CliError::bad_request(
                "bad_request",
                format!("unknown doctor target \"{other}\": expected ios, android, or cloud"),
            ));
        }
    };
    Ok(Command::Doctor(target))
}

fn parse_snapshot(args: &[String]) -> Result<Command, CliError> {
    let mut interactive = false;
    for arg in args {
        match arg.as_str() {
            "-i" | "--interactive" => interactive = true,
            other => {
                return Err(CliError::bad_request(
                    "bad_request",
                    format!("unexpected argument \"{other}\" for snapshot"),
                ));
            }
        }
    }
    Ok(Command::Snapshot { interactive })
}

#[allow(clippy::too_many_lines)]
fn parse_tap(args: &[String]) -> Result<TapSpec, CliError> {
    let mut text: Option<String> = None;
    let mut desc: Option<String> = None;
    let mut res: Option<String> = None;
    let mut index: Option<usize> = None;
    let mut seq: Option<u64> = None;
    let mut ref_flag: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();
    let mut idx = 0usize;

    while idx < args.len() {
        let arg = args[idx].as_str();
        if arg == "--" {
            positionals.extend(args[idx + 1..].iter().cloned());
            break;
        }
        if arg == "--text" || arg.starts_with("--text=") {
            let val = take_opt_value(args, &mut idx, "--text")?;
            set_unique(&mut text, val, "--text")?;
        } else if arg == "--desc" || arg.starts_with("--desc=") {
            let val = take_opt_value(args, &mut idx, "--desc")?;
            set_unique(&mut desc, val, "--desc")?;
        } else if arg == "--res" || arg.starts_with("--res=") {
            let val = take_opt_value(args, &mut idx, "--res")?;
            set_unique(&mut res, val, "--res")?;
        } else if arg == "--ref" || arg.starts_with("--ref=") {
            let val = take_opt_value(args, &mut idx, "--ref")?;
            set_unique(&mut ref_flag, val, "--ref")?;
        } else if arg == "--index" || arg.starts_with("--index=") {
            let val = take_opt_value(args, &mut idx, "--index")?;
            let parsed = val.parse::<usize>().map_err(|_| {
                CliError::bad_request("bad_request", "--index must be a non-negative integer")
            })?;
            index = Some(parsed);
        } else if arg == "--seq" || arg.starts_with("--seq=") {
            let val = take_opt_value(args, &mut idx, "--seq")?;
            let parsed = val.parse::<u64>().map_err(|_| {
                CliError::bad_request("bad_request", "--seq must be a non-negative integer")
            })?;
            seq = Some(parsed);
        } else if arg.starts_with('-') && arg.parse::<i32>().is_err() {
            return Err(CliError::bad_request(
                "unsupported_option",
                format!("unknown option \"{arg}\" for tap"),
            ));
        } else {
            positionals.push(args[idx].clone());
            idx += 1;
        }
    }

    let selector_count =
        usize::from(text.is_some()) + usize::from(desc.is_some()) + usize::from(res.is_some());
    if selector_count > 1 {
        return Err(CliError::bad_request(
            "bad_request",
            "pass only one of --text, --desc, or --res",
        ));
    }

    if selector_count == 1 {
        if !positionals.is_empty() || ref_flag.is_some() || seq.is_some() {
            return Err(CliError::bad_request(
                "bad_request",
                "do not combine --text/--desc/--res with positional ref/coords or --seq",
            ));
        }
        let mut sel = if let Some(v) = text {
            Selector::text(v)
        } else if let Some(v) = desc {
            Selector::desc(v)
        } else {
            Selector::res(res.unwrap_or_default())
        };
        if let Some(i) = index {
            sel = sel.with_index(i);
        }
        return Ok(TapSpec {
            target: Target::Selector(sel),
        });
    }

    if index.is_some() {
        return Err(CliError::bad_request(
            "bad_request",
            "--index requires --text, --desc, or --res",
        ));
    }

    if let Some(r) = ref_flag {
        if !positionals.is_empty() {
            return Err(CliError::bad_request(
                "bad_request",
                "do not combine --ref with positional arguments",
            ));
        }
        validate_ref_syntax(&r, seq)?;
        return Ok(TapSpec {
            target: Target::Ref { r#ref: r, seq },
        });
    }

    match positionals.len() {
        1 => {
            let r = positionals.remove(0);
            validate_ref_syntax(&r, seq)?;
            Ok(TapSpec {
                target: Target::Ref { r#ref: r, seq },
            })
        }
        2 => {
            if seq.is_some() {
                return Err(CliError::bad_request(
                    "bad_request",
                    "--seq cannot be combined with x y coordinates",
                ));
            }
            let x = parse_coord(&positionals[0], "x")?;
            let y = parse_coord(&positionals[1], "y")?;
            Ok(TapSpec {
                target: Target::Coords(Point { x, y }),
            })
        }
        _ => Err(CliError::bad_request(
            "bad_request",
            "tap expects <ref>, <x> <y>, or --text|--desc|--res <val>",
        )),
    }
}

#[allow(clippy::too_many_lines)]
fn parse_type(args: &[String]) -> Result<TypeSpec, CliError> {
    let mut ref_flag: Option<String> = None;
    let mut seq: Option<u64> = None;
    let mut sel_text: Option<String> = None;
    let mut sel_desc: Option<String> = None;
    let mut sel_res: Option<String> = None;
    let mut index: Option<usize> = None;
    let mut clear = false;
    let mut submit = false;
    let mut positionals: Vec<String> = Vec::new();
    let mut idx = 0usize;

    while idx < args.len() {
        let arg = args[idx].as_str();
        if arg == "--" {
            positionals.extend(args[idx + 1..].iter().cloned());
            break;
        }
        if arg == "--clear" {
            clear = true;
            idx += 1;
        } else if arg == "--submit" {
            submit = true;
            idx += 1;
        } else if arg == "--ref" || arg.starts_with("--ref=") {
            let val = take_opt_value(args, &mut idx, "--ref")?;
            set_unique(&mut ref_flag, val, "--ref")?;
        } else if arg == "--seq" || arg.starts_with("--seq=") {
            let val = take_opt_value(args, &mut idx, "--seq")?;
            let parsed = val.parse::<u64>().map_err(|_| {
                CliError::bad_request("bad_request", "--seq must be a non-negative integer")
            })?;
            seq = Some(parsed);
        } else if arg == "--text" || arg.starts_with("--text=") {
            let val = take_opt_value(args, &mut idx, "--text")?;
            set_unique(&mut sel_text, val, "--text")?;
        } else if arg == "--desc" || arg.starts_with("--desc=") {
            let val = take_opt_value(args, &mut idx, "--desc")?;
            set_unique(&mut sel_desc, val, "--desc")?;
        } else if arg == "--res" || arg.starts_with("--res=") {
            let val = take_opt_value(args, &mut idx, "--res")?;
            set_unique(&mut sel_res, val, "--res")?;
        } else if arg == "--index" || arg.starts_with("--index=") {
            let val = take_opt_value(args, &mut idx, "--index")?;
            let parsed = val.parse::<usize>().map_err(|_| {
                CliError::bad_request("bad_request", "--index must be a non-negative integer")
            })?;
            index = Some(parsed);
        } else if arg.starts_with('-') {
            return Err(CliError::bad_request(
                "unsupported_option",
                format!("unknown option \"{arg}\" for type"),
            ));
        } else {
            positionals.push(args[idx].clone());
            idx += 1;
        }
    }

    if positionals.len() != 1 {
        return Err(CliError::bad_request(
            "bad_request",
            "type requires a single <text> argument",
        ));
    }
    let text = positionals.remove(0);
    if text.is_empty() {
        return Err(CliError::bad_request(
            "bad_request",
            "type text must not be empty",
        ));
    }

    let sel_count = usize::from(sel_text.is_some())
        + usize::from(sel_desc.is_some())
        + usize::from(sel_res.is_some());
    if sel_count > 1 || (sel_count > 0 && ref_flag.is_some()) {
        return Err(CliError::bad_request(
            "bad_request",
            "pass at most one target (--ref, --text, --desc, or --res)",
        ));
    }

    let target = if let Some(r) = ref_flag {
        if index.is_some() {
            return Err(CliError::bad_request(
                "bad_request",
                "--index cannot be combined with --ref",
            ));
        }
        validate_ref_syntax(&r, seq)?;
        Some(Target::Ref { r#ref: r, seq })
    } else if sel_count == 1 {
        if seq.is_some() {
            return Err(CliError::bad_request(
                "bad_request",
                "--seq cannot be combined with --text/--desc/--res",
            ));
        }
        let mut sel = if let Some(v) = sel_text {
            Selector::text(v)
        } else if let Some(v) = sel_desc {
            Selector::desc(v)
        } else {
            Selector::res(sel_res.unwrap_or_default())
        };
        if let Some(i) = index {
            sel = sel.with_index(i);
        }
        Some(Target::Selector(sel))
    } else {
        if seq.is_some() || index.is_some() {
            return Err(CliError::bad_request(
                "bad_request",
                "--seq requires --ref and --index requires --text/--desc/--res",
            ));
        }
        None
    };

    Ok(TypeSpec {
        text,
        target,
        clear,
        submit,
    })
}

fn parse_swipe(args: &[String]) -> Result<SwipeSpec, CliError> {
    let mut duration_ms: u32 = 300;
    let mut positionals: Vec<String> = Vec::new();
    let mut idx = 0usize;

    while idx < args.len() {
        let arg = args[idx].as_str();
        if arg == "--ms" || arg.starts_with("--ms=") {
            let val = take_opt_value(args, &mut idx, "--ms")?;
            let parsed = val
                .parse::<u32>()
                .ok()
                .filter(|&n| (1..=60_000).contains(&n))
                .ok_or_else(|| {
                    CliError::bad_request(
                        "bad_request",
                        "--ms must be an integer between 1 and 60000",
                    )
                })?;
            duration_ms = parsed;
        } else if arg.starts_with('-') && arg.parse::<i32>().is_err() {
            return Err(CliError::bad_request(
                "unsupported_option",
                format!("unknown option \"{arg}\" for swipe"),
            ));
        } else {
            positionals.push(args[idx].clone());
            idx += 1;
        }
    }

    match positionals.len() {
        1 => {
            let direction = Direction::parse(&positionals[0])?;
            Ok(SwipeSpec::Directed {
                direction,
                duration_ms,
            })
        }
        4 => {
            let x1 = parse_coord(&positionals[0], "x1")?;
            let y1 = parse_coord(&positionals[1], "y1")?;
            let x2 = parse_coord(&positionals[2], "x2")?;
            let y2 = parse_coord(&positionals[3], "y2")?;
            Ok(SwipeSpec::Coords {
                start: Point { x: x1, y: y1 },
                end: Point { x: x2, y: y2 },
                duration_ms,
            })
        }
        _ => Err(CliError::bad_request(
            "bad_request",
            "swipe expects <up|down|left|right> or <x1> <y1> <x2> <y2>",
        )),
    }
}

fn parse_scroll(args: &[String]) -> Result<Command, CliError> {
    let mut amount: f64 = 0.6;
    let mut positionals: Vec<String> = Vec::new();
    let mut idx = 0usize;

    while idx < args.len() {
        let arg = args[idx].as_str();
        if arg == "--amount" || arg.starts_with("--amount=") {
            let val = take_opt_value(args, &mut idx, "--amount")?;
            let parsed = val
                .parse::<f64>()
                .ok()
                .filter(|&v| v.is_finite() && v > 0.0 && v <= 1.0)
                .ok_or_else(|| {
                    CliError::bad_request(
                        "bad_request",
                        "--amount must be a finite number in (0.0, 1.0]",
                    )
                })?;
            amount = parsed;
        } else if arg.starts_with('-') {
            return Err(CliError::bad_request(
                "unsupported_option",
                format!("unknown option \"{arg}\" for scroll"),
            ));
        } else {
            positionals.push(args[idx].clone());
            idx += 1;
        }
    }

    if positionals.len() != 1 {
        return Err(CliError::bad_request(
            "bad_request",
            "scroll expects a single direction: up, down, left, or right",
        ));
    }
    let direction = Direction::parse(&positionals[0])?;
    Ok(Command::Scroll { direction, amount })
}

/// Normalizes a `phone press <key>` argument into its canonical key name.
///
/// # Errors
///
/// Returns [`CliError`] if the key name is unsupported.
pub fn normalize_press_key_name(raw: &str) -> Result<String, CliError> {
    let key = match raw.trim().to_ascii_lowercase().as_str() {
        "home" => "home",
        "back" => "back",
        "enter" | "return" => "enter",
        "backspace" | "delete" | "del" => "backspace",
        "tab" => "tab",
        "escape" | "esc" => "escape",
        "up" | "arrow-up" | "arrow_up" | "arrowup" => "up",
        "down" | "arrow-down" | "arrow_down" | "arrowdown" => "down",
        "left" | "arrow-left" | "arrow_left" | "arrowleft" => "left",
        "right" | "arrow-right" | "arrow_right" | "arrowright" => "right",
        "recent" | "recents" | "app_switcher" | "app-switcher" => "recent",
        "search" => "search",
        "volume-up" | "volume_up" | "vol-up" | "volup" => "volume-up",
        "volume-down" | "volume_down" | "vol-down" | "voldown" => "volume-down",
        "power" | "lock" => "power",
        other => {
            return Err(CliError::bad_request(
                "bad_request",
                format!(
                    "unsupported key \"{other}\": expected home, back, enter, backspace, tab, escape, up, down, left, right, recent, search, volume-up, volume-down, or power"
                ),
            ));
        }
    };
    Ok(key.to_string())
}

fn parse_press(args: &[String]) -> Result<Command, CliError> {
    if args.len() != 1 {
        return Err(CliError::bad_request(
            "bad_request",
            "press expects a single key name (e.g. home, back, enter, power)",
        ));
    }
    let key = normalize_press_key_name(&args[0])?;
    Ok(Command::Press { key })
}

fn parse_open(args: &[String]) -> Result<Command, CliError> {
    if args.len() != 1 || args[0].trim().is_empty() {
        return Err(CliError::bad_request(
            "bad_request",
            "open expects a single <app-or-url> argument",
        ));
    }
    Ok(Command::Open {
        target: args[0].trim().to_string(),
    })
}

fn parse_screenshot(args: &[String]) -> Result<Command, CliError> {
    let mut base64 = false;
    let mut path: Option<String> = None;

    for arg in args {
        match arg.as_str() {
            "--base64" => base64 = true,
            other if other.starts_with('-') => {
                return Err(CliError::bad_request(
                    "unsupported_option",
                    format!("unknown option \"{other}\" for screenshot"),
                ));
            }
            other => {
                if path.is_some() {
                    return Err(CliError::bad_request(
                        "bad_request",
                        "screenshot accepts at most one output path",
                    ));
                }
                path = Some(other.to_string());
            }
        }
    }

    Ok(Command::Screenshot { path, base64 })
}

fn parse_cdp(args: &[String]) -> Result<CdpAction, CliError> {
    if args.is_empty() {
        return Err(CliError::bad_request(
            "bad_request",
            "cdp expects a subcommand: tabs, ws, eval, or url",
        ));
    }
    let sub = args[0].as_str();
    let mut port: Option<u16> = None;
    let mut tab: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();
    let mut idx = 1usize;

    while idx < args.len() {
        let arg = args[idx].as_str();
        if arg == "--" {
            positionals.extend(args[idx + 1..].iter().cloned());
            break;
        }
        if arg == "--port" || arg.starts_with("--port=") {
            let val = take_opt_value(args, &mut idx, "--port")?;
            let parsed = val.parse::<u16>().ok().filter(|&p| p > 0).ok_or_else(|| {
                CliError::bad_request("bad_request", "--port must be an integer from 1 to 65535")
            })?;
            port = Some(parsed);
        } else if arg == "--tab" || arg.starts_with("--tab=") {
            let val = take_opt_value(args, &mut idx, "--tab")?;
            set_unique(&mut tab, val, "--tab")?;
        } else if arg.starts_with('-') {
            return Err(CliError::bad_request(
                "unsupported_option",
                format!("unknown option \"{arg}\" for cdp"),
            ));
        } else {
            positionals.push(args[idx].clone());
            idx += 1;
        }
    }

    match sub {
        "tabs" => {
            if !positionals.is_empty() {
                return Err(CliError::bad_request(
                    "bad_request",
                    "cdp tabs takes no positional arguments",
                ));
            }
            Ok(CdpAction::Tabs { port })
        }
        "ws" => {
            if !positionals.is_empty() {
                return Err(CliError::bad_request(
                    "bad_request",
                    "cdp ws takes no positional arguments",
                ));
            }
            Ok(CdpAction::Ws { port })
        }
        "eval" => {
            if positionals.is_empty() {
                return Err(CliError::bad_request(
                    "bad_request",
                    "cdp eval requires a JavaScript expression",
                ));
            }
            Ok(CdpAction::Eval {
                expression: positionals.join(" "),
                port,
                tab,
            })
        }
        "url" => {
            if positionals.len() > 1 {
                return Err(CliError::bad_request(
                    "bad_request",
                    "cdp url accepts at most one URL argument",
                ));
            }
            Ok(CdpAction::Url {
                target_url: positionals.into_iter().next(),
                port,
                tab,
            })
        }
        other => Err(CliError::bad_request(
            "bad_request",
            format!("unknown cdp subcommand \"{other}\": expected tabs, ws, eval, or url"),
        )),
    }
}

fn parse_skill(args: &[String]) -> Result<SkillAction, CliError> {
    let mut sub: Option<&str> = None;
    let mut agent: Option<SkillAgent> = None;
    let mut scope = SkillScope::User;
    let mut target: Option<String> = None;
    let mut idx = 0usize;

    while idx < args.len() {
        let arg = args[idx].as_str();
        if arg == "--agent" || arg.starts_with("--agent=") {
            let val = take_opt_value(args, &mut idx, "--agent")?;
            agent = Some(SkillAgent::parse(&val)?);
        } else if arg == "--scope" || arg.starts_with("--scope=") {
            let val = take_opt_value(args, &mut idx, "--scope")?;
            scope = SkillScope::parse(&val)?;
        } else if arg == "--target" || arg.starts_with("--target=") {
            let val = take_opt_value(args, &mut idx, "--target")?;
            set_unique(&mut target, val, "--target")?;
        } else if arg.starts_with('-') {
            return Err(CliError::bad_request(
                "unsupported_option",
                format!("unknown option \"{arg}\" for skill"),
            ));
        } else if sub.is_none() {
            sub = Some(arg);
            idx += 1;
        } else {
            return Err(CliError::bad_request(
                "bad_request",
                format!("unexpected positional argument \"{arg}\" for skill"),
            ));
        }
    }

    match sub.unwrap_or("show") {
        "show" => {
            if agent.is_some() || target.is_some() {
                return Err(CliError::bad_request(
                    "bad_request",
                    "--agent and --target are only valid with `phone skill install`",
                ));
            }
            Ok(SkillAction::Show)
        }
        "install" => Ok(SkillAction::Install {
            agent,
            scope,
            target,
        }),
        other => Err(CliError::bad_request(
            "bad_request",
            format!("unknown skill subcommand \"{other}\": expected show or install"),
        )),
    }
}

fn validate_ref_syntax(raw: &str, seq: Option<u64>) -> Result<(), CliError> {
    parse_snapshot_ref(raw, seq)
        .map_err(|err| CliError::bad_request("invalid_ref", err.to_string()))?;
    Ok(())
}

fn parse_coord(raw: &str, label: &str) -> Result<i32, CliError> {
    let val = raw.parse::<i32>().map_err(|_| {
        CliError::bad_request(
            "bad_request",
            format!("{label} must be an integer (got \"{raw}\")"),
        )
    })?;
    if val < 0 {
        return Err(CliError::bad_request(
            "bad_request",
            format!("{label} must be non-negative (got {val})"),
        ));
    }
    Ok(val)
}
