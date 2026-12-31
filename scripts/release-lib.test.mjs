// Tests for the release script's rules (scripts/release-lib.mjs). Run: pnpm test:release
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";

import {
  buildConfigOverride,
  channelVersionBlocker,
  installerName,
  isNewer,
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

test("parse_version_accepts_only_plain_numbers", () => {
  assert.deepEqual(parseVersion("0.2.0"), [0, 2, 0]);
  for (const bad of ["0.2", "v0.2.0", "0.2.0-beta", "0.2.x"]) assert.throws(() => parseVersion(bad));
});

test("is_newer_compares_numerically", () => {
  assert.equal(isNewer("0.2.0", null), true);
  assert.equal(isNewer("0.10.0", "0.9.9"), true);
  assert.equal(isNewer("0.2.0", "0.2.0"), false);
  assert.equal(isNewer("0.1.91", "0.2.0"), false);
});

test("latest_json_points_at_the_channel", () => {
  const j = JSON.parse(
    latestJson({ version: "0.2.0", signature: "SIG", channel: "live", pubDate: "2026-12-09T12:00:00Z" }),
  );
  assert.equal(j.version, "0.2.0");
  assert.equal(j.pub_date, "2026-12-09T12:00:00Z");
  assert.deepEqual(j.platforms["windows-x86_64"], {
    signature: "SIG",
    url: "https://downloads.gamenest.cc/launcher/GameNestStudio_0.2.0_x64-setup.exe",
  });
  assert.equal(installerName("0.2.0"), "GameNestStudio_0.2.0_x64-setup.exe");
});

test("upload_plan_puts_latest_json_last_via_hidden_temp_files", () => {
  const plan = uploadPlan({ channel: "test", version: "0.1.91" });
  assert.deepEqual(
    plan.map((s) => s.source),
    ["installer", "latest"],
  );
  assert.equal(plan.at(-1).final, "/srv/gamenest-downloads/launcher-test/latest.json");
  assert.equal(plan[0].final, "/srv/gamenest-downloads/launcher-test/GameNestStudio_0.1.91_x64-setup.exe");
  for (const s of plan) {
    assert.equal(path.posix.dirname(s.tmp), path.posix.dirname(s.final));
    assert.match(path.posix.basename(s.tmp), /^\./);
  }
});

test("step_input_sends_the_installer_as_a_file_and_latest_json_as_text", () => {
  const [installer, latest] = uploadPlan({ channel: "test", version: "0.1.91" });
  const sources = { installerPath: "C:\\b\\GameNest Studio_0.1.91_x64-setup.exe", json: '{"version":"0.1.91"}\n' };
  assert.deepEqual(stepInput(installer, sources), { path: sources.installerPath });
  assert.deepEqual(stepInput(latest, sources), { text: sources.json });
  assert.throws(() => stepInput({ source: "other" }, sources));
});

test("set_version_changes_only_the_three_version_fields", () => {
  const out = setVersion(
    {
      packageJson: '{\r\n  "name": "x",\r\n  "version": "0.1.0",\r\n  "dependencies": { "a": "0.1.0" }\r\n}\r\n',
      cargoToml: '[package]\r\nname = "x"\r\nversion = "0.1.0"\r\n\r\n[dependencies]\r\ny = { version = "0.1.0" }\r\n',
      tauriConf: '{\r\n  "productName": "GameNest Studio",\r\n  "version": "0.1.0"\r\n}\r\n',
    },
    "0.2.0",
  );
  assert.match(out.packageJson, /"version": "0\.2\.0"/);
  assert.match(out.packageJson, /"a": "0\.1\.0"/);
  assert.match(out.cargoToml, /^version = "0\.2\.0"\r$/m);
  assert.match(out.cargoToml, /y = \{ version = "0\.1\.0" \}/);
  assert.match(out.tauriConf, /"version": "0\.2\.0"\r\n/);
});

test("test_builds_override_version_and_endpoint", () => {
  assert.equal(buildConfigOverride("live", "0.2.0"), null);
  assert.deepEqual(JSON.parse(buildConfigOverride("test", "0.1.91")), {
    version: "0.1.91",
    plugins: { updater: { endpoints: ["https://downloads.gamenest.cc/launcher-test/latest.json"] } },
  });
});

test("read_signature_refuses_a_missing_or_empty_file", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "gn-release-"));
  assert.throws(() => readSignature(path.join(dir, "missing.sig")));
  fs.writeFileSync(path.join(dir, "empty.sig"), "");
  assert.throws(() => readSignature(path.join(dir, "empty.sig")));
  fs.writeFileSync(path.join(dir, "ok.sig"), "SIG\n");
  assert.equal(readSignature(path.join(dir, "ok.sig")), "SIG");
});

