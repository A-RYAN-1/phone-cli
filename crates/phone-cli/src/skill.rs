//! `phone skill [show|install]` command.
//!
//! Reads an adjacent `skills/phone/SKILL.md` file when shipped alongside the CLI or package,
//! falling back to a clean built-in `SKILL.md` with zero external dependencies. When
//! installing from an adjacent `skills/phone/` directory, sibling companion docs
//! (`onboarding.md`, `install.md`, `setup-prompt.md`) are copied alongside `SKILL.md`.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::cli::{SkillAction, SkillAgent, SkillScope};
use crate::output::{CliError, CommandOutput};

/// Companion markdown files copied alongside `SKILL.md` when present in `skills/phone/`.
pub const SIBLING_SKILL_DOCS: &[&str] = &["onboarding.md", "install.md", "setup-prompt.md"];

/// Built-in fallback `SKILL.md` used when no adjacent `skills/phone/SKILL.md` file is present.
pub const BUILTIN_SKILL_MD: &str = "\
---
name: phone
description: Control real iPhones (built-in zero-Xcode iOS 27+) and Android devices locally with zero LLM API keys or on Lusor Cloud (--cloud) using phone-cli.
---

# phone-cli

One `phone` binary controls real iPhones (built-in zero-Xcode, zero-WebDriverAgent iOS 27+ driver over USB, Wi-Fi, or Tailscale, plus optional `--wda-url` over tunnel, iproxy, or simulator), Android devices (Wi-Fi, USB, or emulator via `adb`), and optional Lusor Cloud Phones (`--cloud`) with flat CLI verbs and generational snapshot refs.

## Core loop

1. Discover phones: `phone devices` (or `phone --cloud devices`)
2. Read screen: `phone snapshot` (or `phone snapshot -i` for interactive elements only)
3. Act by ref: `phone tap e0`, `phone type \"hello\" --ref e2 --submit`, `phone scroll down`
4. On `stale_ref`, read the fresh snapshot returned in the error and retry only the refused action.

## Commands

- `phone devices`: list connected iOS, Android, or `--cloud` phones
- `phone doctor [ios|android|cloud]`: check built-in iOS 27+, Android `adb`, or Lusor Cloud readiness
- `phone snapshot [-i]` (alias `tree`): read UI tree stamped with `seq` and `e0..eN` refs
- `phone tap <ref> [--seq <n>] | <x> <y> | --text|--desc|--res <val> [--index <n>]`
- `phone type <text> [--ref <eN> [--seq <n>] | --text|--desc|--res <val>] [--clear] [--submit]`
- `phone swipe <up|down|left|right> [--ms <n>] | <x1> <y1> <x2> <y2> [--ms <n>]`
- `phone scroll <up|down|left|right> [--amount <0.05..0.95>]`
- `phone press <home|back|enter|backspace|tab|escape|up|down|left|right|recent|search|volume-up|volume-down|power>`
- `phone open <app-or-url>`: open app aliases (`settings`, `safari`, `messages`, `photos`, `notes`, `calendar`, `maps`, `phone`, `mail`, `clock`, `calculator`, `app-store`), bundle or package IDs, or `http(s)://` URLs
- `phone screenshot [path] [--base64]`
- `phone cdp <tabs|ws|eval|url>`: inspect or evaluate Android Chrome/WebView or iOS 27+ Safari/WebView via built-in WebInspector
- `phone skill [show|install]`: print or install this skill
- `phone mcp`: start the stdio JSON-RPC 2.0 MCP server

## Global flags (accepted anywhere)

- `-d, --device <id>`: pick a specific phone (serial, UDID, or cloud device ID)
- `--platform <ios|android>`: force platform
- `--wda-url <url>`: optional iPhone WebDriverAgent URL
- `--cloud`: run the same commands on Lusor Cloud Phones (`LUSOR_API_KEY`)
- `--session, --id <name>`: explicit session name
- `--json`: structured JSON output on every command
";

/// Loaded skill markdown plus its source directory if read from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedSkill {
    /// Contents of `SKILL.md`.
    pub content: String,
    /// Source kind (`"file"` or `"builtin"`).
    pub source: &'static str,
    /// Directory holding `SKILL.md` when loaded from disk.
    pub source_dir: Option<PathBuf>,
}

/// Loads `skills/phone/SKILL.md` from adjacent locations if available, else returns [`BUILTIN_SKILL_MD`].
#[must_use]
pub fn load_skill_markdown() -> LoadedSkill {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("skills").join("phone").join("SKILL.md"));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("skills").join("phone").join("SKILL.md"));
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("skills").join("phone").join("SKILL.md"));
    }

    for candidate in candidates {
        if let Ok(content) = fs::read_to_string(&candidate) {
            if !content.trim().is_empty() {
                return LoadedSkill {
                    content,
                    source: "file",
                    source_dir: candidate.parent().map(Path::to_path_buf),
                };
            }
        }
    }
    LoadedSkill {
        content: BUILTIN_SKILL_MD.to_string(),
        source: "builtin",
        source_dir: None,
    }
}

