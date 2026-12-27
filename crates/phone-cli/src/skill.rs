//! `phone skill [show|install]` command.
//!
//! Reads `PHONE_CLI_SKILLS_DIR` or an adjacent `skills/phone/SKILL.md` file when shipped
//! alongside the CLI or package, falling back to the full embedded skill docs compiled into
//! the binary. Installing always writes `SKILL.md` and all companion docs
//! (`onboarding.md`, `install.md`, `setup-prompt.md`).

use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::cli::{SkillAction, SkillAgent, SkillScope};
use crate::output::{CliError, CommandOutput};

/// Environment variable pointing at a `skills/phone` directory containing `SKILL.md`.
pub const SKILLS_DIR_ENV: &str = "PHONE_CLI_SKILLS_DIR";

/// Companion markdown files installed alongside `SKILL.md`.
pub const SIBLING_SKILL_DOCS: &[&str] = &["onboarding.md", "install.md", "setup-prompt.md"];

/// Full embedded `SKILL.md` compiled into the binary from `skills/phone/SKILL.md`.
pub const BUILTIN_SKILL_MD: &str =
    include_str!(concat!(env!("OUT_DIR"), "/bundled_skills/SKILL.md"));

/// Full embedded companion markdown docs compiled into the binary from `skills/phone/`.
pub const BUILTIN_SIBLING_DOCS: &[(&str, &str)] = &[
    (
        "onboarding.md",
        include_str!(concat!(env!("OUT_DIR"), "/bundled_skills/onboarding.md")),
    ),
    (
        "install.md",
        include_str!(concat!(env!("OUT_DIR"), "/bundled_skills/install.md")),
    ),
    (
        "setup-prompt.md",
        include_str!(concat!(env!("OUT_DIR"), "/bundled_skills/setup-prompt.md")),
    ),
];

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

/// Loads `skills/phone/SKILL.md` from `PHONE_CLI_SKILLS_DIR` or adjacent locations if available,
/// else returns [`BUILTIN_SKILL_MD`].
#[must_use]
pub fn load_skill_markdown() -> LoadedSkill {
    let env_dir = std::env::var(SKILLS_DIR_ENV)
        .ok()
        .map(|raw| raw.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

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

    load_skill_markdown_from(env_dir.as_deref(), &candidates)
}

pub(crate) fn load_skill_markdown_from(
    env_dir: Option<&Path>,
    candidates: &[PathBuf],
) -> LoadedSkill {
    if let Some(dir) = env_dir {
        let candidate = dir.join("SKILL.md");
        if let Ok(content) = fs::read_to_string(&candidate) {
            if !content.trim().is_empty() {
                return LoadedSkill {
                    content,
                    source: "file",
                    source_dir: Some(dir.to_path_buf()),
                };
            }
        }
    }

    for candidate in candidates {
        if let Ok(content) = fs::read_to_string(candidate) {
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

const USER_AGENT_ROOTS: &[(&str, &str, &str)] = &[
    ("claude", ".claude", ".claude/skills/phone/SKILL.md"),
    ("codex", ".codex", ".codex/skills/phone/SKILL.md"),
    ("cursor", ".cursor", ".cursor/skills/phone/SKILL.md"),
    ("gemini", ".gemini", ".gemini/skills/phone/SKILL.md"),
    ("openclaw", ".openclaw", ".openclaw/skills/phone/SKILL.md"),
    ("hermes", ".hermes", ".hermes/skills/phone/SKILL.md"),
    ("pi", ".pi/agent", ".pi/agent/skills/phone/SKILL.md"),
    ("agents", ".agents", ".agents/skills/phone/SKILL.md"),
];

const PROJECT_AGENT_ROOTS: &[(&str, &str, &str)] = &[
    ("claude", ".claude", ".claude/skills/phone/SKILL.md"),
    ("codex", ".codex", ".codex/skills/phone/SKILL.md"),
    ("cursor", ".cursor", ".cursor/skills/phone/SKILL.md"),
    ("gemini", ".gemini", ".gemini/skills/phone/SKILL.md"),
    ("openclaw", ".openclaw", ".openclaw/skills/phone/SKILL.md"),
    ("hermes", ".hermes", ".hermes/skills/phone/SKILL.md"),
    ("pi", ".pi", ".pi/skills/phone/SKILL.md"),
    ("agents", ".agents", ".agents/skills/phone/SKILL.md"),
];

/// Single resolved destination for `phone skill install`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillInstallTarget {
    /// Detected or explicitly selected agent label (`claude`, `codex`, `gemini`, `agents`, ...).
    pub agent: Option<&'static str>,
    /// Target `SKILL.md` file path.
    pub path: PathBuf,
}

/// Full destination set returned by [`resolve_install_targets`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedInstallTargets {
    /// Deduplicated list of skill bundle destinations to install into.
    pub targets: Vec<SkillInstallTarget>,
    /// `true` when destinations were auto-detected from existing agent directories on disk.
    pub auto_detected: bool,
}

fn target_dir_to_skill_path(raw_target: &str) -> PathBuf {
    let base = PathBuf::from(raw_target);
    if base.file_name().is_some_and(|n| n == "phone") {
        base.join("SKILL.md")
    } else {
        base.join("phone").join("SKILL.md")
    }
}

fn scope_root(scope: SkillScope) -> Result<PathBuf, CliError> {
    match scope {
        SkillScope::User => std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .ok_or_else(|| {
                CliError::runtime("io_error", "HOME directory is not set; pass --target <dir>")
            }),
        SkillScope::Project => std::env::current_dir().map_err(|err| {
            CliError::runtime(
                "io_error",
                format!("failed to read current directory: {err}"),
            )
        }),
    }
}

fn agent_rel_skill_path(agent: Option<SkillAgent>, scope: SkillScope) -> &'static Path {
    match (agent, scope) {
        (Some(SkillAgent::Claude), _) => Path::new(".claude/skills/phone/SKILL.md"),
        (Some(SkillAgent::Codex), _) => Path::new(".codex/skills/phone/SKILL.md"),
        (Some(SkillAgent::Cursor), _) => Path::new(".cursor/skills/phone/SKILL.md"),
        (Some(SkillAgent::Gemini), _) => Path::new(".gemini/skills/phone/SKILL.md"),
        (Some(SkillAgent::OpenClaw), _) => Path::new(".openclaw/skills/phone/SKILL.md"),
        (Some(SkillAgent::Hermes), _) => Path::new(".hermes/skills/phone/SKILL.md"),
        (Some(SkillAgent::Pi), SkillScope::User) => Path::new(".pi/agent/skills/phone/SKILL.md"),
        (Some(SkillAgent::Pi), SkillScope::Project) => Path::new(".pi/skills/phone/SKILL.md"),
        (None, _) => Path::new(".agents/skills/phone/SKILL.md"),
    }
}

fn canonical_dedup_key(path: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut cur = path;
    loop {
        if let Ok(canon) = fs::canonicalize(cur) {
            let mut key = canon;
            for part in tail.into_iter().rev() {
                key.push(part);
            }
            return key;
        }
        let Some(name) = cur.file_name() else {
            return path.to_path_buf();
        };
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            return path.to_path_buf();
        };
        if parent.as_os_str().is_empty() {
            return path.to_path_buf();
        }
        cur = parent;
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
        return Ok(target_dir_to_skill_path(raw_target));
    }

    let root = scope_root(scope)?;
    Ok(root.join(agent_rel_skill_path(agent, scope)))
}

