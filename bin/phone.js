#!/usr/bin/env node
"use strict";

const { spawnSync } = require("node:child_process");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const RAW_VERSION_OVERRIDE =
  process.env.PHONE_CLI_VERSION && process.env.PHONE_CLI_VERSION.trim();
const RAW_BASE_URL_OVERRIDE =
  process.env.PHONE_CLI_BASE_URL && process.env.PHONE_CLI_BASE_URL.trim();
const DEFAULT_BINARY_VERSION = "0.7.0";
const VERSION = RAW_VERSION_OVERRIDE || DEFAULT_BINARY_VERSION;
const REPO_BASE =
  RAW_BASE_URL_OVERRIDE ||
  "https://github.com/lusor-ai/phone-cli/releases/download";
const HAS_CUSTOM_RELEASE_OVERRIDE = Boolean(
  RAW_VERSION_OVERRIDE || RAW_BASE_URL_OVERRIDE,
);
const SOURCE_BUILD_CMD =
  "git clone https://github.com/lusor-ai/phone-cli && cd phone-cli/crates && cargo build --release -p phone-cli";

const TARGET_MAP = {
  "darwin-arm64": {
    triple: "aarch64-apple-darwin",
    ext: "tar.gz",
    bin: "phone",
    prebuilt: true,
  },
  "darwin-x64": {
    triple: "x86_64-apple-darwin",
    ext: "tar.gz",
    bin: "phone",
    prebuilt: true,
  },
  "linux-x64": {
    triple: "x86_64-unknown-linux-gnu",
    ext: "tar.gz",
    bin: "phone",
    prebuilt: true,
  },
  "linux-arm64": {
    triple: "aarch64-unknown-linux-gnu",
    ext: "tar.gz",
    bin: "phone",
    prebuilt: false,
  },
  "win32-x64": {
    triple: "x86_64-pc-windows-msvc",
    ext: "zip",
    bin: "phone.exe",
    prebuilt: false,
  },
};

function fileExists(p) {
  try {
    return fs.statSync(p).isFile();
  } catch {
    return false;
  }
}

function dirExists(p) {
  try {
    return fs.statSync(p).isDirectory();
  } catch {
    return false;
  }
}

function resolvePlatformTarget() {
  const key = `${process.platform}-${process.arch}`;
  const target = TARGET_MAP[key];
  if (!target) {
    throw new Error(
      `Unsupported platform ${key}. Supported targets: ${Object.keys(TARGET_MAP).join(", ")}.`,
    );
  }
  return { key, ...target };
}

function findLocalBinary(binName) {
  const override = process.env.PHONE_CLI_BIN && process.env.PHONE_CLI_BIN.trim();
  if (override) {
    if (!fileExists(override)) {
      throw new Error(`PHONE_CLI_BIN does not point to an existing file: ${override}`);
    }
    return override;
  }

  const pkgDir = path.resolve(__dirname, "..");
  const candidates = [
    path.join(pkgDir, "bin", binName),
    path.resolve(pkgDir, "..", "..", "crates", "target", "release", binName),
    path.resolve(pkgDir, "..", "..", "crates", "target", "debug", binName),
  ];

  for (const candidate of candidates) {
    if (fileExists(candidate)) {
      return candidate;
    }
  }
  return null;
}

async function fetchBuffer(url) {
  const res = await fetch(url, { redirect: "follow" });
  if (!res.ok) {
    throw new Error(`Download failed (${res.status} ${res.statusText}): ${url}`);
  }
  const ab = await res.arrayBuffer();
  return Buffer.from(ab);
}

function parseExpectedSha256(checksumsText, archiveName) {
  for (const rawLine of checksumsText.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const match = /^([0-9a-fA-F]{64})\s+\*?(.+)$/.exec(line);
    if (!match) continue;
    const [, hash, file] = match;
    if (file === archiveName || path.basename(file) === archiveName) {
      return hash.toLowerCase();
    }
  }
  throw new Error(`Missing SHA-256 entry for ${archiveName} in SHA256SUMS.txt`);
}