test("remote_upload_checks_the_hash_before_the_rename", () => {
  const [step] = uploadPlan({ channel: "test", version: "0.1.93" });
  const hash = "a".repeat(64);
  const cmd = remoteUploadCommand(step, hash);
  assert.ok(cmd.startsWith("pct exec 124 -- sh -c '"));
  assert.ok(cmd.includes(`echo "${hash}  ${step.tmp}" | sha256sum -c --status`));
  assert.ok(cmd.indexOf("sha256sum -c") < cmd.indexOf("mv -f"), "check before rename");
  assert.ok(cmd.indexOf(`cat > ${step.tmp}`) < cmd.indexOf("sha256sum -c"));
  assert.throws(() => remoteUploadCommand(step, "abc"));
  assert.throws(() => remoteUploadCommand({ tmp: "/srv/gamenest-downloads/x y", final: step.final }, hash));
  assert.throws(() => remoteUploadCommand({ tmp: step.tmp, final: "/etc/passwd" }, hash));
});

test("test_versions_stay_below_live", () => {
  assert.equal(channelVersionBlocker({ channel: "live", version: "0.2.0", current: null, live: null }), null);
  assert.match(channelVersionBlocker({ channel: "live", version: "0.2.0", current: "0.2.0", live: "0.2.0" }), /nicht höher/);
  assert.equal(channelVersionBlocker({ channel: "test", version: "0.1.93", current: "0.1.91", live: null }), null);
  assert.equal(channelVersionBlocker({ channel: "test", version: "0.1.93", current: "0.1.91", live: "0.2.0" }), null);
  assert.match(channelVersionBlocker({ channel: "test", version: "0.2.1", current: "0.1.91", live: "0.2.0" }), /unter der echten/);
  assert.match(channelVersionBlocker({ channel: "test", version: "0.2.0", current: "0.1.91", live: "0.2.0" }), /unter der echten/);
});

test("snapshot_restores_the_files", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "gn-release-"));
  const a = path.join(dir, "a.json");
  const b = path.join(dir, "b.toml");
  fs.writeFileSync(a, '{\r\n  "version": "0.1.0"\r\n}\r\n');
  fs.writeFileSync(b, 'version = "0.1.0"\n');
  const restore = snapshotFiles([a, b]);
  fs.writeFileSync(a, "changed");
  fs.writeFileSync(b, "changed");
  restore();
  assert.equal(fs.readFileSync(a, "utf8"), '{\r\n  "version": "0.1.0"\r\n}\r\n');
  assert.equal(fs.readFileSync(b, "utf8"), 'version = "0.1.0"\n');
});

test("live_release_blockers_name_the_files_and_the_tag", () => {
  const [files, tag] = releaseBlockers({
    channel: "live",
    porcelain: "?? docs/superpowers/plans/x.md\n M src/main.ts\n",
    branch: "main",
    tagExists: true,
  });
  assert.match(files, /docs\/superpowers\/plans\/x\.md/);
  assert.match(files, /src\/main\.ts/);
  assert.match(tag, /v-Tag|Tag/);
});

test("live_release_needs_a_clean_main", () => {
  assert.deepEqual(releaseBlockers({ channel: "live", porcelain: "", branch: "main" }), []);
  assert.equal(releaseBlockers({ channel: "live", porcelain: " M src/main.ts\n", branch: "main" }).length, 1);
  assert.equal(releaseBlockers({ channel: "live", porcelain: "", branch: "feat/x" }).length, 1);
  assert.deepEqual(releaseBlockers({ channel: "test", porcelain: " M src/main.ts\n", branch: "feat/x" }), []);
});
