// Several databases with the same tables: whatever is marked is what a key acts on, and each question names its database.
// Usage: node test/several.mjs <rowcomb>. It needs `sqlite3`, and no Docker.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
// Another one with BROWSER=firefox or BROWSER=webkit, which is the engine of Safari.
const engine = (await import("playwright-core")).default[process.env.BROWSER ?? "chromium"];

const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb");
const dir = mkdtempSync(join(tmpdir(), "rowcomb-several-")), at = join(dir, "orchard"), env = { ...process.env, ROWCOMB_HOME: join(dir, "home") };
const names = ["north.db", "river.db", "south.db"];
const sql = (name, text) => execFileSync("sqlite3", ["-cmd", ".timeout 5000", join(at, name), text], { encoding: "utf8" }).trim();
const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
/** How many rows of both tables are damaged, for each database. */
const damage = () => names.map((n) => Number(sql(n, "select (select count(*) from harvests where kilos = 0) + (select count(*) from trees where kind = 'Gone')")));

let browser, server;
try {
  mkdirSync(join(at, ".git"), { recursive: true });
  for (const n of names) {
    sql(n, "create table harvests (id integer primary key, kilos real); insert into harvests values (1, 1.5), (2, 2.5), (3, 3.5); create table trees (id integer primary key, kind text); insert into trees values (1, 'Apple'), (2, 'Pear')");
    run("checkpoint", n);
    sql(n, "update harvests set kilos = 0 where id < 3; update trees set kind = 'Gone' where id = 1");
  }
  server = spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" });
  browser = await engine.launch();
  const page = await (await browser.newContext({ viewport: { width: 1300, height: 800 } })).newPage(), faults = [];
  page.on("pageerror", (e) => faults.push(String(e)));
  const press = async (...keys) => { for (const k of keys) await page.keyboard.press(k); };
  const text = () => page.evaluate(() => document.body.innerText);
  const until = async (what, f) => {
    for (const start = Date.now(); !(await f()); await sleep(25)) if (Date.now() - start > 8000) throw new Error(`Never came: ${what}\n${(await text()).replace(/\s*\n\s*/g, " | ").slice(-700)}`);
  };
  const see = (what) => until(what, async () => (await text()).includes(what));
  const gone = (what) => until(`${what} goes`, async () => !(await text()).includes(what));
  /** Goes with the arrows to a line of the left window. */
  const mark = async (name, table) => {
    // The key closes the window if the user is in it already.
    await press("Alt+1");
    await sleep(50);
    if (!(await page.evaluate(() => !!document.querySelector("[role=treeitem]")))) await press("Alt+1");
    await press("Home");
    const marked = () => page.evaluate(() => { const all = [...document.querySelectorAll("[role=treeitem]")], i = all.findIndex((e) => e.getAttribute("aria-selected") === "true"); let d = i; while (d > 0 && !/\.db/.test(all[d].textContent)) d--; return [all[d]?.textContent ?? "", all[i]?.textContent ?? ""]; });
    for (let i = 0; i < 20; i++) {
      const [d, own] = await marked();
      if (d.includes(name) && (table ? own.startsWith(table) || own.includes(table) : own.includes(name))) return;
      await press("ArrowDown");
      await sleep(30);
    }
    throw new Error(`${name} ${table ?? ""} can't be marked, but ${await marked()}`);
  };
  const ready = () => sleep(300);

  await page.goto(run("page", "--link").url);
  await see("Found in this project");
  await sleep(500);
  // No tab is open yet, and it isn't about the first one.
  for (const n of ["south.db", "river.db"]) {
    await mark(n);
    await press("Shift+Control+Alt+z");
    await see(`Roll back everything in ${n} to`);
    await press("Escape");
    await gone("Roll back everything");
  }
  await mark("south.db");
  await press("Shift+Control+Alt+z");
  await see("Roll back everything in south.db to");
  await ready();
  await press("Enter");
  await see("Rolled back in south.db");
  assert.deepEqual(damage(), [3, 3, 0], "only the marked database");
  await press("Shift+Control+Alt+z");
  await see("Nothing has changed in south.db since the checkpoint");
  console.log("  everything is rolled back in the marked database only");

  // The open tab shows one database, and the mark at the left stands in another one.
  await mark("north.db");
  await press("Enter");
  await see("harvests");
  await mark("north.db", "harvests");
  await press("Enter");
  await until("the table", async () => (await page.evaluate(() => document.querySelectorAll(".row.cur").length)) > 0);
  await press("Control+Alt+t");
  await see("Roll back harvests in north.db to");
  await press("Escape");
  await gone("Roll back harvests");
  await press("Control+Alt+z");
  await see("Roll back this row of harvests in north.db to");
  await press("Escape");
  await gone("Roll back this row");
  await mark("river.db");
  await press("Enter");
  await sleep(400);
  await press("Control+Alt+t");
  await sleep(200);
  assert.ok(!(await text()).includes("Roll back harvests"), "a database is marked, and no table");
  await mark("river.db", "harvests");
  await press("Control+Alt+t");
  await see("Roll back harvests in river.db to");
  await ready();
  await press("Enter");
  await see("Rolled back in river.db");
  assert.deepEqual(damage(), [3, 1, 0], "only the marked table of the marked database");
  console.log("  a table is rolled back in the marked database only, whatever tab is open");

  // A button in a tab means its tab, wherever the keys are.
  await mark("north.db", "harvests");
  await press("Control+d");
  await until("the comparison", async () => (await page.evaluate(() => document.querySelectorAll(".half").length)) > 0);
  sql("river.db", "update harvests set kilos = 0 where id = 3");
  await press("Alt+0");
  await until("both changes at the left", async () => (await page.evaluate(() => [...document.querySelectorAll(".tree .grp")].filter((g) => /^(north|river).db since/.test(g.textContent)).length)) === 2);
  for (let i = 0; i < 12 && !(await page.evaluate(() => { const at = window.rowcomb.state; return at.focus === "left" && document.querySelector(".tree .sel")?.closest(".part")?.textContent.startsWith("river.db"); })); i++) { await press("ArrowDown"); await sleep(30); }
  assert.ok(await page.evaluate(() => document.querySelector(".tree .sel")?.closest(".part")?.textContent.startsWith("river.db")), "the mark is in the other database");
  await page.getByRole("button", { name: "Roll back the table…" }).click();
  await see("Roll back harvests in north.db to");
  await press("Escape");
  await gone("Roll back harvests in north.db to");
  sql("river.db", "update harvests set kilos = 3.5 where id = 3");
  await press("Alt+1");
  console.log("  a button in a tab means that tab");

  // Somebody changes a database that isn't on the screen. Whoever goes there sees it, however quickly they go to and fro.
  const kilos = () => page.evaluate(() => { const s = window.rowcomb.state, t = s.tabs[s.tab]; return t.kind === "table" ? `${t.db} ${t.grid.rows.map((r) => r[1]).join(" ")}` : ""; });
  for (const n of ["north.db", "river.db"]) { await mark(n, "harvests"); await press("Enter"); await until(n, async () => (await kilos()).startsWith(n)); }
  for (const [i, value] of [[1, 41], [2, 42], [3, 43], [4, 44]]) {
    const [here, there] = i % 2 ? ["river.db", "north.db"] : ["north.db", "river.db"];
    sql(here, `update harvests set kilos = ${value} where id = 1`);
    if (i > 2) await sleep(150 * i);
    sql(there, `update harvests set kilos = ${value + 10} where id = 1`);
    await page.getByTitle(`harvests in ${there}`, { exact: true }).click();
    await until(`the new rows of ${there}`, async () => (await kilos()).startsWith(`${there} ${value + 10}.0`));
    await until("its changes", () => page.evaluate(([name, v]) => window.rowcomb.state.changes[name].tables.find((t) => t.table === "harvests")?.rows.find((r) => r.key[0] === "1")?.now[1] === v, [there, `${value + 10}.0`]));
  }
  for (const n of ["north.db", "river.db"]) sql(n, "update harvests set kilos = 1.5 where id = 1");
  await until("as before", () => page.evaluate(() => { const c = window.rowcomb.state.changes["river.db"]; return !c.tables.some((t) => t.table === "harvests" && t.rows.some((r) => r.key[0] === "1")); }));
  await press("Alt+1");
  console.log("  news of the other database isn't lost");

  // A question and a checkpoint are for the marked one, too.
  await mark("south.db");
  await press("Control+Alt+q");
  await until("the question", async () => (await page.evaluate(() => document.querySelector("textarea")?.getAttribute("aria-label"))) === "A question to south.db");
  await mark("river.db");
  await press("Control+Alt+s");
  await see("river.db is remembered as it is now");
  const changed = (name) => JSON.stringify(run("changes", name)).split('"table":').length - 1;
  assert.deepEqual([changed("river.db"), changed("north.db")], [0, 2]);

  // A label from a terminal counts at once on a page that is open: production is left alone, and what isn't production any more is compared
  // and watched. Only a person can take a label back, so this writes what their command would.
  const labels = join(dir, "home", "settings", "labels.json"), before = existsSync(labels) && readFileSync(labels);
  await mark("river.db", "harvests");
  await press("Enter");
  await until("its table", async () => (await kilos()).startsWith("river.db"));
  const careful = () => page.evaluate(() => window.rowcomb.state.start.databases.find((d) => d.name === "river.db").treated_as_production);
  run("label", "river.db", "production");
  await until("production", careful);
  await page.evaluate(() => { delete window.rowcomb.state.changes["river.db"]; });
  if (before) writeFileSync(labels, before); else rmSync(labels);
  run("label", "south.db", "production");
  await until("no production any more", async () => !(await careful()));
  await until("a comparison", () => page.evaluate(() => typeof window.rowcomb.state.changes["river.db"] === "object"));
  sql("river.db", "update harvests set kilos = 77 where id = 2");
  await until("news of it", () => page.evaluate(() => window.rowcomb.state.changes["river.db"].tables.some((t) => t.rows.some((r) => r.now?.[1] === "77.0"))));
  await until("its new row", async () => (await kilos()).includes("77"));
  console.log("  a label counts at once");
  assert.deepEqual(faults, []);
  console.log("The page works with several databases");
} finally {
  await browser?.close();
  server?.kill();
  rmSync(dir, { recursive: true, force: true });
}