/// Resolves one or more `SKILL.md` destinations for `phone skill install`.
///
/// When both `agent` and `target` are `None`, scans existing agent root directories under the
/// selected `scope` (`~/.claude`, `~/.codex`, `~/.cursor`, `~/.gemini`, `~/.openclaw`,
/// `~/.hermes`, `~/.pi/agent` or `.pi`, and `~/.agents`) and returns every detected destination
/// deduplicated. If none exist, falls back to `.agents/skills/phone/SKILL.md`.
///
/// # Errors
///
/// Returns [`CliError`] if the user's home directory or current working directory cannot be read.
pub fn resolve_install_targets(
    agent: Option<SkillAgent>,
    scope: SkillScope,
    target: Option<&str>,
) -> Result<ResolvedInstallTargets, CliError> {
    if let Some(raw_target) = target {
        return Ok(ResolvedInstallTargets {
            targets: vec![SkillInstallTarget {
                agent: agent.map(SkillAgent::as_str),
                path: target_dir_to_skill_path(raw_target),
            }],
            auto_detected: false,
        });
    }

    let root = scope_root(scope)?;
    Ok(resolve_install_targets_in_root(agent, scope, None, &root))
}

pub(crate) fn resolve_install_targets_in_root(
    agent: Option<SkillAgent>,
    scope: SkillScope,
    target: Option<&str>,
    root: &Path,
) -> ResolvedInstallTargets {
    if let Some(raw_target) = target {
        return ResolvedInstallTargets {
            targets: vec![SkillInstallTarget {
                agent: agent.map(SkillAgent::as_str),
                path: target_dir_to_skill_path(raw_target),
            }],
            auto_detected: false,
        };
    }

    if let Some(explicit) = agent {
        return ResolvedInstallTargets {
            targets: vec![SkillInstallTarget {
                agent: Some(explicit.as_str()),
                path: root.join(agent_rel_skill_path(Some(explicit), scope)),
            }],
            auto_detected: false,
        };
    }

    let candidates = match scope {
        SkillScope::User => USER_AGENT_ROOTS,
        SkillScope::Project => PROJECT_AGENT_ROOTS,
    };

    let mut targets = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for &(label, root_rel, skill_rel) in candidates {
        if root.join(root_rel).is_dir() {
            let dest = root.join(skill_rel);
            let dedup_key = canonical_dedup_key(&dest);
            if seen.insert(dedup_key) {
                targets.push(SkillInstallTarget {
                    agent: Some(label),
                    path: dest,
                });
            }
        }
    }

    if !targets.is_empty() {
        return ResolvedInstallTargets {
            targets,
            auto_detected: true,
        };
    }

    ResolvedInstallTargets {
        targets: vec![SkillInstallTarget {
            agent: None,
            path: root.join(agent_rel_skill_path(None, scope)),
        }],
        auto_detected: false,
    }
}

