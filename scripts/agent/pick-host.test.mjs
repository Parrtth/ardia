import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { hostname, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const pickHost = join(dirname(fileURLToPath(import.meta.url)), "pick-host");
const scratch = mkdtempSync(join(tmpdir(), "pick-host-test-"));
test.after(() => rmSync(scratch, { recursive: true, force: true }));

const stubs = join(scratch, "bin");
mkdirSync(stubs);
const stub = (name, body) => {
  writeFileSync(join(stubs, name), `#!/bin/bash\n${body}\n`);
  chmodSync(join(stubs, name), 0o755);
};
stub(
  "ssh",
  String.raw`if [[ $1 == -G ]]; then
  named=192.0.2.250
  for pair in $STUB_SSH_HOSTNAMES; do [[ $(cut -d= -f1 <<<"$pair") == "$2" ]] && named=$(cut -d= -f2- <<<"$pair"); done
  echo "hostname $named"
  exit 0
fi
for arg; do host=$probe; probe=$arg; done
[[ -n $STUB_PROBED ]] && echo "$host" >> "$STUB_PROBED"
sleep 0.5
STUB_HOST=$host exec bash -c "$probe"`,
);
stub("uptime", "echo '10:00  up 1 day, 2 users, load averages: 1.00 1.00 1.00'");
stub("df", String.raw`printf 'Filesystem 1G-blocks Used Available Capacity Mounted\n/dev/disk3s5 1000 500 400 50%% /\n'`);
stub("sysctl", "echo 10");
stub("pmset", String.raw`if [[ -n $STUB_BATTERY ]]; then echo "Now drawing from 'Battery Power'"; else echo "Now drawing from 'AC Power'"; fi`);
stub("ifconfig", String.raw`printf 'lo0: flags=8049<UP,LOOPBACK>
	inet 127.0.0.1 netmask 0xff000000
en0: flags=8863<UP>
	inet 192.0.2.5 netmask 0xffffff00
'`);
stub("dscacheutil", String.raw`case "$5" in *alias*) echo "name: $5"; echo "ip_address: 192.0.2.5" ;; esac`);
stub(
  "scutil",
  String.raw`[[ $1 == --get ]] && exit 1
echo 'IPv4 network interface information'
if [[ " $STUB_NO_IPV4 " == *" $STUB_HOST "* ]]; then echo '   No IPv4 states found'; else echo '     en0 : flags      : 0x5 (IPv4,DNS)'; fi
echo 'REACH : flags 0x00000002 (Reachable)'`,
);
writeFileSync(join(stubs, "timeout"), "#!/bin/bash\nshift\nexec \"$@\"\n");
chmodSync(join(stubs, "timeout"), 0o755);

const run = (reservations, extra = {}) =>
  new Promise((resolve) => {
    const env = { ...process.env, PATH: `${stubs}:${process.env.PATH}`, PICK_HOSTS: "h1 h2", PICK_HOST_RESERVATIONS: reservations, ...extra };
    for (const [name, value] of Object.entries(env)) if (value === undefined) delete env[name];
    const child = spawn(pickHost, [], { env });
    let out = "";
    child.stdout.on("data", (chunk) => (out += chunk));
    child.on("close", (status) => resolve({ status, host: out.trim() }));
  });

test("two callers started together on one Mac reserve different hosts", async () => {
  const reservations = join(scratch, "reservations");
  const picks = await Promise.all([run(reservations), run(reservations)]);
  assert.deepEqual(picks.map((p) => p.status), [0, 0]);
  assert.deepEqual(picks.map((p) => p.host).sort(), ["h1", "h2"]);
  assert.deepEqual(readFileSync(reservations, "utf8").trim().split("\n").map((line) => line.split(" ")[0]).sort(), ["h1", "h2"]);
});

test("a host whose IPv4 dropped is skipped even when it is the least loaded", async () => {
  const pick = await run(join(scratch, "reservations-ipv4"), { STUB_NO_IPV4: "h1" });
  assert.equal(pick.status, 0);
  assert.equal(pick.host, "h2");
});

test("the default candidates probe mbp1, then the mini2 workhorse, then mini", async () => {
  const probed = join(scratch, "probed");
  const pick = await run(join(scratch, "reservations-default"), { PICK_HOSTS: undefined, STUB_PROBED: probed });
  assert.equal(pick.status, 0);
  assert.equal(pick.host, "mbp1");
  assert.deepEqual(readFileSync(probed, "utf8").trim().split("\n"), ["mbp1", "mini2", "mini"]);
});

const selfAliases = `selfmac=192.0.2.5 selfloop=localhost selfname=${hostname().toUpperCase()} selfalias=selfalias.local`;

test("an alias naming this Mac by address, localhost, its hostname or a name that resolves to it is probed here, not over SSH", async () => {
  const probed = join(scratch, "probed-self");
  const pick = await run(join(scratch, "reservations-self"), {
    PICK_HOSTS: "selfmac selfloop selfname selfalias h2",
    STUB_SSH_HOSTNAMES: selfAliases,
    STUB_PROBED: probed,
  });
  assert.equal(pick.status, 0);
  assert.deepEqual(readFileSync(probed, "utf8").trim().split("\n"), ["h2"]);
});

test("with no host fit to build, the fallback finds this Mac by any of its names", async () => {
  const pick = await run(join(scratch, "reservations-fallback"), {
    PICK_HOSTS: "h1 selfalias h2",
    STUB_SSH_HOSTNAMES: selfAliases,
    STUB_BATTERY: "1",
  });
  assert.equal(pick.status, 0);
  assert.equal(pick.host, "selfalias");
});
