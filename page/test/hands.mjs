// Somebody else changes a table while the user has their hands in it: while they type, select, save, or have a menu open. Whatever happens
// then, a change may only ever reach the row and the cell that the user saw when they began.
// Usage: node test/hands.mjs <rowcomb>. It needs `sqlite3`, and no Docker.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
// Another one with BROWSER=firefox or BROWSER=webkit, which is the engine of Safari.
const engine = (await import("playwright-core")).default[process.env.BROWSER ?? "chromium"];

const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb");
const dir = mkdtempSync(join(tmpdir(), "rowcomb-hands-")), at = join(dir, "orchard"), env = { ...process.env, ROWCOMB_HOME: join(dir, "home") };
const sql = (text) => execFileSync("sqlite3", ["-cmd", ".timeout 5000", join(at, "orchard.db"), text], { encoding: "utf8" }).trim();
const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let browser, server;
try {
  mkdirSync(join(at, ".git"), { recursive: true });
  sql(`create table trees (id integer primary key, kind text, field text, height real, twice real generated always as (height * 2) stored);
    with recursive n(i) as (select 1 union all select i + 1 from n where i < 8000) insert into trees (id, kind, field, height) select i * 10, 'Tree ' || i, 'Field ' || (i % 7), i / 2.0 from n;
    create view tall as select kind, height from trees where height > 0`);
  server = spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" });
  browser = await engine.launch();
  const context = await browser.newContext({ viewport: { width: 1300, height: 800 }, acceptDownloads: true });
  const page = await context.newPage(), faults = [];
  page.setDefaultTimeout(15_000);
  page.on("pageerror", (e) => faults.push(String(e)));
  const press = async (...keys) => { for (const k of keys) await page.keyboard.press(k); };
  const text = () => page.evaluate(() => document.body.innerText);
  const until = async (what, f) => {
    for (const start = Date.now(); ; await sleep(25)) {
      let r = false;
      try { r = await f(); } catch { /* Not yet. */ }
      if (r) return r;
      if (Date.now() - start > 15_000) throw new Error(`Never came: ${what}\n${(await text()).replace(/\s*\n\s*/g, " | ").slice(-700)}`);
    }
  };
  const see = (what) => until(what, async () => (await text()).includes(what));
  const cell = (row, column) => page.locator(`.lines [data-r="${row}"] [data-c="${column}"]`);
  const mark = (row) => page.locator(`.lines [data-r="${row}"] .mark`);
  /** What waits to be written: key, column, value. */
  const waits = () => page.evaluate(() => { const s = window.rowcomb.state, t = s.tabs[s.tab]; return Object.values(t.grid.edits).map((e) => [e.key[0], e.remove ? "removed" : e.now]); });
  const chosen = () => page.evaluate(() => { const s = window.rowcomb.state, g = s.tabs[s.tab].grid; return g.from ? g.rows.slice(Math.min(g.from.row, g.row), Math.max(g.from.row, g.row) + 1).map((r) => r[0]) : []; });
  const drop = async () => { await press("Control+Alt+d"); await until("nothing waits", async () => (await waits()).length === 0); };
  /** Waits until the page has heard of the last change, or has put it aside. */
  const heard = async (what) => { await until("the news", () => page.evaluate((what) => { const s = window.rowcomb.state, g = s.tabs[s.tab].grid; return g.stale || g.rows.some((r) => r[1] === what); }, what)); };

  await page.goto((await until("the server answers", () => run("page", "--link"))).url);
  await page.locator(".tree .name", { hasText: /^orchard.db$/ }).click();
  await page.locator(".tree .name", { hasText: /^trees$/ }).click();
  await until("the rows", async () => (await cell(0, 0).innerText()) === "10");

  // While somebody types, a row in front of theirs comes, and their own goes.
  await cell(4, 1).dblclick();
  await page.keyboard.type("Pl");
  sql("insert into trees (id, kind) values (1, 'In front')");
  await heard("In front");
  await page.keyboard.type("um");
  await press("Enter");
  await until("the right row", async () => { assert.deepEqual(await waits(), [["50", { kind: "Plum" }]]); return true; });
  await until("the new row afterwards", async () => (await cell(0, 0).innerText()) === "1");
  await drop();
  await cell(5, 1).dblclick();
  await page.keyboard.type("Quin");
  sql("delete from trees where id = 50; insert into trees (id, kind) values (2, 'Second')");
  await heard("Second");
  await page.keyboard.type("ce");
  await press("Enter");
  await until("still the row that they saw", async () => { assert.deepEqual(await waits(), [["50", { kind: "Quince" }]]); return true; });
  await drop();
  console.log("  typing isn't disturbed, and reaches its own row");

  // The database is gone for a while. The rows stay, but nobody may take them for what is there now.
  const old = () => page.evaluate(() => [!!document.querySelector(".grid.old"), document.querySelector(".bar.bad")?.innerText.trim() ?? "", document.querySelectorAll(".lines .row, .lines [data-r]").length > 5]);
  assert.deepEqual((await old()).slice(0, 2), [false, ""]);
  renameSync(join(at, "orchard.db"), join(dir, "away.db"));
  await until("the page says so", async () => { const [faded, why, rows] = await old(); return faded && rows && why.endsWith("These rows are from before"); });
  renameSync(join(dir, "away.db"), join(at, "orchard.db"));
  await until("the rows are fresh again", async () => { const [faded, why, rows] = await old(); return !faded && !why && rows; });
  console.log("  rows of a database that is gone are marked");

  // One question of the page fails, and the database itself has never been away. Nobody tells the page that it is back, so it has to look.
  let failed = 0;
  await page.route("**/api/rows", (r) => (failed++ ? r.continue() : r.fulfill({ status: 400, contentType: "application/json", body: JSON.stringify({ why: "It was busy for a moment" }) })));
  sql("insert into trees (id, kind) values (3, 'Third')");
  await until("the page says that this failed", async () => (await old())[1].includes("busy for a moment"));
  await until("it has looked again by itself", async () => { const [faded, why, rows] = await old(); return !faded && !why && rows && (await text()).includes("Third"); });
  await page.unroute("**/api/rows");
  sql("delete from trees where id = 3");
  await until("as before", async () => !(await text()).includes("Third"));
  console.log("  a question that failed once is asked again");

  // The browser says late that it won't let the page copy. The page has another way, but by then the user types somewhere else.
  await page.evaluate(() => { window.asked = 0; navigator.clipboard.writeText = () => { window.asked++; return new Promise((_, no) => { window.refuse = () => no(new Error("Not allowed")); }); }; });
  await cell(2, 1).click({ button: "right" });
  await page.locator(".menu .what", { hasText: /^Copy/ }).first().click();
  await until("the page to ask for the clipboard", () => page.evaluate(() => window.asked === 1));
  const where = page.locator(".where input").first();
  await where.click();
  await page.keyboard.type("id 20");
  await press("ArrowLeft", "ArrowLeft");
  assert.ok(!(await text()).includes("copied"), "nothing is said before the browser has answered");
  await page.evaluate(() => window.refuse());
  await until("the other way", async () => /copied|doesn't let the page copy/.test(await text()));
  await page.keyboard.type("> ");
  assert.equal(await where.inputValue(), "id > 20", "the letters went somewhere else");
  await press("Enter");
  await until("the filter", async () => (await cell(0, 0).innerText()) === "30");
  await page.locator("[aria-label='Clear the filter']").click();
  await until("all rows", async () => (await cell(0, 0).innerText()) !== "30");
  console.log("  a late copy doesn't take the keys away");

  // Whatever ends the typing, what was typed belongs to that cell.
  const typed = async (row, what, then) => { await cell(row, 1).dblclick(); await page.keyboard.type(what); const id = await page.evaluate((row) => { const s = window.rowcomb.state; return s.tabs[s.tab].grid.rows[row][0]; }, row); await then(); await until(what, async () => { assert.deepEqual(await waits(), [[id, { kind: what }]]); return true; }); await drop(); };
  await typed(6, "by a header", () => page.locator(".headline [data-h='3']").click());
  await press("Home");
  await page.locator(".headline [data-h='3']").click();
  await page.locator(".headline [data-h='3']").click();
  await until("not sorted", async () => (await cell(0, 0).innerText()) === "1");
  await typed(6, "by a header's menu", async () => { await page.locator(".headline [data-h='2']").click({ button: "right" }); await press("Escape"); });
  await typed(6, "by another cell", () => cell(9, 2).click());
  await typed(6, "by a filter", async () => { await page.locator(".where input").first().click(); await page.keyboard.type("id > 100"); await press("Enter"); await until("filtered", async () => (await cell(0, 0).innerText()) === "110"); });
  await page.locator("[aria-label='Clear the filter']").click();
  await until("all rows", async () => (await cell(0, 0).innerText()) === "1");
  await cell(6, 1).dblclick();
  await page.keyboard.type("nothing");
  await press("Escape");
  assert.deepEqual(await waits(), [], "Esc drops it");
  // Tab goes on as the columns stand on the screen, past those that aren't there and those that the database works out.
  await page.locator(".headline [data-h='2']").click({ button: "right" });
  await page.locator(".menu .what", { hasText: /^Hide$/ }).click();
  await cell(6, 1).dblclick();
  await page.keyboard.type("one");
  await press("Tab");
  await page.keyboard.type("7");
  await press("Tab");
  await until("both", async () => { assert.deepEqual((await waits())[0][1], { kind: "one", height: "7" }); return true; });
  await drop();
  await press("Escape");
  await page.locator(".tools [aria-label=Columns]").click();
  await page.locator(".menu .what", { hasText: "Show all" }).click();
  console.log("  what was typed stays with its cell");

  // Going through empty cells changes nothing, and an empty text is another thing than NULL.
  sql("update trees set kind = null, field = null where id = 80");
  const empty = await until("the row", async () => { const at = await page.evaluate(() => { const s = window.rowcomb.state; return s.tabs[s.tab].grid.rows.findIndex((r) => r[0] === "80" && r[1] === null); }); return at >= 0 && { at }; });
  await cell(empty.at, 1).dblclick();
  await press("Tab", "Tab", "Enter");
  assert.deepEqual(await waits(), []);
  await cell(empty.at, 1).click({ button: "right" });
  await page.locator(".menu .what", { hasText: "Make it an empty text" }).click();
  await until("an empty text", async () => { assert.deepEqual(await waits(), [["80", { kind: "" }]]); return true; });
  await page.getByRole("button", { name: "Look and write…" }).click();
  await until("it is said", async () => { assert.deepEqual(await page.locator(".edits tbody td").allInnerTexts(), ["80", "kind", "NULL", "empty text"]); return true; });
  // Enter that is held down is no answer to a question that has just come up.
  await sleep(300);
  await page.keyboard.down("Enter");
  await page.keyboard.up("Enter");
  await until("written", () => sql("select kind = '' from trees where id = 80") === "1");
  // The database knows it a moment before the page does.
  await until("the page knows it", async () => (await page.locator(".toast").getByRole("button", { name: "Take back" }).count()) === 1);
  await press("Control+Alt+Backspace");
  await see("Take back your last change");
  await page.evaluate(async () => { for (let i = 0; i < 12; i++) { document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", repeat: true, bubbles: true, cancelable: true })); await new Promise((r) => setTimeout(r, 50)); } });
  assert.equal(sql("select kind = '' from trees where id = 80"), "1", "a key that is held down said yes");
  await press("Enter");
  await until("taken back", () => sql("select kind is null from trees where id = 80") === "1");
  console.log("  nothing becomes something only by going through it");

  // A selection keeps its rows, or it is gone.
  await until("the third row", async () => (await cell(2, 0).innerText()) === "10");
  const choose = async (a, b) => { await mark(a).click(); await mark(b).click({ modifiers: ["Shift"] }); return chosen(); };
  const three = await choose(10, 12);
  sql("insert into trees (id, kind) values (3, 'Third')");
  await until("the row in front", async () => (await cell(2, 0).innerText()) === "3");
  assert.deepEqual(await chosen(), three, "the same rows, one line further down");
  sql(`insert into trees (id, kind) values (${Number(three[1]) + 1}, 'Between')`);
  await until("the row in between", () => page.evaluate(() => { const s = window.rowcomb.state; return s.tabs[s.tab].grid.rows.some((r) => r[1] === "Between"); }));
  assert.deepEqual(await chosen(), [], "nobody chose the new one");
  // An open menu speaks about these rows, and they stay as they are until it is closed.
  const menu = await choose(20, 22);
  await mark(21).click({ button: "right" });
  sql(`delete from trees where id = ${menu[0]}; insert into trees (id, kind) values (4, 'Fourth')`);
  await heard("Fourth");
  await page.locator(".menu .what", { hasText: "Remove these rows" }).click();
  await until("exactly those", async () => { assert.deepEqual((await waits()).map((w) => w[0]), menu); return true; });
  await drop();
  // Rows that leave the page, because so many others came, aren't chosen any more.
  await press("Control+Home");
  await until("the start", async () => (await cell(0, 0).innerText()) === "1");
  await choose(0, 1);
  await page.locator(".grid").evaluate(async (g) => { for (let i = 0; i < 400; i++) { g.scrollTop = g.scrollHeight; await new Promise((r) => setTimeout(r, 15)); const s = window.rowcomb.state, x = s.tabs[s.tab].grid; if (x.skipped > 0) return; } });
  await until("the first rows have left", () => page.evaluate(() => { const s = window.rowcomb.state; return s.tabs[s.tab].grid.skipped > 0; }));
  assert.deepEqual(await chosen(), []);
  console.log("  a selection keeps its rows, or is dropped");

  // A file holds what was on the screen when somebody saved it.
  await press("Control+Home");
  await until("the start", async () => (await cell(0, 0).innerText()) === "1");
  await page.route("**/api/save", async (r) => { await sleep(1500); await r.continue(); });
  const save = async (what) => { await page.locator("[aria-label='Save the rows']").click(); await page.locator(".menu .what", { hasText: what }).click(); };
  const file = page.waitForEvent("download");
  await save("Save as CSV");
  await sleep(500);
  await page.locator(".headline [data-h='1']").click();
  await page.locator(".where input").first().fill("id > 70000");
  await press("Enter");
  const lines = readFileSync(await (await file).path(), "utf8").trim().split("\r\n").slice(1).map((l) => Number(l.split(",")[0]));
  assert.deepEqual(lines, sql("select id from trees order by id").split("\n").map(Number), "the file mixes two views of the table");
  await page.unroute("**/api/save");
  // A view has no key to go on from, and is longer than one window.
  await page.locator(".tree .name", { hasText: /^tall$/ }).click();
  await until("the view", async () => (await cell(0, 1).innerText()) !== "");
  const [seen] = await Promise.all([page.waitForEvent("download"), save("Save as JSON")]);
  assert.equal(JSON.parse(readFileSync(await seen.path(), "utf8")).length, Number(sql("select count(*) from tall")));
  await page.route("**/api/save", (r) => r.abort());
  await save("Save as CSV");
  await see("It isn't saved.");
  await page.unroute("**/api/save");
  console.log("  a file is one view of the table, and a failure is said");

  // The filter's field, whoever had the keys before.
  await page.locator("[role=tab]", { hasText: "trees" }).click();
  await until("filtered and sorted", async () => Number(await cell(0, 0).innerText()) > 70000);
  await press("Alt+1");
  await page.locator(".tree .name", { hasText: /^orchard.db$/ }).focus().catch(() => {});
  await page.locator(".where input").first().click();
  await press("End");
  await page.keyboard.type(" and");
  // The first Esc only closes what is offered, if anything is.
  await sleep(300);
  if (await page.locator(".offer").count()) await press("Escape");
  await press("Escape");
  await until("the field as it was", async () => (await page.locator(".where input").first().inputValue()) === "id > 70000");
  assert.ok(Number(await cell(0, 0).innerText()) > 70000, "Esc in the field leaves the filter alone");
  await until("counted", async () => (await text()).includes("1,000 rows"));
  sql("delete from trees where id = 75000");
  await until("counted again", async () => (await text()).includes("999 rows"));
  console.log("  the filter's field and its number");

  // A tab that wasn't in front has the new rows when somebody comes back.
  await page.locator("[role=tab]", { hasText: "tall" }).click();
  await until("the view", async () => (await cell(0, 0).innerText()) !== "");
  sql("update trees set kind = 'A changed tree' where id = 70010");
  await until("news", () => page.evaluate(() => window.rowcomb.state.tabs.some((t) => t.kind === "table" && t.table === "trees" && t.grid.stale)));
  await page.locator("[role=tab]", { hasText: "trees" }).click();
  await until("the changed row", async () => (await cell(0, 1).innerText()) === "A changed tree");
  // Keys that nobody gives twice, and tabs without a mouse.
  await cell(1, 1).click();
  const wide = async () => (await page.locator(".headline [data-h='1']").boundingBox()).width, was = await wide();
  await press("Control+Alt+ArrowRight");
  await until("wider", async () => (await wide()) === was + 24);
  await press("Control+Alt+ArrowDown");
  await until("fitting", async () => (await wide()) !== was + 24);
  await page.locator("[role=tab]", { hasText: "Start" }).focus();
  await press("Enter");
  await see("Rowcomb found 1 database");

  // What becomes production, also in a terminal, leaves the disk.
  const kept = () => { const all = join(dir, "home/state/page"); return readFileSync(join(all, readdirSync(all)[0]), "utf8"); };
  await until("the filter is kept", () => kept().includes("id > 70000"));
  run("label", "orchard.db", "production");
  assert.ok(!kept().includes("70000"), "the terminal forgets it at once");
  await until("the page knows the label", async () => (await page.locator(".tree").innerText()).includes("production"));
  await sleep(1000);
  assert.ok(!kept().includes("70000") && !kept().includes('"tabs":[{'), `and the open page doesn't bring it back: ${kept()}`);
  assert.deepEqual(faults, []);
  console.log("Nothing moves under the user's hands");
} finally {
  await browser?.close();
  server?.kill();
  rmSync(dir, { recursive: true, force: true });
}