fn is_same_file(a: &Path, b: &Path) -> bool {
    fs::canonicalize(a)
        .ok()
        .zip(fs::canonicalize(b).ok())
        .is_some_and(|(lhs, rhs)| lhs == rhs)
}

/// Writes `SKILL.md` to `dest_skill_md` and writes all companion docs from `source_dir`
/// (falling back to [`BUILTIN_SIBLING_DOCS`] when absent, blank, or when `source_dir` is `None`).
///
/// Returns the list of installed file paths (starting with `dest_skill_md`).
///
/// # Errors
///
/// Returns [`CliError`] if creating directories or reading/writing files fails.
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

    let skip_skill_write = source_dir
        .map(|dir| dir.join("SKILL.md"))
        .is_some_and(|src_skill| {
            is_same_file(&src_skill, dest_skill_md)
                && fs::read_to_string(dest_skill_md)
                    .ok()
                    .is_some_and(|existing| existing == content)
        });
    if !skip_skill_write {
        fs::write(dest_skill_md, content).map_err(|err| {
            CliError::runtime(
                "io_error",
                format!("failed to write {}: {err}", dest_skill_md.display()),
            )
        })?;
    }

    let mut installed = vec![dest_skill_md.to_path_buf()];

    for &(filename, builtin_content) in BUILTIN_SIBLING_DOCS {
        let dst_file = dest_dir.join(filename);
        let src_file = source_dir.map(|dir| dir.join(filename));
        let mut to_write: Option<String> = None;
        let mut preserve_existing = false;

        if let Some(src_file) = src_file.filter(|path| path.is_file()) {
            let same_file = is_same_file(&src_file, &dst_file);
            let text = fs::read_to_string(&src_file).map_err(|err| {
                CliError::runtime(
                    "io_error",
                    format!("failed to read {}: {err}", src_file.display()),
                )
            })?;
            if !text.trim().is_empty() {
                if same_file {
                    preserve_existing = true;
                } else {
                    to_write = Some(text);
                }
            }
        }

        if !preserve_existing {
            let body = to_write.as_deref().unwrap_or(builtin_content);
            fs::write(&dst_file, body).map_err(|err| {
                CliError::runtime(
                    "io_error",
                    format!("failed to write {}: {err}", dst_file.display()),
                )
            })?;
        }

        installed.push(dst_file);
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
            let resolved = resolve_install_targets(*agent, *scope, target.as_deref())?;
            let mut paths: Vec<String> = Vec::with_capacity(resolved.targets.len());
            let mut agents: Vec<&'static str> = Vec::new();
            let mut file_strings: Vec<String> = Vec::new();

            for install_target in &resolved.targets {
                let installed = write_skill_bundle(
                    &install_target.path,
                    &loaded.content,
                    loaded.source_dir.as_deref(),
                )?;
                paths.push(install_target.path.display().to_string());
                if let Some(a) = install_target.agent {
                    agents.push(a);
                }
                file_strings.extend(installed.iter().map(|p| p.display().to_string()));
            }

            let first_path = paths.first().cloned().unwrap_or_default();
            let text = if resolved.targets.len() == 1 {
                format!("ok: installed phone skill to {first_path}")
            } else {
                let mut out = format!(
                    "ok: installed phone skill to {} agent directories:",
                    resolved.targets.len()
                );
                for (install_target, path_str) in resolved.targets.iter().zip(paths.iter()) {
                    let label = install_target.agent.unwrap_or("default");
                    let _ = write!(out, "\n  {label}: {path_str}");
                }
                out
            };

            Ok(CommandOutput::ok(
                text,
                json!({
                    "action": "install",
                    "source": loaded.source,
                    "agent": agent.map(SkillAgent::as_str),
                    "agents": agents,
                    "autoDetected": resolved.auto_detected,
                    "scope": scope.as_str(),
                    "path": first_path,
                    "paths": paths,
                    "files": file_strings,
                }),
            ))
        }
    }
}
