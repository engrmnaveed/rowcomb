// DuckDB as an add-on: what the page says before anything is fetched, how it is fetched, what happens when that fails, and that the database that
// was wanted opens then, with its changes and the way back. A stand-in for `curl` hands out the real package, so nothing goes over the network.
// Usage: node test/addon.mjs <rowcomb> [folder for pictures]. It needs `script`, and what scripts/duckdb.sh has fetched.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
const engine = (await import("playwright-core")).default[process.env.BROWSER ?? "chromium"];
const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb"), pictures = process.argv[3], cache = resolve("../target/duckdb");
const packed = readdirSync(cache).find((f) => f.endsWith(".tar.gz")), duckdb = join(cache, "duckdb");
// It has another size for each system.
const bytes = statSync(join(cache, packed)).size, size = `${Math.round(bytes / 1e6)} MB`;
const dir = mkdtempSync(join(tmpdir(), "rowcomb-addon-")), sleep = (ms) => new Promise((r) => setTimeout(r, ms)), servers = [];
const duck = (file, sql) => execFileSync(duckdb, ["-no-init", "-batch", "-no-agent", "-bail", "-list", "-noheader", file], { input: sql, encoding: "utf8" }).trim();

async function use(browser, width, scheme) {
  const own = join(dir, String(width)), at = join(own, "orchard"), home = join(own, "home"), bin = join(own, "bin"), mode = join(own, "mode");
  mkdirSync(join(at, ".git"), { recursive: true }); mkdirSync(bin);
  // It looks for the name behind `-o`, as the real one does, and brings the package in three parts.
  writeFileSync(join(bin, "curl"), `#!/bin/sh\nwhile [ "$1" != -o ]; do shift; done\ncase "$(cat '${mode}')" in\n  away) echo 'curl: (6) Could not resolve host: github.com' >&2; exit 6 ;;\n  wrong) head -c ${bytes} /dev/zero > "$2" ;;\n  *) head -c 6000000 '${join(cache, packed)}' > "$2"; sleep 1.2; head -c 14000000 '${join(cache, packed)}' > "$2"; sleep 1.2; cat '${join(cache, packed)}' > "$2" ;;\nesac\n`);
  chmodSync(join(bin, "curl"), 0o755);
  const say = (m) => writeFileSync(mode, m), env = { ...process.env, ROWCOMB_HOME: home, PATH: `${bin}:${process.env.PATH}` };
  const file = join(at, "orchard.duckdb");
  duck(file, "create table trees (id integer primary key, kind varchar, tags varchar[]); insert into trees select i, 'Apple', ['red', 'a, b'] from range(1, 301) t(i); create view reds as from trees;");
  servers.push(spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" }));
  const page = await (await browser.newContext({ viewport: { width, height: 760 }, colorScheme: scheme })).newPage(), faults = [];
  page.setDefaultTimeout(15_000);
  page.on("pageerror", (e) => faults.push(String(e)));
  const text = () => page.evaluate(() => document.body.innerText);
  const until = async (what, f) => {
    for (const start = Date.now(); ; await sleep(25)) {
      let r = false;
      try { r = await f(); } catch { /* Not yet. */ }
      if (r) return r;
      if (Date.now() - start > 15_000) throw new Error(`${width}: never came: ${what}\n${(await text()).replace(/\s*\n\s*/g, " | ").slice(-1200)}`);
    }
  };
  const see = (what) => until(what, async () => (await text()).includes(what)), shot = async (n) => pictures && page.screenshot({ path: join(pictures, `addon-${n}-${width}.png`) });
  const fits = async (what) => assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll(".addon *")].filter((e) => e.getBoundingClientRect().right > innerWidth + 1).map((e) => e.outerHTML.slice(0, 80))), [], `${width}: ${what} sticks out`);
  const button = (name) => page.getByRole("button", { name });
  const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
  const refused = (...a) => { try { run(...a); } catch (e) { return String(e.stdout) + e.stderr; } throw new Error(`${a.join(" ")} was let through`); };
  const inTerminal = (...a) => {
    const line = [rowcomb, ...a].map((x) => `'${x}'`).join(" ");
    return execFileSync("script", process.platform === "linux" ? ["-qec", line, "/dev/null"] : ["-q", "/dev/null", rowcomb, ...a], { cwd: at, env, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  };
  /** The database in the window at the left, which lies above everything else where there is little room. */
  const tree = async () => { if (width < 760 && !(await page.locator(".tool").count())) await page.locator(".strip [aria-label=databases]").click(); return page.locator("[role=treeitem] .name", { hasText: /^orchard\.duckdb$/ }); };

  // An agent hears what is missing, and that only the user can get it.
  say("away");
  await until("the server answers", () => run("page", "--link").url);
  const list = run("list").databases.find((d) => d.name === "orchard.duckdb");
  assert.deepEqual([list.kind, list.label], ["duckdb", "local"]);
  assert.match(refused("structure", "orchard.duckdb"), /add-on that isn't here yet.*own terminal: rowcomb addon add duckdb/s);
  assert.match(refused("addon", "add", "duckdb"), /Only a person/);
  // Before a command that deletes the file, it hears as well that nothing remembers it.
  const before = (command) => execFileSync(rowcomb, ["guard", "--event", "--can-ask"], { cwd: at, env, encoding: "utf8", input: JSON.stringify({ hook_event_name: "PreToolUse", tool_name: "Bash", tool_input: { command }, cwd: at, session_id: "s" }) });
  assert.match(before("rm orchard.duckdb"), /could not take a checkpoint of .*so it can't be rolled back.*rowcomb addon add duckdb/);
  await page.goto(run("page", "--link").url);
  await (await tree()).click();
  await see("orchard.duckdb needs an add-on"); await see("rowcomb addon add duckdb");
  assert.equal(await button(/^Get DuckDB/).count(), 0, "it isn't offered to anybody else");
  const told = await page.evaluate(async () => { const r = await fetch("/api/addon", { method: "POST", headers: { "content-type": "application/json", "x-rowcomb": sessionStorage.getItem("rowcomb") }, body: JSON.stringify({ name: "duckdb", do: "add" }) }); return [r.status, await r.text()]; });
  assert.notEqual(told[0], 200, "and the server refuses it as well"); assert.match(told[1], /Only a person/);
  await fits("the command"); await shot("agent");

  // The person sees what it is before anything happens.
  await page.goto(inTerminal("page", "--link").match(/http:\/\/127\.0\.0\.1:\d+\/open\/\S+/)[0]);
  await (await tree()).click();
  await see("orchard.duckdb needs an add-on");
  for (const part of [size, "https://github.com/duckdb/duckdb/releases/download/", "nothing is fetched before you say so", "Waiting for it"]) await see(part);
  assert.ok(!existsSync(join(home, "state", "addons")), "nothing was fetched by looking");
  await fits("the offer"); await shot("offer");

  // Without a network, and with something else in the place of the package.
  await button(`Get DuckDB, ${size}`).click();
  await see("Could not resolve host"); await see("rowcomb addon add duckdb <file>"); await fits("the reason"); await shot("away");
  say("wrong");
  await button("Try again").click();
  await see("isn't the package that Rowcomb was tested with");
  const left = () => (existsSync(join(home, "state", "addons")) ? readdirSync(join(home, "state", "addons")) : []);
  assert.deepEqual(left(), [], "nothing of it is left");

  // It shows how far it is, and can be stopped.
  say("good");
  await button("Try again").click();
  await until("how far it is", async () => { const now = await text(); return [`6.0 of ${size}`, `14.0 of ${size}`].some((s) => now.includes(s)); }); await shot("going");
  assert.equal(await page.getByRole("progressbar").getAttribute("aria-valuemax"), "100");
  await button("Stop").click();
  await until("it can be begun again", () => button(/^(Get DuckDB|Try again)/).count());
  await until("nothing of it is left", () => left().length === 0);

  // And then the database that was wanted is open.
  await button(/^(Get DuckDB|Try again)/).click();
  await see("DuckDB is here, and orchard.duckdb is open");
  if (width < 760) await tree();
  await until("its tables", () => page.locator("[role=treeitem] .name", { hasText: /^trees$/ }).count()); await shot("open");
  assert.equal(await page.getByRole("tab", { name: "Add-ons" }).count(), 0, "the tab has done its work");
  await page.locator("[role=treeitem] .name", { hasText: /^trees$/ }).click();
  await see("[red, 'a, b']");

  // Another program writes to it several times, although the page looks at it all the time. It is never turned away, because the page waits.
  await until("the first checkpoint", () => run("checkpoints", "orchard.duckdb").checkpoints.length > 0); await sleep(1500);
  for (let i = 0; i < 8; i++) { duck(file, `update trees set kind = 'Plum ${i}' where id = 3;`); await sleep(120); }
  await until("the change is seen", async () => { const c = run("changes", "orchard.duckdb"); return c.changes[0].tables[0]?.changed === 1; });
  await see("Plum 7"); await shot("changed");
  const at3 = run("rows", "orchard.duckdb", "trees", "--where", "id = 3").rows;
  assert.equal(at3[0][1], "Plum 7");
  assert.equal(run("ask", "orchard.duckdb", "select count(*) from reds").rows[0][0], "300");
  assert.match(refused("ask", "orchard.duckdb", "delete from trees"), /Only questions that read/);
  await page.evaluate(() => { const a = window.rowcomb.actions.find((a) => a.name === "Roll Back Everything"); a.run(); });
  await until("the question", () => page.locator(".dialog").count());
  // A key in the first moment counts as an accident.
  await sleep(700); await page.keyboard.press("Enter");
  await until("it is rolled back", async () => { await sleep(150); return duck(file, "select kind from trees where id = 3;") === "Apple"; });

  // Whoever wants the room back removes it, and the file stays.
  await page.evaluate(() => window.rowcomb.actions.find((a) => a.name === "Add-ons").run());
  await button("Remove it…").click(); await see("The files themselves and their checkpoints stay"); await shot("remove"); await sleep(700); await page.keyboard.press("Enter");
  await see("DuckDB is removed");
  assert.deepEqual([left(), duck(file, "select count(*) from trees;")], [[], "300"]);
  // A package that somebody has downloaded in another way is as good, but no other file is.
  let said = "";
  try { inTerminal("addon", "add", "duckdb", file); } catch (e) { said = String(e.stdout); }
  assert.match(said, /isn't the package/);
  assert.match(inTerminal("addon", "add", "duckdb", join(cache, packed)), /DuckDB [\d.]+ is here/);
  assert.equal(run("addon").addons[0].here, true);
  assert.match(before("rm orchard.duckdb"), /took a checkpoint of .*300 rows/);
  assert.deepEqual(faults, []);
}

const browser = await engine.launch();
try {
  const done = await Promise.allSettled([[1280, "dark"], [600, "light"]].map(([w, s]) => use(browser, w, s))), bad = done.filter((d) => d.status === "rejected");
  bad.forEach((b) => console.error(b.reason));
  if (bad.length) process.exitCode = 1;
  else console.log("DuckDB comes when it is wanted, 600 and 1280 pixels wide");
} finally {
  await browser.close(); servers.forEach((s) => s.kill()); await sleep(200); rmSync(dir, { recursive: true, force: true });
}
