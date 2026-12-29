// Adding a database on the page, as the person who opened it from a terminal. For everybody else the page only shows the command.
// Usage: node test/adding.mjs <rowcomb>. It needs `sqlite3` and `script`, and no Docker.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
const engine = (await import("playwright-core")).default[process.env.BROWSER ?? "chromium"];
const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb");
const dir = mkdtempSync(join(tmpdir(), "rowcomb-adding-")), sleep = (ms) => new Promise((r) => setTimeout(r, ms)), servers = [];

async function use(browser, width) {
  const at = join(dir, String(width), "orchard"), home = join(dir, String(width), "home"), env = { ...process.env, ROWCOMB_HOME: home };
  mkdirSync(join(at, ".git"), { recursive: true });
  const other = join(dir, String(width), "other farm.db");
  execFileSync("sqlite3", [other, "create table trees (id integer primary key, kind text); insert into trees values (1, 'Apple')"]);
  servers.push(spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" }));
  const page = await (await browser.newContext({ viewport: { width, height: 900 } })).newPage(), faults = [];
  page.setDefaultTimeout(15_000);
  page.on("pageerror", (e) => faults.push(String(e)));
  const text = () => page.evaluate(() => document.body.innerText);
  const until = async (what, f) => {
    for (const start = Date.now(); ; await sleep(25)) {
      let r = false;
      try { r = await f(); } catch { /* Not yet. */ }
      if (r) return r;
      if (Date.now() - start > 15_000) throw new Error(`${width}: never came: ${what}\n${(await text()).replace(/\s*\n\s*/g, " | ").slice(-900)}`);
    }
  };
  const see = (what) => until(what, async () => (await text()).includes(what));
  const act = (name) => page.evaluate((name) => { const a = window.rowcomb.actions.find((a) => a.name === name); return (!a.when || a.when()) && (a.run(), true); }, name);
  /** A terminal of its own, so that Rowcomb sees a person in front of it. */
  const inTerminal = (...a) => {
    const linux = process.platform === "linux", line = [rowcomb, ...a].map((x) => `'${x}'`).join(" ");
    return execFileSync("script", linux ? ["-qec", line, "/dev/null"] : ["-q", "/dev/null", rowcomb, ...a], { cwd: at, env, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  };

  // Somebody without a terminal, such as an agent.
  await page.goto((await until("the server answers", () => JSON.parse(execFileSync(rowcomb, ["page", "--link"], { cwd: at, env, encoding: "utf8" })))).url);
  // In a narrow window, the one at the left lies above the start.
  if (width < 760) await page.locator(".strip [aria-label=databases]").click();
  await see("Rowcomb found no database");
  assert.equal(await page.getByRole("button", { name: "Add a database…" }).count(), 0);
  assert.equal(await act("Add a Database"), false, "it isn't offered to anybody else");
  const told = await page.evaluate(async () => { const r = await fetch("/api/connect", { method: "POST", headers: { "content-type": "application/json", "x-rowcomb": sessionStorage.getItem("rowcomb") }, body: JSON.stringify({ name: "x", address: "sqlite:////tmp/x.db", anyway: true }) }); return [r.status, await r.text()]; });
  assert.notEqual(told[0], 200, "and the server refuses it as well"); assert.match(told[1], /Only a person/);

  // The person.
  const link = inTerminal("page", "--link").match(/http:\/\/127\.0\.0\.1:\d+\/open\/\S+/)[0];
  await page.goto(link);
  if (width < 760) await until("the window at the left", () => page.locator(".tool").count()).then(() => page.locator(".strip [aria-label=databases]").click());
  await until("the start", () => page.getByRole("button", { name: "Add a database…" }).count());
  await page.getByRole("button", { name: "Add a database…" }).click();
  const field = (name) => page.locator(".dialog label", { has: page.locator("span", { hasText: new RegExp(`^${name}$`) }) }).locator("input, select");
  // Pasted, an address falls apart into its fields, and its password is never shown.
  await field("Paste an address").fill("postgres://ann%40farm:s3cret%2Fpears@db.orchard.example:5433/orchard_dev?sslmode=require");
  await until("its parts", async () => (await field("Server").inputValue()) === "db.orchard.example");
  assert.deepEqual([await field("Port").inputValue(), await field("Database").inputValue(), await field("User").inputValue(), await field("Password").inputValue(), await field("More").inputValue(), await field("Paste an address").inputValue()],
    ["5433", "orchard_dev", "ann@farm", "s3cret/pears", "sslmode=require", ""]);
  assert.equal(await field("Password").getAttribute("type"), "password");
  assert.ok(!(await text()).includes("s3cret"));
  const parts = await page.evaluate(() => { const { taken, addressOf } = window.rowcomb, full = (t) => { const v = { address: "", name: "", kind: "", host: "", port: "", database: "", user: "", password: "", ssh: "", more: "", ...taken(t) }; return [addressOf(v), v.password]; };
    return ["mongodb+srv://ann:p@w:x@orchard.example.net/orchard?retryWrites=true", "mongodb://ann:x@a:27017,b:27018/orchard?replicaSet=rs0", "rediss://:x@cache.example/2", "mariadb://root@localhost/orch%20ard", "postgres://[::1]:5432/orchard", "sqlite:////srv/other farm.db"].map(full).concat([taken("nothing"), taken("http://x/y")]); });
  assert.deepEqual(parts, [["mongodb+srv://ann@orchard.example.net/orchard?retryWrites=true", "p@w:x"], ["mongodb://ann@a:27017,b:27018/orchard?replicaSet=rs0", "x"], ["redis://cache.example/2", "x"], ["mysql://root@localhost/orch%20ard", ""], ["postgres://[::1]:5432/orchard", ""], ["sqlite:////srv/other farm.db", ""], null, null]);

  if (process.env.PICTURE) await page.screenshot({ path: `${process.env.PICTURE}-${width}.png` });
  // Nothing listens there, so nothing is added.
  await field("Paste an address").fill("postgres://ann:s3cret@127.0.0.1:1/orchard_dev");
  await until("the parts of the other", async () => (await field("Port").inputValue()) === "1");
  await page.getByRole("button", { name: "Try it and add it" }).click();
  await see("Nothing answers at 127.0.0.1:1");
  assert.equal(await page.evaluate(() => window.rowcomb.state.start.databases.length), 0);
  assert.ok(await page.getByRole("button", { name: "Add it anyway" }).isVisible());
  // A file is there, and with Enter it is tried and added.
  await field("Kind").selectOption("sqlite");
  await field("File").fill(other);
  await field("Name here").fill("farm");
  await page.keyboard.press("Enter");
  await see("farm is added");
  await see("This can read all 1 tables");
  assert.equal(await page.evaluate(() => window.rowcomb.state.adding), null, "what was typed is gone from the page");
  if (width < 760) await page.locator(".strip [aria-label=databases]").click();
  await page.locator("[role=treeitem] .name", { hasText: "trees" }).click();
  await until("its row", () => page.locator(".lines [data-r='0']").count());
  const files = (d) => readdirSync(d).flatMap((f) => (statSync(join(d, f)).isDirectory() ? files(join(d, f)) : [join(d, f)]));
  assert.ok(files(home).every((f) => !readFileSync(f, "latin1").includes("s3cret")), "a password that led nowhere is kept nowhere");
  assert.deepEqual(faults, []);
  console.log(`  ${width}: a person adds a database, and nobody else`);
}
let browser;
try {
  browser = await engine.launch();
  const done = await Promise.allSettled([600, 1440].map((w) => use(browser, w))), failed = done.filter((d) => d.status === "rejected");
  for (const f of failed) console.error(f.reason);
  if (failed.length) process.exitCode = 1; else console.log("A database can be added on the page, 600 and 1440 pixels wide");
} finally { await browser?.close(); for (const s of servers) s.kill(); rmSync(dir, { recursive: true, force: true }); }
