// The table with the mouse: menus where the user is, columns that can be resized, moved and hidden, selecting, copying, saving, tabs, and
// what comes back when the page is loaded again. Beside a chat (600 pixels) and in a wide window.
// Usage: node test/mouse.mjs <rowcomb>. It needs `sqlite3`, and no Docker.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
// Another one with BROWSER=firefox or BROWSER=webkit, which is the engine of Safari.
const engine = (await import("playwright-core")).default[process.env.BROWSER ?? "chromium"];

const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb");
const dir = mkdtempSync(join(tmpdir(), "rowcomb-mouse-"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const servers = [];

/** Both windows have one clipboard, so only one of them copies and pastes at a time. */
let turn = Promise.resolve();
const alone = (f) => { const mine = turn.then(f); turn = mine.catch(() => {}); return mine; };

async function use(browser, width) {
  const at = join(dir, String(width), "orchard"), home = join(dir, String(width), "home"), env = { ...process.env, ROWCOMB_HOME: home };
  const sql = (name, text) => execFileSync("sqlite3", ["-cmd", ".timeout 5000", join(at, name), text], { encoding: "utf8" }).trim();
  const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
  mkdirSync(join(at, ".git"), { recursive: true });
  sql("orchard.db", `create table trees (id integer primary key, kind text, field text);
    with recursive n(i) as (select 1 union all select i + 1 from n where i < 40) insert into trees select i, case i % 3 when 0 then 'Apple' when 1 then 'Pear' else 'O''Henry' end, case i % 2 when 0 then 'North' end from n;
    create table harvests (id integer primary key, tree integer references trees, day text, kilos real, note text);
    with recursive n(i) as (select 1 union all select i + 1 from n where i < 3000) insert into harvests select i, 1 + i % 40, '2026-10-' || printf('%02d', 1 + i % 28), (i % 50) / 2.0, case i % 4 when 0 then 'a, "b"' end from n`);
  sql("live.db", "create table people (id integer primary key, name text); insert into people values (1, 'Somebody real')");
  run("label", "live.db", "production");
  run("checkpoint", "orchard.db");
  const server = spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" });
  servers.push(server);

  const context = await browser.newContext({ viewport: { width, height: 800 }, acceptDownloads: true });
  const page = await context.newPage(), faults = [];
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
  const is = (what, f, want) => until(`${what}: ${JSON.stringify(want)}`, async () => { try { assert.deepEqual(await f(), want); return true; } catch { return false; } });
  const see = (what) => until(what, async () => (await text()).includes(what));
  const did = (what) => console.log(`  ${width}: ${what}`);
  const line = (name) => page.locator("[role=treeitem] .name", { hasText: new RegExp(`^${name}$`) });
  /** Where there is little room, the list closes by itself once something was chosen. So it counts only if it is still there a moment later. */
  const left = () => until("the list at the left", async () => { if (!(await page.locator(".tool").count())) await page.locator(".strip [aria-label=databases]").click(); await sleep(150); return page.locator(".tool").count(); });
  const cell = (row, column) => page.locator(`.lines [data-r="${row}"] [data-c="${column}"]`);
  const head = (name) => page.locator(".headline [role=columnheader]").filter({ has: page.locator(".name", { hasText: new RegExp(`^${name}$`) }) });
  const heads = () => page.locator(".headline .name").allInnerTexts();
  const tabs = async () => (await page.locator("[role=tab] > span").allInnerTexts());
  const filter = () => page.locator(".where input").first().inputValue();
  const standing = () => page.locator(".standing").innerText();
  const menu = (name) => page.locator(".menu [role^=menuitem]").filter({ has: page.locator(".what", { hasText: name }) });
  const choose = async (...names) => {
    for (const n of names.slice(0, -1)) await menu(n).hover();
    // No menu is ever cut off.
    const out = await page.evaluate(() => [...document.querySelectorAll(".menu")].filter((m) => { const r = m.getBoundingClientRect(); return r.left < 0 || r.top < 0 || r.right > innerWidth || r.bottom > innerHeight; }).length);
    assert.equal(out, 0, `${width}: the menu with ${names} leaves the window`);
    await menu(names[names.length - 1]).click();
  };
  const drag = async (from, to) => { await page.mouse.move(...from); await page.mouse.down(); await page.mouse.move(...to, { steps: 8 }); await page.mouse.up(); };
  const middle = async (l, dx = 0.5) => { const b = await l.boundingBox(); return [b.x + b.width * dx, b.y + b.height / 2]; };

  /** No letters below 11 pixels, and nothing to press that is hard to hit. */
  const large = async (where) => assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll("body *")].filter((e) => e.getClientRects().length).flatMap((e) => {
    const r = e.getBoundingClientRect(), own = [...e.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim());
    return [e.matches("button, [role=treeitem], [role=tab], input:not([type=checkbox], [type=date]), select, a, label.check") && (r.height < 22 || r.width < 20) && `${e.className || e.tagName} is ${Math.round(r.width)} by ${Math.round(r.height)}`, own && parseFloat(getComputedStyle(e).fontSize) < 11 && `${e.className || e.tagName} is written in ${getComputedStyle(e).fontSize}`].filter(Boolean);
  })), [], `${width}: ${where} has parts that are too small`);

  await page.goto((await until("the server answers", () => run("page", "--link"))).url);
  await see("Found in this project");
  await line("orchard.db").click();
  await line("harvests").click();
  await is("the columns", heads, ["id", "tree", "day", "kilos", "note"]);
  await large("a table");

  // The menu of a cell: conditions in the language of the database, for any value.
  await cell(1, 4).click({ button: "right" });
  await is("the marked cell", () => page.locator(".cell.here:not([data-h])").getAttribute("data-c"), "4");
  await choose(/^Without nothing$/);
  await is("the filter", filter, "note is not null");
  await until("the rows are counted", async () => (await text()).includes("750 rows"));
  await cell(0, 1).click({ button: "right" });
  await choose("Greater or smaller", /^Smaller: < 5$/);
  await is("both conditions", filter, "note is not null and tree < 5");
  await until("fewer rows", async () => !(await text()).includes("750 rows") && (await cell(0, 0).innerText()) === "40");
  await page.locator("[aria-label='Clear the filter']").click();
  await is("all rows", () => cell(0, 0).innerText(), "1");
  await page.locator("[aria-label='Earlier filters']").click();
  await choose(/^note is not null$/);
  await is("an earlier filter", filter, "note is not null");
  await page.locator("[aria-label='Clear the filter']").click();
  await is("all rows", () => cell(0, 0).innerText(), "1");
  did("filters by menu");

  // To the row that a value points to, and back to all that point there.
  await cell(4, 1).click({ button: "right" });
  await choose(/^Show its row in trees$/);
  await is("a filter in the other table", filter, "id = 6");
  await is("its row", () => cell(0, 1).innerText(), "Apple");
  await cell(0, 0).click({ button: "right" });
  await choose("Rows that point here", /^harvests, by tree$/);
  await is("the rows that point there", filter, "tree = 6");
  await see("75 rows");
  await page.locator("[aria-label='Clear the filter']").click();
  await page.locator("[role=tab]", { hasText: "trees" }).click();
  await page.locator("[aria-label='Clear the filter']").click();
  // A value with a quote in it.
  await cell(1, 1).click({ button: "right" });
  await choose(/^Only with/);
  await is("a quote is written as the database wants it", filter, "kind = 'O''Henry'");
  await see("13 rows");
  await page.locator("[role=tab]", { hasText: "harvests" }).click();
  await is("the other tab keeps its rows", () => cell(0, 0).innerText(), "1");
  did("links in both directions");

  // Columns: wider, as wide as needed, in another order, hidden, and back.
  const w = async (n) => Math.round((await head(n).boundingBox()).width);
  const was = await w("day"), edge = await head("day").locator(".edge").boundingBox();
  await drag([edge.x + 4, edge.y + 8], [edge.x + 64, edge.y + 8]);
  assert.equal(await w("day"), was + 60);
  assert.equal((await cell(0, 2).boundingBox()).width, was + 60, "the cells follow the header");
  await head("day").locator(".edge").dblclick();
  await until("it fits", async () => Math.abs((await w("day")) - was) < 30);
  await drag(await middle(head("kilos")), await middle(head("tree"), 0.1));
  await is("another order", heads, ["id", "kilos", "tree", "day", "note"]);
  assert.equal(await page.locator(".headline [aria-sort=ascending], .headline [aria-sort=descending]").count(), 0, "dragging doesn't sort");
  await head("day").click({ button: "right" });
  await choose(/^Hide$/);
  await is("a column less", heads, ["id", "kilos", "tree", "note"]);
  await head("kilos").click();
  await head("kilos").click();
  await is("sorted", () => head("kilos").getAttribute("aria-sort"), "descending");
  await is("the largest first", () => cell(0, 3).innerText(), "24.5");
  await head("kilos").click();
  await is("not sorted", () => head("kilos").getAttribute("aria-sort"), "none");
  did("columns are resized, moved, hidden and sorted");

  // Selecting, and what it adds up to. The order on the screen is the one that is copied.
  await is("the first row", () => cell(0, 0).innerText(), "1");
  await drag(await middle(cell(1, 3)), await middle(cell(3, 1)));
  await is("the sum", standing, "3 rows × 2 columns · sum 16.5 · average 2.75");
  // Pasted like by hand, because only some browsers let a page read the clipboard.
  const board = async () => {
    await page.evaluate(() => { const t = document.createElement("textarea"); t.id = "board"; document.body.append(t); t.focus(); });
    await page.keyboard.press("ControlOrMeta+v");
    return page.evaluate(() => { const t = document.getElementById("board"), v = t.value; t.remove(); return v; });
  };
  await alone(async () => {
    await page.keyboard.press("ControlOrMeta+c");
    await is("copied", board, "1.0\t3\n1.5\t4\n2.0\t5");
    await cell(2, 1).click({ button: "right" });
    await choose("Copy as", /^JSON$/);
    await is("as JSON", async () => JSON.parse(await board()), [{ kilos: 1, tree: 3 }, { kilos: 1.5, tree: 4 }, { kilos: 2, tree: 5 }]);
    await page.locator('.lines [data-r="3"] .mark').click();
    await page.locator('.lines [data-r="4"] .mark').click({ modifiers: ["Shift"] });
    await is("whole rows", async () => (await standing()).split(" · ")[0], "2 rows");
    await page.locator('.lines [data-r="4"] .mark').click({ button: "right" });
    await choose("Copy as", /^SQL insert$/);
    await is("as SQL", board, `insert into harvests (id, kilos, tree, note) values (4, 2.0, 5, 'a, "b"');\ninsert into harvests (id, kilos, tree, note) values (5, 2.5, 6, null);\n`);
  });
  did("selecting and copying");

  // Everything that a filter shows is saved, also what isn't on the page yet.
  await page.locator(".where input").first().fill("kilos > 1");
  await page.keyboard.press("Enter");
  await see("2,820 rows");
  // Somebody changes the table. The number is counted again, and doesn't become "many".
  sql("orchard.db", "insert into harvests (id, kilos, tree) values (900001, 7, 3)");
  await see("2,821 rows");
  sql("orchard.db", "delete from harvests where id = 900001");
  await see("2,820 rows");
  await page.locator("[aria-label='Save the rows']").click();
  const [file] = await Promise.all([page.waitForEvent("download"), choose(/^Save as CSV$/)]);
  const saved = readFileSync(await file.path(), "utf8").split("\r\n");
  assert.deepEqual([file.suggestedFilename(), saved.length, saved[0], saved[1], saved[2820]], ["harvests.csv", 2822, "id,kilos,tree,note", "3,1.5,4,", `2999,24.5,40,`]);
  assert.equal(saved[2], '4,2.0,5,"a, ""b"""');
  did("saving all rows of a filter");

  // By hand with a double click, and taken back with one more.
  await cell(0, 4).dblclick();
  await page.keyboard.type("ripe");
  await page.keyboard.press("Enter");
  await see("1 row changed here and not written yet");
  assert.equal(sql("orchard.db", "select coalesce(note, 'nothing') from harvests where id = 3"), "nothing");
  await page.getByRole("button", { name: "Look and write…" }).click();
  await see("Write 1 changed row to harvests");
  await sleep(300);
  await page.keyboard.press("Enter");
  await page.locator(".toast").getByRole("button", { name: "Take back" }).click();
  assert.equal(sql("orchard.db", "select note from harvests where id = 3"), "ripe");
  await see("Take back your last change");
  await sleep(300);
  await page.keyboard.press("Enter");
  await until("it is taken back", () => sql("orchard.db", "select coalesce(note, 'nothing') from harvests where id = 3") === "nothing");
  did("a change with a double click, and back");

  // Menus with the keyboard.
  await cell(2, 1).click();
  await page.keyboard.press("Shift+F10");
  await is("the menu", () => page.locator(".menu .sel .what").innerText(), "Change");
  await page.keyboard.press("o");
  await page.keyboard.press("Enter");
  await is("a filter without a mouse", filter, "kilos > 1 and tree = 6");
  await page.keyboard.press("Shift+F10");
  await page.keyboard.press("Escape");
  await is("no menu", () => page.locator(".menu").count(), 0);
  assert.equal(await filter(), "kilos > 1 and tree = 6", "Esc closes the menu and nothing else");
  did("menus with the keyboard");

  // Everything comes back. What is in production only comes when somebody opens it.
  await left();
  await line("live.db").click();
  await line("people").click();
  await see("This is production");
  await is("the tabs", tabs, ["Start", "harvests", "people", "trees"]);
  // The last tab, so that the one of production stands before it.
  await page.locator("[role=tab]", { hasText: "harvests" }).click();
  await page.locator("[role=tab]", { hasText: "trees" }).click();
  await sleep(600);
  await page.reload();
  await until("the tab that was open", async () => (await page.title()).startsWith("trees · orchard.db"));
  await page.locator("[role=tab]", { hasText: "harvests" }).click();
  await is("the tabs after a reload", tabs, ["Start", "harvests", "trees"]);
  await is("its filter", filter, "kilos > 1 and tree = 6");
  await is("its columns", heads, ["id", "kilos", "tree", "note"]);
  await is("its rows", () => cell(0, 0).innerText(), "5");
  await until("the title says what is open", async () => (await page.title()).startsWith("harvests · orchard.db"));
  const kept = join(home, "state/page"), [name] = readdirSync(kept), all = readFileSync(join(kept, name), "utf8");
  if (process.platform !== "win32") assert.equal(statSync(join(kept, name)).mode & 0o777, 0o600);
  assert.ok(all.includes("harvests") && !all.includes("Somebody") && !all.includes("people"), `nothing of production is kept: ${all}`);
  did("a reload keeps everything but production");

  // Tabs: menu, middle button, and the cross.
  await page.locator("[role=tab]", { hasText: "trees" }).click({ button: "middle" });
  await is("one tab less", tabs, ["Start", "harvests"]);
  await page.locator("[role=tab]", { hasText: "harvests" }).click({ button: "right" });
  await choose(/^Structure$/);
  await is("the structure beside it", tabs, ["Start", "harvests", "harvests: structure"]);
  await page.locator("[role=tab].on [aria-label^=Close]").click();
  await is("closed again", tabs, ["Start", "harvests"]);
  // What isn't written yet isn't lost by a wrong click.
  await cell(0, 4).dblclick();
  await page.keyboard.type("x");
  await page.keyboard.press("Enter");
  await page.locator("[role=tab].on [aria-label^=Close]").click();
  await see("Close harvests without writing what you changed?");
  await page.keyboard.press("Escape");
  await is("still there", tabs, ["Start", "harvests"]);
  assert.deepEqual(faults, []);
  await context.close();
  did("tabs");
}

let browser;
try {
  browser = await engine.launch();
  const done = await Promise.allSettled([600, 1440].map((w) => use(browser, w)));
  const failed = done.filter((d) => d.status === "rejected");
  for (const f of failed) console.error(f.reason);
  if (failed.length) process.exitCode = 1;
  else console.log("The page works with the mouse, 600 and 1440 pixels wide");
} finally {
  await browser?.close();
  for (const s of servers) s.kill();
  rmSync(dir, { recursive: true, force: true });
}
