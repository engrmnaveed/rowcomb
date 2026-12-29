// The forms that change structure, with the mouse and the keyboard. What they write is tested on every database in shapes.mjs.
// Usage: node test/forms.mjs <rowcomb>. It needs `sqlite3`, and no Docker.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
const engine = (await import("playwright-core")).default[process.env.BROWSER ?? "chromium"];
const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb");
const dir = mkdtempSync(join(tmpdir(), "rowcomb-forms-")), sleep = (ms) => new Promise((r) => setTimeout(r, ms)), servers = [];

async function use(browser, width) {
  const at = join(dir, String(width), "orchard"), env = { ...process.env, ROWCOMB_HOME: join(dir, String(width), "home") };
  const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
  mkdirSync(join(at, ".git"), { recursive: true });
  const sql = (name, text) => execFileSync("sqlite3", ["-cmd", ".timeout 5000", join(at, name), text], { encoding: "utf8" }).trim();
  sql("orchard.db", "create table trees (id integer primary key, kind text, height int); insert into trees values (1, 'Apple', 3)");
  sql("live.db", "create table people (id integer primary key)"); run("label", "live.db", "production");
  servers.push(spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" }));
  const page = await (await browser.newContext({ viewport: { width, height: 800 } })).newPage(), faults = [];
  page.setDefaultTimeout(15_000);
  page.on("pageerror", (e) => faults.push(String(e)));
  page.on("console", (m) => { if (m.type() === "error" && !m.text().includes("400")) faults.push(m.text()); });
  const text = () => page.evaluate(() => document.body.innerText);
  const until = async (what, f) => {
    for (const start = Date.now(); ; await sleep(25)) {
      let r = false;
      try { r = await f(); } catch { /* Not yet. */ }
      if (r) return r;
      if (Date.now() - start > 15_000) throw new Error(`${width}: never came: ${what}\n${(await text()).replace(/\s*\n\s*/g, " | ").slice(-900)}`);
    }
  };
  const see = (what) => until(what, async () => (await text()).includes(what)), dialog = page.locator(".dialog");
  /** Where there is little room, the list closes by itself once something was chosen. So it counts only if it is still there a moment later. */
  const left = () => until("the list at the left", async () => { if (!(await page.locator(".tool").count())) await page.locator(".strip [aria-label=databases]").click(); await sleep(150); return page.locator(".tool").count(); });
  const line = (name) => page.locator("[role=treeitem] .name", { hasText: new RegExp(`^${name.replace(".", "\\.")}$`) }).first();
  const menu = (name) => page.locator(".menu [role^=menuitem]").filter({ has: page.locator(".what", { hasText: name }) });
  const choose = async (...names) => { for (const n of names.slice(0, -1)) await menu(n).hover(); await menu(names.at(-1)).click(); };
  const says = async () => (await dialog.locator("pre").innerText()).replace(/\u200b/g, "").replace(/\s+/g, " ").trim(), field = (name) => dialog.getByLabel(name, { exact: true });
  const gone = () => until("the dialog is gone", async () => !(await dialog.count()));
  const shape = (t) => sql("orchard.db", `select group_concat(name || ' ' || type || ' ' || "notnull" || ' ' || ifnull(dflt_value, ''), '; ') from pragma_table_info('${t}')`);

  await page.goto((await until("the server answers", () => run("page", "--link"))).url);
  await see("Found in this project");
  await line("orchard.db").click(); await line("trees").click({ button: "right" }); await choose(/^Structure$/);
  await until("its columns", () => page.locator(".pane tbody tr").count());

  /** Nothing may stick out of the window or be cut off, because a mouse that isn't a program can't reach it. */
  const fits = async (what) => {
    const out = await dialog.evaluate((d) => { const b = d.getBoundingClientRect(); return [...d.querySelectorAll("input, button, select, textarea, label, pre")].filter((e) => { const r = e.getBoundingClientRect(); return r.width && (r.left < b.left || r.right > b.right + 0.5); }).map((e) => e.getAttribute("aria-label") ?? e.innerText); });
    assert.deepEqual(out, [], `${width}: ${what} is cut off`);
  };
  // The statement follows every letter, and only runs when it is whole.
  await page.getByRole("button", { name: "Add a column…" }).click();
  assert.ok(await dialog.getByRole("button", { name: "Run it" }).isDisabled());
  await field("Name of the column").fill("picked on"); await field("Type of the column").fill("date"); await field("Default of the column").fill("'2026-10-01'");
  assert.equal(await says(), `alter table trees add column "picked on" date default '2026-10-01'`);
  await dialog.locator("label", { hasText: "may be empty" }).click();
  assert.match(await says(), /not null default/);
  await fits("a new column");
  await page.keyboard.press("Enter"); await gone();
  await see("The column is there");
  await until("it is shown", async () => (await page.locator(".pane tbody").first().innerText()).includes("picked on"));
  assert.equal(shape("trees"), "id INTEGER 0 ; kind TEXT 0 ; height INT 0 ; picked on date 1 '2026-10-01'");
  // A column by its menu, and by the header of the table as well.
  await page.locator(".pane tbody tr", { hasText: "height" }).click({ button: "right" });
  assert.equal(await menu("Change the column").count(), 1);
  await choose("Change the column", "Rename it…");
  await field("Name").fill("metres"); assert.equal(await says(), "alter table trees rename column height to metres");
  await page.keyboard.press("Enter"); await gone(); await see("It has another name now");
  // An index over two columns, in the order in which they were ticked.
  await page.getByRole("button", { name: "Add an index…" }).click();
  await dialog.locator("label", { hasText: /^ ?metres$/ }).click(); await dialog.locator("label", { hasText: /^ ?kind$/ }).click(); await dialog.locator("label", { hasText: "No two rows" }).click();
  assert.equal(await says(), "create unique index trees_metres_kind_idx on trees (metres, kind)");
  await fits("a new index");
  await dialog.getByRole("button", { name: "Run it" }).click(); await gone();
  await until("the index", async () => (await page.locator(".parts").allInnerTexts()).join().includes("trees_metres_kind_idx"));
  // Removing asks first, and says what goes.
  await page.locator(".part-of", { hasText: "trees_metres_kind_idx" }).click({ button: "right" }); await choose("Remove it…");
  await see("Remove the index trees_metres_kind_idx of trees?");
  await sleep(300); await page.keyboard.press("Enter"); await gone();
  await until("no index", async () => !(await page.locator(".parts").allInnerTexts()).join().includes("trees_metres_kind_idx"));
  await page.locator(".pane tbody tr", { hasText: "metres" }).click({ button: "right" }); await choose("Change the column", "Remove it…");
  await see("What stands in it goes with it"); await page.keyboard.press("Escape"); await gone();
  assert.ok(shape("trees").includes("metres"), "nothing runs without a yes");
  // What the database refuses is told, and the form stays.
  await page.getByRole("button", { name: "Add a column…" }).click();
  await field("Name of the column").fill("kind"); await field("Type of the column").fill("text");
  // While the types are offered below the field, Safari's engine keeps Enter for that list. The button works everywhere.
  if (process.env.BROWSER === "webkit") await dialog.getByRole("button", { name: "Run it" }).click(); else await page.keyboard.press("Enter");
  await see("duplicate column name"); assert.equal(await dialog.count(), 1); await page.keyboard.press("Escape"); await gone();

  // A new table, with a key and more columns.
  await left(); await line("orchard.db").click({ button: "right" }); await choose("New table…");
  await field("Name").fill("pickers");
  await dialog.getByLabel("Name of the column").nth(1).fill("name"); await dialog.getByLabel("Type of the column").nth(1).fill("text");
  await dialog.getByRole("button", { name: "One more column" }).click();
  await dialog.getByLabel("Name of the column").nth(2).fill("since"); await dialog.getByLabel("Type of the column").nth(2).fill("date");
  assert.equal(await says(), "create table pickers ( id integer primary key, name text, since date )");
  await fits("a new table");
  await dialog.getByRole("button", { name: "Run it" }).click(); await gone();
  await until("the new table", async () => (await page.locator("[role=tab].on").innerText()).includes("pickers"));
  // Its tab keeps up with another name, and all of it can be rolled back.
  await left(); await line("pickers").click({ button: "right" }); await choose("Change its structure", "Rename it…");
  await field("Name").fill("helpers"); await page.keyboard.press("Enter"); await gone();
  await until("the tab follows", async () => (await page.locator("[role=tab] > span").allInnerTexts()).includes("helpers"));
  assert.equal(sql("orchard.db", "select group_concat(name) from (select name from sqlite_master where type = 'table' order by name)"), "helpers,trees");
  const c = run("changes", "orchard.db").changes[0]; assert.ok(c.tables.length >= 2);

  // In production, none of this is offered.
  await left(); await line("live.db").click(); await until("its table", () => line("people").count());
  for (const l of [line("live.db"), line("people")]) { await l.click({ button: "right" }); const all = (await page.locator(".menu .what").allInnerTexts()).join(); assert.ok(!/New table|Change|Remove|Bring|Make a table/.test(all), all); await page.keyboard.press("Escape"); }
  assert.deepEqual(faults, []);
  console.log(`  ${width}: structure is changed by forms`);
}
let browser;
try {
  browser = await engine.launch();
  const done = await Promise.allSettled([600, 1440].map((w) => use(browser, w))), failed = done.filter((d) => d.status === "rejected");
  for (const f of failed) console.error(f.reason);
  if (failed.length) process.exitCode = 1; else console.log("Structure can be changed by forms, 600 and 1440 pixels wide");
} finally { await browser?.close(); for (const s of servers) s.kill(); rmSync(dir, { recursive: true, force: true }); }
