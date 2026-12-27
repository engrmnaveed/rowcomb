// What changed, and taking exactly that back: the overview of a database, switches, ticks, a button at each row, a selection in the table,
// and older checkpoints. After each step the database itself is asked, because a wrong row here is the worst that can happen.
// Usage: node test/changing.mjs <rowcomb>. It needs `sqlite3`, and no Docker.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
// Another one with BROWSER=firefox or BROWSER=webkit, which is the engine of Safari.
const engine = (await import("playwright-core")).default[process.env.BROWSER ?? "chromium"];

const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb");
const dir = mkdtempSync(join(tmpdir(), "rowcomb-changing-"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const servers = [];

async function use(browser, width) {
  const at = join(dir, String(width), "orchard"), env = { ...process.env, ROWCOMB_HOME: join(dir, String(width), "home") };
  const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
  const sql = (text) => execFileSync("sqlite3", ["-cmd", ".timeout 5000", join(at, "orchard.db"), text], { encoding: "utf8" }).trim();
  mkdirSync(join(at, ".git"), { recursive: true });
  sql(`create table trees (id integer primary key, kind text, field text, height real, planted date, sold boolean);
    with recursive n(i) as (select 1 union all select i + 1 from n where i < 40) insert into trees select i, 'Tree ' || i, 'Field ' || (i % 5), i / 2.0, '2020-01-01', 0 from n;
    create table pickers (id integer primary key, name text); insert into pickers values (1, 'Ann'), (2, 'Bo')`);
  run("checkpoint", "orchard.db");
  sql("update trees set kind = 'Older change' where id = 30");
  run("checkpoint", "orchard.db");
  const damage = "update trees set height = 0 where id in (3, 5, 7, 9); delete from trees where id in (11, 12); insert into trees (id, kind) values (50, 'New'), (51, 'Newer'), (52, 'Newest'); update pickers set name = 'Zoe' where id = 2";
  sql(damage);
  /** What isn't as it was at the last checkpoint. */
  const wrong = () => sql(`select group_concat(id) from (select id from trees where height = 0 or id > 40 union select value from (select 11 as value union select 12) where value not in (select id from trees) order by 1)`);
  assert.equal(wrong(), "3,5,7,9,11,12,50,51,52");
  servers.push(spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" }));

  const page = await (await browser.newContext({ viewport: { width, height: 800 } })).newPage(), faults = [];
  page.setDefaultTimeout(15_000);
  page.on("pageerror", (e) => faults.push(String(e)));
  const press = async (...keys) => { for (const k of keys) await page.keyboard.press(k); };
  const text = () => page.evaluate(() => document.body.innerText);
  const until = async (what, f) => {
    let last;
    for (const start = Date.now(); ; await sleep(25)) {
      try { const r = await f(); if (r !== false) return r; } catch (e) { last = e; }
      if (Date.now() - start > 15_000) throw new Error(`${width}: never came: ${what}\n${last?.message ?? ""}\n${(await text()).replace(/\s*\n\s*/g, " | ").slice(-800)}`);
    }
  };
  const is = (what, f, want) => until(what, async () => { assert.deepEqual(await f(), want); });
  const see = (what) => until(what, async () => (await text()).includes(what));
  const did = (what) => console.log(`  ${width}: ${what}`);
  /** The rows of the comparison, by their key. The left half has all of them, or the only one. */
  const side = page.locator(".half").first();
  const shown = () => side.locator(".row.flow:not(.headline)").evaluateAll((all) => all.map((r) => Number(r.querySelector(".cell").textContent || r.closest(".halves").querySelectorAll(".half")[1].children[[...r.parentElement.children].indexOf(r)].querySelector(".cell").textContent)));
  const row = async (id) => side.locator(".row.flow:not(.headline)").nth((await shown()).indexOf(id));
  const yes = async (title) => { await see(title); await sleep(300); await press("Enter"); await until("done", async () => (await page.locator(".dialog").count()) === 0); };

  /** No letters below 11 pixels, and nothing to press that is hard to hit. */
  const large = async (where) => assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll("body *")].filter((e) => e.getClientRects().length).flatMap((e) => {
    const r = e.getBoundingClientRect(), own = [...e.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim());
    return [e.matches("button, [role=treeitem], [role=tab], input:not([type=checkbox], [type=date]), select, a, label.check") && (r.height < 22 || r.width < 20) && `${e.className || e.tagName} is ${Math.round(r.width)} by ${Math.round(r.height)}`, own && parseFloat(getComputedStyle(e).fontSize) < 11 && `${e.className || e.tagName} is written in ${getComputedStyle(e).fontSize}`].filter(Boolean);
  })), [], `${width}: ${where} has parts that are too small`);

  await page.goto((await until("the server answers", () => run("page", "--link"))).url);
  await see("Found in this project");
  await until("the changes are known", () => page.evaluate(() => typeof window.rowcomb.state.changes["orchard.db"] === "object"));

  // The overview.
  await press("Control+Alt+o");
  await see("What is different");
  await see("+3 new ~5 changed −2 gone");
  await large("the overview");
  await is("both tables", async () => (await page.locator(".card .name").allInnerTexts()).map((x) => x.trim()), ["pickers", "trees"]);
  await page.locator(".card", { hasText: "trees" }).getByRole("button", { name: "Compare" }).click();
  await is("all changes", async () => (await shown()).sort((a, b) => a - b), [3, 5, 7, 9, 11, 12, 50, 51, 52]);
  await large("a comparison");
  // Which rows, and which columns.
  await page.locator(".kinds .n").click();
  await page.locator(".kinds .g").click();
  await is("only the changed ones", shown, [3, 5, 7, 9]);
  await page.locator(".check input").check();
  await is("only what differs", () => side.locator(".headline .name").allInnerTexts(), ["id", "height"]);
  await page.locator(".check input").uncheck();
  await is("every column", async () => (await side.locator(".headline .name").allInnerTexts()).length, 6);
  did("an overview, and only what somebody wants to see");

  // Ticks, also a range with Shift.
  await (await row(3)).locator("input").click();
  await (await row(7)).locator("input").click({ modifiers: ["Shift"] });
  await see("3 rows ticked");
  await is("the boxes say so too", () => side.locator(".row.flow:not(.headline) input").evaluateAll((all) => all.map((b) => b.checked)), [true, true, true, false]);
  await (await row(5)).locator("input").click();
  await see("2 rows ticked");
  // One of them is changed again by somebody else. A tick belongs to what was seen, so it is gone.
  sql("update trees set height = 0, field = 'Elsewhere' where id = 7");
  await see("1 row ticked");
  await page.getByRole("button", { name: "Roll it back…" }).click();
  await yes("Roll back this row of trees in orchard.db to");
  await is("only the third", async () => wrong(), "5,7,9,11,12,50,51,52");
  sql("update trees set field = 'Field 2' where id = 7");
  // Until the page has heard of this, Rowcomb rightly refuses to roll anything back.
  await until("the news", () => page.evaluate(() => window.rowcomb.state.changes["orchard.db"].tables.find((t) => t.table === "trees").rows.find((r) => r.key[0] === "7").now[2] === "Field 2"));
  await page.locator(".kinds .g").click();
  await is("the gone ones again", async () => (await shown()).sort((a, b) => a - b), [5, 7, 9, 11, 12]);
  await (await row(9)).locator("input").click();
  await (await row(12)).locator("input").click();
  await page.getByRole("button", { name: "Roll them back…" }).click();
  await see("Puts back 1 row, changes 1 row back.");
  await yes("Roll back these 2 rows of trees in orchard.db to");
  await is("exactly these two", async () => wrong(), "5,7,11,50,51,52");
  did("ticked rows");

  // The button of one row, and the keys.
  await (await row(11)).hover();
  await (await row(11)).locator("button[aria-label='Roll back this row']").click();
  await yes("Roll back this row of trees");
  await is("only that one", async () => wrong(), "5,7,50,51,52");
  await (await row(5)).locator(".cell").first().click();
  await press("t");
  await see("1 row ticked");
  await press("Control+Alt+z");
  await see("Roll back this row of trees");
  await press("Escape");
  assert.equal(wrong(), "5,7,50,51,52", "Esc changes nothing");
  await press("t");
  await page.locator(".kinds .n").click();
  did("a button at each row, and the same with keys");

  // The menu of a row, with the mouse and with the key. It is about the row under it, or about all that are ticked if that is one of them.
  const say = () => page.locator(".menu .what").allInnerTexts();
  await page.getByRole("button", { name: "None", exact: true }).click();
  await (await row(7)).locator(".cell").nth(3).click({ button: "right" });
  await is("what it offers", async () => (await say()).slice(0, 5), ["Roll back this row…", "Reviewed", "Tick it", "Copy the value as it was", "Copy the value as it is"]);
  await page.locator(".menu .what", { hasText: "Roll back this row…" }).click();
  await is("the row under the mouse", () => page.locator(".edits tbody td").allInnerTexts(), ["7", "height", "0.0", "3.5"]);
  await press("Escape");
  await (await row(5)).locator("input").click();
  await (await row(7)).locator("input").click();
  await (await row(5)).locator(".cell").nth(1).click({ button: "right" });
  await is("both ticked rows", async () => (await say())[0], "Roll back these 2 rows…");
  await press("Escape");
  await (await row(5)).locator("input").click();
  await (await row(7)).locator("input").click();
  await press("Shift+F10");
  await is("the row with the cursor", async () => (await say())[0], "Roll back this row…");
  await press("Escape");
  assert.equal(wrong(), "5,7,50,51,52", "looking at a menu changes nothing");
  // Somebody changes the row while its menu is open. The user has never seen that value, so it isn't written over.
  const height = () => page.evaluate(() => window.rowcomb.state.changes["orchard.db"].tables.find((t) => t.table === "trees").rows.find((r) => r.key[0] === "7")?.now[3]);
  for (const what of ["Roll back this row…", "Tick it"]) {
    await (await row(7)).locator(".cell").nth(3).click({ button: "right" });
    sql("update trees set height = 1 where id = 7");
    await is("the new value", height, "1.0");
    await page.locator(".menu .what", { hasText: what }).click();
    await see("This row has changed again since you chose it");
    assert.equal(await page.locator(".dialog").count(), 0);
    assert.equal(sql("select height from trees where id = 7"), "1.0");
    sql("update trees set height = 0 where id = 7");
    await is("the value from before", height, "0.0");
    await page.evaluate(() => { window.rowcomb.state.told = null; window.rowcomb.draw(); });
  }
  did("the menu of a change");

  // A selection in the table itself.
  await press("ControlOrMeta+k");
  await until("the search", async () => (await page.locator(".actions").innerText()).includes("trees"));
  await page.keyboard.type("trees");
  await press("Enter");
  const cell = (r, c) => page.locator(`.lines [data-r="${r}"] [data-c="${c}"]`), mark = (r) => page.locator(`.lines [data-r="${r}"] .mark`);
  await until("the table", async () => (await cell(5, 0).innerText()) === "6");
  await mark(3).click();
  await mark(6).click({ modifiers: ["Shift"] });
  await mark(4).click({ button: "right" });
  await page.locator(".menu .what", { hasText: "Roll back 2 changed rows…" }).click();
  await yes("Roll back these 2 rows of trees in orchard.db to");
  await is("both of the selection", async () => wrong(), "50,51,52");
  did("changed rows of a selection");

  // An older checkpoint shows more, and only choosing it changes nothing.
  await press("Control+Alt+o");
  const points = page.locator(".point"), count = await points.count();
  await points.nth(count - 1).click();
  await until("the older change", () => page.evaluate(() => window.rowcomb.state.changes["orchard.db"].tables.find((t) => t.table === "trees").rows.some((r) => r.key[0] === "30")));
  assert.equal(sql("select kind from trees where id = 30"), "Older change");
  await points.nth(count - 1).click({ button: "right" });
  await page.locator(".menu .what", { hasText: "Roll back everything to it…" }).click();
  await yes("Roll back everything in orchard.db to");
  await is("as at the beginning", async () => [wrong(), sql("select kind from trees where id = 30"), sql("select name from pickers where id = 2")], ["", "Tree 30", "Bo"]);
  did("an older checkpoint");

  // While it is compared, nobody knows yet whether something has changed. So nothing says that nothing has.
  await see("Nothing has changed.");
  const slow = async (r) => { await sleep(1200); await r.continue(); };
  await page.route("**/api/changes", slow);
  sql("update trees set height = 0 where id = 20");
  await see("Comparing…");
  assert.ok(!(await text()).includes("Nothing has changed"), "the page says that nothing has changed");
  await until("the change", async () => (await text()).includes("1 changed") || (await page.locator(".card", { hasText: "trees" }).count()) > 0);
  await sleep(1500);
  // Until the older checkpoint is compared, somebody chooses another one, or does something else. No question opens under their hands.
  const older = async () => { await points.nth(count - 1).click({ button: "right" }); await page.locator(".menu .what", { hasText: "Roll back everything to it…" }).click(); };
  await older();
  await points.nth(0).click();
  await see("Another checkpoint of orchard.db was chosen meanwhile");
  assert.equal(await page.locator(".dialog").count(), 0);
  await sleep(1500);
  await older();
  await press("ControlOrMeta+k");
  await until("the search", async () => (await page.locator(".actions").count()) > 0);
  const offer = page.getByRole("button", { name: "Roll back…", exact: true }).last();
  await see("orchard.db is compared with");
  assert.equal(await page.evaluate(() => window.rowcomb.state.confirm), null);
  await press("Escape");
  await offer.click();
  await see("Roll back everything in orchard.db to");
  await press("Escape");
  await page.unroute("**/api/changes", slow);
  await page.route("**/api/changes", (r) => r.fulfill({ status: 400, contentType: "application/json", body: '{"why":"orchard.db has stopped answering"}' }));
  await older();
  await see("orchard.db has stopped answering");
  assert.equal(await page.locator(".dialog").count(), 0);
  await page.unroute("**/api/changes");
  sql("update trees set height = 10 where id = 20");
  await is("as before", async () => wrong(), "");
  await until("compared again", () => page.evaluate(() => { const c = window.rowcomb.state.changes["orchard.db"]; return typeof c === "object" && !c.tables.length; }));
  did("a comparison that takes long, or fails");

  // The cursor stays on its row when changes come before it, and the question shows what it is about.
  sql("update trees set height = 0 where id in (20, 22)");
  await page.locator("[role=tab] [aria-label^='Close trees: before and now']").click({ force: true });
  await press("Control+k");
  await page.keyboard.type("trees");
  await press("Enter");
  await until("the table", async () => (await cell(5, 0).innerText()) === "6");
  await until("both changes", () => page.evaluate(() => window.rowcomb.state.changes["orchard.db"].tables.find((t) => t.table === "trees")?.rows.length === 2));
  await cell(21, 0).click();
  await press("Control+d");
  await is("the comparison begins there", () => page.locator(".half").first().locator(".row.cur .cell").first().innerText(), "22");
  sql("update trees set height = 0 where id = 2; insert into trees (id, kind) values (70, 'Later')");
  await is("one before it", async () => (await shown()).sort((a, b) => a - b), [2, 20, 22, 70]);
  await press("Control+Alt+z");
  await is("exactly this row", () => page.locator(".edits tbody td").allInnerTexts(), ["22", "height", "0.0", "11.0"]);
  await yes("Roll back this row of trees in orchard.db to");
  await is("and no other", async () => wrong(), "2,20,70");
  did("the cursor stays on its row");

  // More changes than are listed. Whatever changed again since the look, nothing is rolled back over it.
  sql("with recursive n(i) as (select 1 union all select i + 1 from n where i < 700) insert into pickers select 100 + i, 'Picker ' || i from n");
  await press("Control+Alt+s");
  await see("orchard.db is remembered as it is now");
  sql("update pickers set name = name || '!' where id > 100");
  await until("many changes", () => page.evaluate(() => { const t = window.rowcomb.state.changes["orchard.db"].tables.find((t) => t.table === "pickers"); return t?.changed === 700 && t.rows.length === 500; }));
  await press("Control+Alt+o");
  await page.locator(".card", { hasText: "pickers" }).getByRole("button", { name: "Roll back…" }).click();
  await see("Changes 700 rows back.");
  // Without waiting for the page to hear of it.
  sql("update pickers set name = 'Somebody else' where id = 790");
  await sleep(300);
  await press("Enter");
  await see("Somebody changed something since you looked, so nothing was rolled back");
  assert.equal(sql("select count(*) from pickers where name like '%!'"), "699");
  await press("Escape");
  did("a change that isn't listed counts as well");

  // An older comparison that comes late doesn't replace the one that was chosen.
  let late = true;
  await page.route("**/api/changes", async (r) => { if (late) { late = false; await sleep(900); } await r.continue(); });
  const dots = page.locator(".point"), last = await dots.count();
  await dots.nth(last - 1).click();
  await sleep(100);
  await dots.nth(0).click();
  await sleep(1500);
  await is("the chosen one", () => dots.evaluateAll((all) => all.findIndex((p) => p.classList.contains("on"))), 0);
  await is("and its changes", () => page.evaluate(() => { const s = window.rowcomb.state, c = s.changes["orchard.db"], d = s.start.databases.find((x) => x.name === "orchard.db"); return c.since.id === d.checkpoints[0].id; }), true);
  await page.unroute("**/api/changes");
  did("the comparison that was chosen last");

  // A new row: fixed values come from a list, and a day has a calendar.
  await page.getByTitle("trees in orchard.db", { exact: true }).click();
  await until("the table again", async () => (await cell(5, 0).innerText()) === "6");
  await cell(5, 1).click();
  await press("n");
  await see("A new row for trees");
  await page.keyboard.type("60");
  await is("yes or no", () => page.locator(".dialog select option").allInnerTexts().then((x) => x.slice(1)), ["true", "false"]);
  assert.equal(await page.locator(".dialog [aria-label='Choose a day for planted']").count(), 1);
  await page.locator(".dialog select").selectOption("true");
  await page.locator(".dialog input[type=date]").evaluate((d) => { d.value = "2026-12-24"; d.dispatchEvent(new Event("change", { bubbles: true })); });
  await page.getByRole("button", { name: "Look at it…" }).click();
  await yes("Add a row to trees");
  await is("as it was filled in", async () => sql("select id, planted, sold, kind is null from trees where id = 60"), "60|2026-12-24|true|1");
  assert.deepEqual(faults, []);
  did("a new row");
}

let browser;
try {
  browser = await engine.launch();
  const done = await Promise.allSettled([600, 1440].map((w) => use(browser, w)));
  const failed = done.filter((d) => d.status === "rejected");
  for (const f of failed) console.error(f.reason);
  if (failed.length) process.exitCode = 1;
  else console.log("Exactly what was meant is rolled back, 600 and 1440 pixels wide");
} finally {
  await browser?.close();
  for (const s of servers) s.kill();
  rmSync(dir, { recursive: true, force: true });
}
