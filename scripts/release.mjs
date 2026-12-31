// Builds, signs and uploads a new launcher version (README, „Neue Version herausgeben“).
//   node scripts/release.mjs 0.2.0           echter Kanal: committet, setzt Tag v0.2.0
//   node scripts/release.mjs 0.1.91 --test   Testkanal: ändert keine Datei, kein Commit
// The private update key goes to the Tauri CLI only as a path; this script never reads it.
import { spawn, spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import {
  CHANNELS,
  buildConfigOverride,
  channelVersionBlocker,
  installerName,
  latestJson,
  parseVersion,
  readSignature,
  releaseBlockers,
  remoteUploadCommand,
  setVersion,
  snapshotFiles,
  stepInput,
  uploadPlan,
} from "./release-lib.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const API_URL = "https://api.gamenest.cc";
const FILES = {
  packageJson: path.join(ROOT, "package.json"),
  cargoToml: path.join(ROOT, "src-tauri", "Cargo.toml"),
  tauriConf: path.join(ROOT, "src-tauri", "tauri.conf.json"),
};

const CARGO_LOCK = path.join(ROOT, "src-tauri", "Cargo.lock");

/** Writes the version files back while the release is not out yet (set in step 5). */
let restoreVersionFiles = null;

function fail(message) {
  console.error(`release: ${message}`);
  if (restoreVersionFiles) {
    restoreVersionFiles();
    console.error("release: Versionsnummern in den Dateien zurückgesetzt; die Nummer ist noch frei.");
  }
  process.exit(1);
}

function say(message) {
  console.log(`release: ${message}`);
}

/** Runs a program without a shell; stops the release if it fails. */
function run(command, args, options = {}) {
  const result = spawnSync(command, args, { cwd: ROOT, stdio: "inherit", ...options });
  if (result.error) fail(`${command} ließ sich nicht starten: ${result.error.message}`);
  if (result.status !== 0) fail(`${command} ${args.join(" ")} ist fehlgeschlagen (Code ${result.status}).`);
}

/** For pnpm scripts: pnpm is a .cmd on Windows, which needs a shell. Fixed arguments only. */
function runPnpm(script) {
  run("pnpm", [script], { shell: true });
}

function output(command, args) {
  const result = spawnSync(command, args, { cwd: ROOT, encoding: "utf8" });
  if (result.status !== 0) fail(`${command} ${args.join(" ")} ist fehlgeschlagen.`);
  return result.stdout;
}

async function currentVersion(channel) {
  const response = await fetch(`${CHANNELS[channel].url}/latest.json`, { cache: "no-store" });
  if (response.status === 404) return null;
  if (!response.ok) fail(`latest.json des Kanals „${channel}“ antwortet mit ${response.status}.`);
  return (await response.json()).version;
}

/**
 * Streams one file (`{ path }`) or text (`{ text }`) to CT 124 into a hidden temp file, which
 * goes live only if it arrived with the expected SHA-256 (remoteUploadCommand).
 */
function upload(step, input, expectedSha256) {
  const remote = remoteUploadCommand(step, expectedSha256);
  return new Promise((resolve, reject) => {
    const child = spawn("ssh", ["host1", remote], { stdio: ["pipe", "inherit", "inherit"] });
    child.on("error", reject);
    child.on("close", (code) =>
      code === 0 ? resolve() : reject(new Error(`Upload nach ${step.final} (Code ${code}): nichts davon ist online.`)),
    );
    if ("text" in input) child.stdin.end(input.text);
    else fs.createReadStream(input.path).on("error", reject).pipe(child.stdin);
  });
}

const sha256 = (bytes) => crypto.createHash("sha256").update(bytes).digest("hex");

async function main() {
  const args = process.argv.slice(2);
  const channel = args.includes("--test") ? "test" : "live";
  const version = args.find((a) => !a.startsWith("--"));
  if (!version) fail("Aufruf: node scripts/release.mjs <version> [--test]");
  try {
    parseVersion(version);
  } catch (error) {
    fail(error.message);
  }

  // 1. A real release comes from a clean main, under a number that has no tag yet.
  const blockers = releaseBlockers({
    channel,
    porcelain: output("git", ["status", "--porcelain"]),
    branch: output("git", ["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
    tagExists: spawnSync("git", ["rev-parse", "-q", "--verify", `refs/tags/v${version}`], { cwd: ROOT }).status === 0,
  });
  if (blockers.length) fail(blockers.join(" "));

  // 2. Tests green.
  run("cargo", ["test", "--quiet"], { cwd: path.join(ROOT, "src-tauri") });
  runPnpm("check");
  runPnpm("test");
  runPnpm("test:release");

  // 3. Higher than what the channel has; test versions below the live one.
  const current = await currentVersion(channel);
  const live = channel === "live" ? current : await currentVersion("live");
  const versionBlocker = channelVersionBlocker({ channel, version, current, live });
  if (versionBlocker) fail(versionBlocker);
  say(`Kanal „${channel}“: ${current ?? "noch keine Version"} → ${version}`);

  // 4. The key: only its path, and its public half must be the one the launcher trusts.
  const keyPath = process.env.GAMENEST_UPDATE_KEY || path.join(os.homedir(), ".tauri", "gamenest-studio-updates.key");
  if (!fs.existsSync(keyPath)) fail(`Update-Schlüssel nicht gefunden: ${keyPath}`);
  const trusted = JSON.parse(fs.readFileSync(FILES.tauriConf, "utf8")).plugins?.updater?.pubkey ?? "";
  const pubPath = `${keyPath}.pub`;
  if (!fs.existsSync(pubPath) || fs.readFileSync(pubPath, "utf8").trim() !== trusted.trim()) {
    fail(`Der öffentliche Schlüssel in tauri.conf.json passt nicht zu ${pubPath}.`);
  }

  // 5. Real releases carry the version in their files. Until latest.json is online, any
  //    failure puts the files (and the Cargo.lock the build touches) back as they were.
  if (channel === "live") {
    restoreVersionFiles = snapshotFiles([...Object.values(FILES), CARGO_LOCK]);
    const texts = Object.fromEntries(Object.entries(FILES).map(([k, p]) => [k, fs.readFileSync(p, "utf8")]));
    const updated = setVersion(texts, version);
    for (const [k, p] of Object.entries(FILES)) fs.writeFileSync(p, updated[k]);
  }

  // 6. Build and sign.
  const override = buildConfigOverride(channel, version);
  const tauri = path.join(ROOT, "node_modules", "@tauri-apps", "cli", "tauri.js");
  run(process.execPath, [tauri, "build", ...(override ? ["--config", override] : [])], {
    env: {
      ...process.env,
      GAMENEST_API_URL: API_URL,
      TAURI_SIGNING_PRIVATE_KEY: keyPath,
      TAURI_SIGNING_PRIVATE_KEY_PASSWORD: "",
    },
  });

  // 7. What the build made.
  const installer = path.join(ROOT, "src-tauri", "target", "release", "bundle", "nsis", `GameNest Studio_${version}_x64-setup.exe`);
  if (!fs.existsSync(installer)) fail(`Installer fehlt: ${installer}`);
  const signature = readSignature(`${installer}.sig`);
  const localHash = sha256(fs.readFileSync(installer));

  // 8. Upload: installer first, latest.json last. Each goes live only after its SHA-256 checked
  //    out on the server, so nothing truncated is ever fetched (Cloudflare keeps an installer
  //    URL for a year).
  const json = latestJson({ version, signature, channel, pubDate: new Date().toISOString() });
  for (const step of uploadPlan({ channel, version })) {
    say(`lade hoch: ${step.final}`);
    const input = stepInput(step, { installerPath: installer, json });
    await upload(step, input, "text" in input ? sha256(input.text) : localHash);
  }

  // 9. The release is out: from here on the files keep the new version. Real releases: commit, tag.
  restoreVersionFiles = null;
  if (channel === "live") {
    run("git", ["add", "package.json", "src-tauri/Cargo.toml", "src-tauri/Cargo.lock", "src-tauri/tauri.conf.json"]);
    run("git", ["commit", "-m", `release: v${version}`]);
    run("git", ["tag", `v${version}`]);
  }

  // 10. Check from the outside, as a launcher sees it.
  const online = await (await fetch(`${CHANNELS[channel].url}/latest.json`, { cache: "no-store" })).json();
  if (online.version !== version) fail(`latest.json nennt ${online.version}, nicht ${version}.`);
  const response = await fetch(`${CHANNELS[channel].url}/${installerName(version)}`);
  if (!response.ok) fail(`Installer antwortet mit ${response.status}.`);
  if (sha256(Buffer.from(await response.arrayBuffer())) !== localHash) fail("Der geladene Installer weicht vom gebauten ab.");

  say(`Version ${version} ist auf dem Kanal „${channel}“. Launcher holen sie beim nächsten Start.`);
}

main().catch((error) => fail(error.message));