function extractArchive(archivePath, destDir, ext) {
  if (ext === "tar.gz") {
    const res = spawnSync("tar", ["-xzf", archivePath, "-C", destDir], {
      stdio: "pipe",
      encoding: "utf8",
    });
    if (res.status !== 0) {
      throw new Error(`tar extraction failed: ${res.stderr || res.stdout || res.status}`);
    }
    return;
  }

  const psCmd = `Expand-Archive -LiteralPath '${archivePath.replace(/'/g, "''")}' -DestinationPath '${destDir.replace(/'/g, "''")}' -Force`;
  const res = spawnSync("powershell", ["-NoProfile", "-Command", psCmd], {
    stdio: "pipe",
    encoding: "utf8",
  });
  if (res.status !== 0) {
    throw new Error(`zip extraction failed: ${res.stderr || res.stdout || res.status}`);
  }
}

async function ensureDownloadedBinary(target) {
  const cacheRoot =
    process.env.PHONE_CLI_CACHE_DIR ||
    path.join(os.homedir(), ".phone-cli", "bin", VERSION, target.key);
  const cachedBin = path.join(cacheRoot, target.bin);
  if (fileExists(cachedBin)) {
    return cachedBin;
  }

  const tag = VERSION.startsWith("v") ? VERSION : `v${VERSION}`;
  if (!target.prebuilt && !HAS_CUSTOM_RELEASE_OVERRIDE) {
    throw new Error(
      `No prebuilt ${tag} binary archive is published for ${target.key} (${target.triple}). Build from source with Rust:\n  ${SOURCE_BUILD_CMD}\nThen run the binary directly or set PHONE_CLI_BIN to its path.`,
    );
  }
  const archiveName = `phone-cli-${tag}-${target.triple}.${target.ext}`;
  const baseUrl = REPO_BASE.replace(/\/+$/, "");
  const archiveUrl = `${baseUrl}/${tag}/${archiveName}`;
  const checksumsUrl = `${baseUrl}/${tag}/SHA256SUMS.txt`;

  const [archiveBuf, checksumsBuf] = await Promise.all([
    fetchBuffer(archiveUrl),
    fetchBuffer(checksumsUrl),
  ]);

  const expected = parseExpectedSha256(checksumsBuf.toString("utf8"), archiveName);
  const actual = createHash("sha256").update(archiveBuf).digest("hex");
  if (actual !== expected) {
    throw new Error(
      `SHA-256 mismatch for ${archiveName}: expected ${expected}, got ${actual}`,
    );
  }

  fs.mkdirSync(cacheRoot, { recursive: true, mode: 0o700 });
  const tmpDir = fs.mkdtempSync(path.join(cacheRoot, ".extract-"));
  const archivePath = path.join(tmpDir, archiveName);

  try {
    fs.writeFileSync(archivePath, archiveBuf);
    extractArchive(archivePath, tmpDir, target.ext);

    const extractedBin = path.join(tmpDir, target.bin);
    if (!fileExists(extractedBin)) {
      throw new Error(`Archive ${archiveName} did not contain ${target.bin}`);
    }
    fs.renameSync(extractedBin, cachedBin);
    if (process.platform !== "win32") {
      fs.chmodSync(cachedBin, 0o755);
    }
    return cachedBin;
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

async function main() {
  const target = resolvePlatformTarget();
  const binPath = findLocalBinary(target.bin) || (await ensureDownloadedBinary(target));

  const bundledSkillsDir = path.join(__dirname, "..", "skills", "phone");
  const hasExplicitSkillsDir = Boolean(
    process.env.PHONE_CLI_SKILLS_DIR && process.env.PHONE_CLI_SKILLS_DIR.trim(),
  );
  const env =
    hasExplicitSkillsDir || !dirExists(bundledSkillsDir)
      ? process.env
      : { ...process.env, PHONE_CLI_SKILLS_DIR: bundledSkillsDir };

  const res = spawnSync(binPath, process.argv.slice(2), {
    stdio: "inherit",
    env,
  });

  if (res.error) {
    console.error(`phone-cli: failed to launch ${binPath}: ${res.error.message}`);
    process.exit(1);
  }
  if (res.signal) {
    process.kill(process.pid, res.signal);
  }
  process.exit(res.status === null ? 1 : res.status);
}

main().catch((err) => {
  console.error(`phone-cli: ${err && err.message ? err.message : String(err)}`);
  process.exit(1);
});
