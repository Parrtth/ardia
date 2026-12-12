import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const REPO = fileURLToPath(new URL("../../", import.meta.url));
const SCRIPT = join(REPO, "scripts/ci/tune-runner.sh");

test("tune-runner.sh prints help and rejects unknown flags", () => {
  const help = spawnSync("bash", [SCRIPT, "-h"], { encoding: "utf8" });
  assert.equal(help.status, 0, help.stderr);
  assert.match(help.stdout, /nodiscard/);
  assert.match(help.stdout, /--eatmydata/);
  const bad = spawnSync("bash", [SCRIPT, "--unknown"], { encoding: "utf8" });
  assert.equal(bad.status, 64);
});

test("tune-runner.sh enables nodiscard, sysctl writeback tuning, parallel git checkout, and opt-in eatmydata", () => {
  const text = readFileSync(SCRIPT, "utf8");
  assert.match(text, /mount -o remount,nodiscard \//);
  assert.match(text, /vm\.dirty_background_ratio=50/);
  assert.match(text, /vm\.dirty_ratio=80/);
  assert.match(text, /checkout\.workers 0/);
  assert.match(text, /LD_PRELOAD=/);
  assert.match(text, /if \[ "\$eatmydata" != true \]/);
});

test("gpui.yml, linux.yml and linux-engine-fixtures.yml never enable eatmydata so durability tests and ASan binaries keep clean LD_PRELOAD", () => {
  for (const name of ["gpui.yml", "linux.yml", "linux-engine-fixtures.yml"]) {
    const text = readFileSync(join(REPO, ".github/workflows", name), "utf8");
    assert.doesNotMatch(text, /eatmydata:\s*["']?true["']?/, `${name} must not preload eatmydata`);
  }
});

test("tune-runner composite action resolves the script from github.workspace so subdirectory jobs work", () => {
  const action = readFileSync(join(REPO, ".github/actions/tune-runner/action.yml"), "utf8");
  assert.match(action, /working-directory: \$\{\{ github\.workspace \}\}/);
  assert.match(action, /"\$GITHUB_WORKSPACE\/scripts\/ci\/tune-runner\.sh"/);
});
