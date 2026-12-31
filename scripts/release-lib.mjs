// The rules of a launcher release, without side effects (tested in release-lib.test.mjs).
// The script that builds and uploads is release.mjs.
import fs from "node:fs";

export const CHANNELS = {
  live: { dir: "/srv/gamenest-downloads/launcher", url: "https://downloads.gamenest.cc/launcher" },
  test: { dir: "/srv/gamenest-downloads/launcher-test", url: "https://downloads.gamenest.cc/launcher-test" },
};

/** "0.2.0" → [0, 2, 0]. Only plain numbers: the Windows installer and the updater compare them. */
export function parseVersion(text) {
  const match = /^(\d+)\.(\d+)\.(\d+)$/.exec(text);
  if (!match) throw new Error(`Versionsnummer muss x.y.z aus Ziffern sein, nicht „${text}“`);
  return match.slice(1).map(Number);
}

/** Whether `candidate` is higher than `current` (`null`: nothing released yet). */
export function isNewer(candidate, current) {
  if (current === null) return true;
  const a = parseVersion(candidate);
  const b = parseVersion(current);
  for (let i = 0; i < 3; i++) {
    if (a[i] !== b[i]) return a[i] > b[i];
  }
  return false;
}

/** The installer's name on the server: no spaces, version in the name, never overwritten. */
export function installerName(version) {
  return `GameNestStudio_${version}_x64-setup.exe`;
}

/** The file the launcher asks at start (tauri-plugin-updater's static format). */
export function latestJson({ version, signature, channel, pubDate }) {
  const body = {
    version,
    notes: "",
    pub_date: pubDate,
    platforms: {
      "windows-x86_64": { signature, url: `${CHANNELS[channel].url}/${installerName(version)}` },
    },
  };
  return `${JSON.stringify(body, null, 2)}\n`;
}

/**
 * The installer first, latest.json last. Each goes to a hidden temp file in the same folder
 * (nginx never serves those) and is then renamed in one step.
 */
export function uploadPlan({ channel, version }) {
  const { dir } = CHANNELS[channel];
  const step = (source, name) => ({ source, tmp: `${dir}/.${name}.tmp`, final: `${dir}/${name}` });
  return [step("installer", installerName(version)), step("latest", "latest.json")];
}

const REMOTE_PATH = /^\/srv\/gamenest-downloads\/[A-Za-z0-9._/-]+$/;

/**
 * The command CT 124 runs for one upload step: receive into the hidden temp file, check its
 * SHA-256, and only then rename it into place. A connection that drops mid-way leaves a
 * truncated temp file that never goes live.
 */
export function remoteUploadCommand({ tmp, final }, sha256) {
  for (const p of [tmp, final]) {
    if (!REMOTE_PATH.test(p)) throw new Error(`unerwarteter Pfad auf dem Server: ${p}`);
  }
  if (!/^[0-9a-f]{64}$/.test(sha256)) throw new Error(`keine SHA-256: ${sha256}`);
  return `pct exec 124 -- sh -c 'cat > ${tmp} && echo "${sha256}  ${tmp}" | sha256sum -c --status && chmod 644 ${tmp} && mv -f ${tmp} ${final}'`;
}

/**
 * Why this version must not go to this channel (`null`: it may). It must be higher than what
 * the channel has. Test versions also stay below the live one: they are signed with the same
 * key, so a higher test build would be a valid update for every real launcher.
 */
export function channelVersionBlocker({ channel, version, current, live }) {
  if (!isNewer(version, current)) return `${version} ist nicht höher als ${current} (Kanal „${channel}“).`;
  if (channel === "test" && live !== null && !isNewer(live, version)) {
    return `Testversionen bleiben unter der echten Version (${live}), ${version} ist es nicht.`;
  }
  return null;
}

/** Keeps the files' current contents; the returned function writes them back. */
export function snapshotFiles(paths) {
  const saved = paths.map((p) => [p, fs.readFileSync(p)]);
  return () => {
    for (const [p, bytes] of saved) fs.writeFileSync(p, bytes);
  };
}

/**
 * What a step sends: the installer as a file (`path`), latest.json as text (`text`).
 * Both are strings, so the kind has to be explicit: a bare string once sent the path itself.
 */
export function stepInput(step, { installerPath, json }) {
  if (step.source === "installer") return { path: installerPath };
  if (step.source === "latest") return { text: json };
  throw new Error(`unbekannter Upload-Schritt: ${step.source}`);
}

/** Sets the version in package.json, Cargo.toml ([package] only) and tauri.conf.json. */
export function setVersion({ packageJson, cargoToml, tauriConf }, version) {
  parseVersion(version);
  const topLevelJson = (text, name) => {
    // The first "version" at two-space indent is the top-level one in both files.
    const re = /^( {2}"version": ")[^"]*(")/m;
    if (!re.test(text)) throw new Error(`${name}: kein "version"-Feld gefunden`);
    return text.replace(re, `$1${version}$2`);
  };
  const packageSection = /(\[package\][^[]*?^version = ")[^"]*(")/ms;
  if (!packageSection.test(cargoToml)) throw new Error('Cargo.toml: kein version = "…" unter [package]');
  return {
    packageJson: topLevelJson(packageJson, "package.json"),
    cargoToml: cargoToml.replace(packageSection, `$1${version}$2`),
    tauriConf: topLevelJson(tauriConf, "tauri.conf.json"),
  };
}

/** A test build gets its version and the test channel's address without touching any file. */
export function buildConfigOverride(channel, version) {
  if (channel === "live") return null;
  return JSON.stringify({
    version,
    plugins: { updater: { endpoints: [`${CHANNELS[channel].url}/latest.json`] } },
  });
}

/** The signature Tauri wrote next to the installer. */
export function readSignature(path) {
  if (!fs.existsSync(path)) throw new Error(`Signatur fehlt: ${path}`);
  const signature = fs.readFileSync(path, "utf8").trim();
  if (!signature) throw new Error(`Signatur ist leer: ${path}`);
  return signature;
}

/**
 * Why a release must not go out. A real release comes from a clean main only (untracked files
 * too: an untracked source file would be built in without being in the commit), and its tag
 * must not exist yet.
 */
export function releaseBlockers({ channel, porcelain, branch, tagExists = false }) {
  if (channel !== "live") return [];
  const blockers = [];
  const files = porcelain
    .split(/\r?\n/)
    .filter((line) => line.trim() !== "")
    .map((line) => line.slice(3));
  if (files.length) blockers.push(`Nicht committet (committen, verschieben oder ignorieren): ${files.join(", ")}.`);
  if (branch !== "main") blockers.push(`Echte Versionen kommen nur von main, nicht von „${branch}“.`);
  if (tagExists) blockers.push("Den Tag dieser Version gibt es schon: die Nummer ist vergeben.");
  return blockers;
}
