import { execFileSync, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import path from "node:path";
import { sleep } from "../../../../../scripts/lib/instance.mjs";

const FORM_WAIT_MS = 20_000;
const PASSWORD_FIELD = `document.querySelector("input[type=password]")`;

export const madeUpLogin = () => ({ username: `carry-${randomBytes(4).toString("hex")}`, password: `made-up-${randomBytes(12).toString("hex")}` });

export function loginOf(revealed) {
  const [username, ...rest] = String(revealed ?? "").split(" ");
  const password = rest.join(" ");
  return username && password && password !== "undefined" ? { username, password } : null;
}

export const scrubbed = (text, secrets) => secrets.filter(Boolean).reduce((left, secret) => left.replaceAll(secret, "[hidden]"), String(text));

export const resultLine = (ok, name, detail, secrets) => `${ok ? "PASS" : "FAIL"}  ${scrubbed(name, secrets)}${detail ? `  (${scrubbed(detail, secrets).slice(0, 220)})` : ""}`;

export const signatureProblem = (signature) =>
  /^Signature=adhoc$/m.test(signature) ? null : "the app isn't signed ad hoc, so it would use the real keychain; it wasn't started";

export function commandLineProblem(commandLine) {
  if (String(commandLine ?? "").split(/\s+/).includes("--use-mock-keychain")) return null;
  return `${commandLine ? "the engine doesn't run on the mock keychain" : "the engine didn't say how it was started"}, so no password was saved or read`;
}

export const signatureOf = (app) => spawnSync("codesign", ["-dvv", app], { encoding: "utf8", timeout: 30_000 }).stderr ?? "";

export async function engineCommandLine(instance) {
  const browser = await instance.browser();
  try {
    return (await browser.send("SystemInfo.getInfo", {}, { timeout: 40_000 })).commandLine;
  } finally {
    browser.close();
  }
}

export async function keychainProblem(instance) {
  return commandLineProblem(await engineCommandLine(instance).catch(() => ""));
}

async function tabAt(instance, url, work) {
  const page = await instance.page((target) => target.url === url, { timeout: 10_000 }).catch(() => null);
  if (!page) throw new Error("the login page isn't open");
  try {
    return await work(page);
  } finally {
    page.close();
  }
}

async function within(waitMs, read) {
  for (const end = Date.now() + waitMs; ; await sleep(200)) {
    const value = await read().catch(() => null);
    if (value || Date.now() > end) return value || null;
  }
}

const onPasswordPage = (instance, url, work) => tabAt(instance, url, async (page) => {
  await page.send("Page.navigate", { url: "chrome://password-manager/passwords" });
  try {
    if (!(await within(30_000, () => page.eval(`typeof globalThis.chrome?.passwordsPrivate?.addPassword === "function"`)))) throw new Error("the password page didn't load");
    return await work(page);
  } finally {
    await page.send("Page.navigate", { url });
    await within(10_000, () => page.eval(`location.href === ${JSON.stringify(url)} && document.readyState === "complete"`));
  }
});

export function saveLogin(instance, url, login) {
  const entry = JSON.stringify({ url, username: login.username, password: login.password, note: "", useAccountStore: false });
  return onPasswordPage(instance, url, async (page) => {
    if (await page.eval(`chrome.passwordsPrivate.addPassword(${entry}).then(() => true, () => false)`).catch(() => false)) return;
    throw new Error("the password page didn't take the login");
  });
}

export function listsLogin(instance, url, username) {
  const listed = `chrome.passwordsPrivate.getCredentialGroups().then((groups) => groups.some((group) => group.entries.some((entry) => entry.username === ${JSON.stringify(username)})))`;
  return onPasswordPage(instance, url, (page) => page.eval(listed)).catch(() => null);
}

export const filledLogin = (instance, url, waitMs = FORM_WAIT_MS) => tabAt(instance, url, async (page) => {
  await page.eval("globalThis.beforeReload = true");
  await page.send("Page.reload");
  if (!(await within(waitMs, () => page.eval(`!globalThis.beforeReload && document.readyState === "complete" && !!${PASSWORD_FIELD}?.matches(":autofill")`)))) return null;
  for (const type of ["mousePressed", "mouseReleased"]) await page.send("Input.dispatchMouseEvent", { type, x: 20, y: 20, button: "left", clickCount: 1 });
  return within(5_000, async () => {
    const filled = await page.eval(`({ username: document.querySelector("[name=username]").value, password: ${PASSWORD_FIELD}.value })`);
    return filled.password ? filled : null;
  });
});

export async function tryLogin(instance, login, { save = false, waitMs } = {}) {
  try {
    if (save) await saveLogin(instance, login.url, login);
    const filled = await filledLogin(instance, login.url, waitMs);
    return { filled, listed: filled ? null : await listsLogin(instance, login.url, login.username) };
  } catch (error) {
    return { untested: `NOT TESTED: ${error.message}` };
  }
}

export function judgeLogin({ stored, filled, listed = null, untested = null }, wanted) {
  if (!wanted) return "NOT TESTED: there is no saved login from the previous build to compare with";
  if (untested) return untested;
  if (filled) {
    if (filled.password !== wanted.password) return "the saved login is there, but it gave back a different password";
    return filled.username === wanted.username ? null : "the password is right, but it came with another username";
  }
  if (!stored) return "the saved login is gone";
  if (listed === false) return "the saved login is there, but its password can't be read";
  if (listed) return "the saved login is there and listed, but the login form stayed empty, so its password isn't proven readable";
  return "the saved login is there, but the login form stayed empty, so its password wasn't read";
}

export function storedUsernames(engine, profiles, origin) {
  const query = `select username_value from logins where signon_realm like '${new URL(origin).origin}%'`;
  return profiles.flatMap((dir) => {
    try {
      return execFileSync("sqlite3", ["-readonly", `file:${path.join(engine, dir, "Login Data")}?immutable=1`, query], { stdio: ["ignore", "pipe", "ignore"] }).toString().split("\n").filter(Boolean);
    } catch {
      return [];
    }
  });
}