/// Resolves the target `SKILL.md` destination path for `phone skill install`.
///
/// # Errors
///
/// Returns [`CliError`] if the user's home directory cannot be determined when needed.
pub fn resolve_install_path(
    agent: Option<SkillAgent>,
    scope: SkillScope,
    target: Option<&str>,
) -> Result<PathBuf, CliError> {
    if let Some(raw_target) = target {
        let base = PathBuf::from(raw_target);
        if base.file_name().is_some_and(|n| n == "phone") {
            return Ok(base.join("SKILL.md"));
        }
        return Ok(base.join("phone").join("SKILL.md"));
    }

    let root = match scope {
        SkillScope::User => std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .ok_or_else(|| {
                CliError::runtime("io_error", "HOME directory is not set; pass --target <dir>")
            })?,
        SkillScope::Project => std::env::current_dir().map_err(|err| {
            CliError::runtime(
                "io_error",
                format!("failed to read current directory: {err}"),
            )
        })?,
    };

    let rel: &Path = match (agent, scope) {
        (Some(SkillAgent::Claude), _) => Path::new(".claude/skills/phone/SKILL.md"),
        (Some(SkillAgent::Codex), _) => Path::new(".codex/skills/phone/SKILL.md"),
        (Some(SkillAgent::Cursor), _) => Path::new(".cursor/skills/phone/SKILL.md"),
        (Some(SkillAgent::OpenClaw), _) => Path::new(".openclaw/skills/phone/SKILL.md"),
        (Some(SkillAgent::Hermes), _) => Path::new(".hermes/skills/phone/SKILL.md"),
        (Some(SkillAgent::Pi), SkillScope::User) => Path::new(".pi/agent/skills/phone/SKILL.md"),
        (Some(SkillAgent::Pi), SkillScope::Project) => Path::new(".pi/skills/phone/SKILL.md"),
        (None, _) => Path::new(".agents/skills/phone/SKILL.md"),
    };

    Ok(root.join(rel))
}

/// Writes `SKILL.md` to `dest_skill_md` and copies any present companion docs from `source_dir`.
///
/// Returns the list of installed file paths (starting with `dest_skill_md`).
///
/// # Errors
///
/// Returns [`CliError`] if creating directories or writing files fails.
pub fn write_skill_bundle(
    dest_skill_md: &Path,
    content: &str,
    source_dir: Option<&Path>,
) -> Result<Vec<PathBuf>, CliError> {
    let dest_dir = dest_skill_md.parent().ok_or_else(|| {
        CliError::runtime(
            "io_error",
            format!(
                "invalid skill destination path: {}",
                dest_skill_md.display()
            ),
        )
    })?;
    if !dest_dir.as_os_str().is_empty() {
        fs::create_dir_all(dest_dir).map_err(|err| {
            CliError::runtime(
                "io_error",
                format!("failed to create {}: {err}", dest_dir.display()),
            )
        })?;
    }
    fs::write(dest_skill_md, content).map_err(|err| {
        CliError::runtime(
            "io_error",
            format!("failed to write {}: {err}", dest_skill_md.display()),
        )
    })?;

    let mut installed = vec![dest_skill_md.to_path_buf()];

    if let Some(src_dir) = source_dir {
        for &filename in SIBLING_SKILL_DOCS {
            let src_file = src_dir.join(filename);
            if src_file.is_file() {
                let dst_file = dest_dir.join(filename);
                fs::copy(&src_file, &dst_file).map_err(|err| {
                    CliError::runtime(
                        "io_error",
                        format!(
                            "failed to copy {} to {}: {err}",
                            src_file.display(),
                            dst_file.display()
                        ),
                    )
                })?;
                installed.push(dst_file);
            }
        }
    }

    Ok(installed)
}

/// Executes `phone skill [show|install]`.
///
/// # Errors
///
/// Returns [`CliError`] if installing `SKILL.md` fails.
pub fn run_skill(action: &SkillAction) -> Result<CommandOutput, CliError> {
    let loaded = load_skill_markdown();
    match action {
        SkillAction::Show => Ok(CommandOutput::ok(
            loaded.content.clone(),
            json!({
                "action": "show",
                "source": loaded.source,
                "content": loaded.content,
            }),
        )),
        SkillAction::Install {
            agent,
            scope,
            target,
        } => {
            let dest = resolve_install_path(*agent, *scope, target.as_deref())?;
            let installed =
                write_skill_bundle(&dest, &loaded.content, loaded.source_dir.as_deref())?;
            let path_str = dest.display().to_string();
            let file_strings: Vec<String> =
                installed.iter().map(|p| p.display().to_string()).collect();
            Ok(CommandOutput::ok(
                format!("ok: installed phone skill to {path_str}"),
                json!({
                    "action": "install",
                    "source": loaded.source,
                    "agent": agent.map(SkillAgent::as_str),
                    "scope": scope.as_str(),
                    "path": path_str,
                    "files": file_strings,
                }),
            ))
        }
    }
}
