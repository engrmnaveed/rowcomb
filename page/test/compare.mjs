// Two databases held against each other on the page, and one of them made like the other: a row, a table, and all of it.
// Usage: node test/compare.mjs <rowcomb>. It needs `sqlite3`, and no Docker.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
const engine = (await import("playwright-core")).default[process.env.BROWSER ?? "chromium"];
const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb");
const dir = mkdtempSync(join(tmpdir(), "rowcomb-compare-")), sleep = (ms) => new Promise((r) => setTimeout(r, ms)), servers = [];

async function use(browser, width) {
  const at = join(dir, String(width), "orchard"), env = { ...process.env, ROWCOMB_HOME: join(dir, String(width), "home") };
  const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
  mkdirSync(join(at, ".git"), { recursive: true });
  const sql = (name, text) => execFileSync("sqlite3", ["-cmd", ".timeout 5000", join(at, name), text], { encoding: "utf8" }).trim();
  const orchard = "create table trees (id integer primary key, kind text, height int); insert into trees values (1, 'Apple', 3), (2, 'Pear', 4), (5, 'Plum', 5)";
  for (const n of ["early.db", "late.db", "live.db"]) sql(n, orchard);
  sql("late.db", "insert into trees values (3, 'Fig', 1); update trees set kind = 'Quince' where id = 2; delete from trees where id = 5; create table rows (id integer primary key); insert into rows values (1); create index by_kind on trees (kind)");
  run("label", "live.db", "production");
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
  const rows = (n) => sql(n, "select group_concat(id || kind) from (select * from trees order by id)");
  const gone = () => until("the dialog is gone", async () => !(await dialog.count()));

  await page.goto((await until("the server answers", () => run("page", "--link"))).url);
  await see("Found in this project");
  // The menu names every other one of the same kind.
  await line("early.db").click({ button: "right" }); await menu("Compare it with").hover();
  await until("the others", async () => (await page.locator(".menu .what").allInnerTexts()).join().includes("late.db"));
  await choose("late.db");
  await see("early.db compared with late.db");
  await until("the numbers", async () => /\+1 only in early\.db.*~1 different.*−2 only in late\.db/s.test(await page.locator(".bar .cnt").first().innerText()));
  await see("only in late.db"); await see("The index by_kind is only in late.db");
  assert.deepEqual([rows("early.db"), rows("late.db")], ["1Apple,2Pear,5Plum", "1Apple,2Quince,3Fig"], "comparing changes nothing");

  // The rows, with both sides under their names, and nothing about reviewing.
  await page.locator(".card", { hasText: "trees" }).getByRole("button", { name: "Show the rows" }).click();
  await until("the rows", async () => (await page.locator(".half [role=row].chg, .half [role=row].new, .half [role=row].gone").count()) >= 3);
  const titles = (await page.locator(".half > .bar").allInnerTexts()).join(" "); assert.ok(titles.includes("late.db") && titles.includes("early.db") && !titles.includes("checkpoint"), titles);
  assert.ok(!/reviewed|checkpoint/i.test(await page.locator(".pane").innerText()));
  // One row, by its menu.
  await page.locator(".half [role=row].chg").first().click({ button: "right" }); await choose("Make this row like in late.db…");
  await see("Make this row of trees in early.db like the one in late.db?"); await see("Takes the values from late.db.");
  await sleep(300); await page.keyboard.press("Enter"); await gone();
  await see("It is as in late.db now");
  assert.equal(rows("early.db"), "1Apple,2Quince,5Plum");
  await until("compared again", async () => !(await page.locator(".half [role=row].chg").count()) && (await page.locator(".half [role=row].gone, .half [role=row].new").count()));

  // Everything, but not over what somebody has written since.
  await page.locator("[role=tab]", { hasText: "With late.db" }).click();
  const all = async () => { await page.getByRole("button", { name: "Make early.db like late.db…" }).click(); await see("Make early.db like late.db?"); await sleep(300); };
  await all(); await see("Makes the table rows, with its rows.");
  sql("early.db", "insert into trees values (9, 'New', 1)");
  await page.keyboard.press("Enter"); await see("nothing was changed"); await page.keyboard.press("Escape"); await gone();
  assert.equal(rows("early.db"), "1Apple,2Quince,5Plum,9New");
  await until("compared again", async () => (await page.locator(".bar .cnt").first().innerText()).includes("+2 only in early.db"));
  await all(); await page.keyboard.press("Enter"); await gone();
  await see("They are alike.");
  assert.deepEqual([rows("early.db"), rows("late.db")], ["1Apple,2Quince,3Fig", "1Apple,2Quince,3Fig"]);
  assert.equal(sql("early.db", "select group_concat(name) from (select name from sqlite_master order by name)"), "by_kind,rows,trees");
  // The way back is there, like after everything else.
  assert.ok(run("checkpoints", "early.db").checkpoints.some((p) => p.why === "Before it was made like late.db"));

  // Of production, only how it is made, and nothing there can be made like something else.
  await left(); await line("live.db").click({ button: "right" }); await choose("Compare it with", "late.db");
  await see("Only how they are made is compared, and no rows."); await see("The index by_kind is only in late.db");
  assert.ok(!(await page.locator(".pane, .bar").allInnerTexts()).join().includes("Quince"));
  assert.equal(await page.getByRole("button", { name: /^Make / }).count(), 0);
  // It is a look at one moment, so it isn't there any more when the page is loaded again.
  await page.reload(); await see("late.db"); assert.ok(!(await page.locator("[role=tab]").allInnerTexts()).join().includes("With "));
  assert.deepEqual(faults, []);
  console.log(`  ${width}: two databases are compared, and made alike`);
}
let browser;
try {
  browser = await engine.launch();
  const done = await Promise.allSettled([600, 1440].map((w) => use(browser, w))), failed = done.filter((d) => d.status === "rejected");
  for (const f of failed) console.error(f.reason);
  if (failed.length) process.exitCode = 1; else console.log("Two databases can be compared, 600 and 1440 pixels wide");
} finally { await browser?.close(); for (const s of servers) s.kill(); rmSync(dir, { recursive: true, force: true }); }
