// The right mouse button answers everywhere: no spot of the page is silent, whatever is open, and what comes is about the place.
// Beside a chat (600 pixels) and in a wide window. Usage: node test/menus.mjs <rowcomb>. It needs `sqlite3`, and no Docker.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
// Another one with BROWSER=firefox or BROWSER=webkit, which is the engine of Safari.
const which = process.env.BROWSER ?? "chromium", engine = (await import("playwright-core")).default[which];

const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb");
const dir = mkdtempSync(join(tmpdir(), "rowcomb-menus-"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const servers = [];
/** Both windows have one clipboard, so only one of them copies and pastes at a time. */
let turn = Promise.resolve();
const alone = (f) => { const mine = turn.then(f); turn = mine.catch(() => {}); return mine; };

async function use(browser, width) {
  const at = join(dir, String(width), "orchard"), env = { ...process.env, ROWCOMB_HOME: join(dir, String(width), "home") };
  const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
  mkdirSync(join(at, ".git"), { recursive: true });
  const sql = (name, text) => execFileSync("sqlite3", ["-cmd", ".timeout 5000", join(at, name), text], { encoding: "utf8" }).trim();
  sql("orchard.db", `create table trees (id integer primary key, kind text, field text); insert into trees values (1, 'Apple', 'North'), (2, 'Pear', null), (3, 'Plum', 'South'), (4, 'Quince', 'North');
    create table harvests (id integer primary key, tree integer references trees, kilos real check (kilos >= 0)); create index by_kind on trees (kind) where id > 0;
    create trigger grown after insert on trees begin select 1; end; create view heavy as select * from harvests where kilos > 3; insert into harvests values (1, 1, 2.5), (2, 2, 4); create table empty (id integer primary key, words text)`);
  sql("live.db", "create table people (id integer primary key, name text); insert into people values (1, 'Somebody real')");
  run("label", "live.db", "production");
  // Nothing listens on this port.
  writeFileSync(join(at, ".env"), "DATABASE_URL=postgres://ann@127.0.0.1:1/orchard_dev\n");
  run("checkpoint", "orchard.db");
  sql("orchard.db", "update trees set kind = 'Cherry' where id = 1; delete from trees where id = 3; insert into trees values (5, 'Fig', 'South')");
  const server = spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" });
  servers.push(server);

  const context = await browser.newContext({ viewport: { width, height: 800 } });
  const page = await context.newPage(), faults = [];
  page.setDefaultTimeout(15_000);
  page.on("pageerror", (e) => faults.push(String(e)));
  page.on("console", (m) => { if (m.type() === "error" && !m.text().includes("400")) faults.push(m.text()); });
  await page.addInitScript(() => addEventListener("contextmenu", (e) => { window.pressed = [e.clientX, e.clientY]; }, true));
  const press = async (...keys) => { for (const k of keys) await page.keyboard.press(k); };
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
  const did = (what) => console.log(`  ${width}: ${what}`);
  const says = () => page.locator(".menu .what").allInnerTexts();
  const line = (name) => page.locator("[role=treeitem] .name", { hasText: new RegExp(`^${name.replace(".", "\\.")}$`) }).first();
  const act = (name) => page.evaluate((name) => window.rowcomb.actions.find((a) => a.name === name).run(), name);
  const table = (name) => page.evaluate(([name]) => { const s = window.rowcomb.state; s.left = "databases"; s.shown = innerWidth >= 760; s.focus = "middle"; window.rowcomb.draw(); }, [name]).then(async () => {
    if (!(await page.locator(".tool").count())) await page.locator(".strip [aria-label=databases]").click();
    await line(name).click();
  });
  const choose = (name) => page.locator(".menu [role^=menuitem]").filter({ has: page.locator(".what", { hasText: name }) }).click();
  /** Clicks with the right button, says what came, and what must be in it. */
  const right = async (what, l, ...want) => {
    if (Array.isArray(l)) await page.mouse.click(...l, { button: "right" }); else await l.click({ button: "right" });
    await until(`a menu for ${what}`, async () => (await page.locator(".menu").count()) === 1);
    // It never lies under the mouse, or the next click would hit a line in it, and it never leaves the window.
    const [x, y] = await page.evaluate(() => window.pressed), b = await page.locator(".menu").boundingBox();
    assert.ok(!(x >= b.x && x < b.x + b.width && y >= b.y && y < b.y + b.height), `${width}: the menu of ${what} lies under the mouse: ${[x, y]} in ${JSON.stringify(b)}`);
    assert.ok(b.x >= 0 && b.y >= 0 && b.x + b.width <= width && b.y + b.height <= 800, `${width}: the menu of ${what} leaves the window`);
    const all = await says();
    for (const w of want) assert.ok(all.includes(w), `${width}: the menu of ${what} lacks "${w}": ${all.join(", ")}`);
    return all;
  };
  const away = async () => { await press("Escape"); await until("the menu is gone", async () => (await page.locator(".menu").count()) === 0); };
  const only = async (what, l, ...want) => { const all = await right(what, l, ...want); await away(); return all; };

  /** Asks every single thing that can be seen, on a net of six pixels, and goes on as if nothing had been. */
  let asked = 0;
  const everywhere = async (where) => {
    await page.evaluate(() => new Promise((r) => setTimeout(r, 60)));
    const [n, silent] = await page.evaluate(() => {
      const { state } = window.rowcomb, met = new Set(), silent = [];
      for (let y = 2; y < innerHeight; y += 6) for (let x = 2; x < innerWidth; x += 6) {
        const e = document.elementFromPoint(x, y);
        if (!e || met.has(e)) continue;
        met.add(e);
        state.menu = null;
        const click = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX: x, clientY: y });
        e.dispatchEvent(click);
        const all = state.menu?.items ?? [], can = all.filter((i) => i !== "-" && !i.off);
        if (!click.defaultPrevented || !can.length || can.some((i) => !i.run && !i.items?.length)) silent.push(`${e.tagName}.${e.getAttribute("class") ?? ""} at ${x}, ${y}: "${(e.textContent ?? "").slice(0, 30)}"${can.length ? ` with ${can.map((i) => i.name)}` : ""}`);
      }
      state.menu = null;
      return [met.size, silent];
    });
    assert.deepEqual(silent, [], `${width}: ${where} has places without a menu`);
    assert.ok(n > 5, `${width}: ${where} has only ${n} things on it`);
    asked += n;
    await page.evaluate(() => window.rowcomb.draw());
  };

  await page.goto((await until("the server answers", () => run("page", "--link"))).url);
  await see("Found in this project");
  if (width < 760) await everywhere("the window at the left alone");

  // The window at the left, with everything that can stand in it.
  await line("orchard.db").click();
  await until("its tables", () => line("trees").count());
  await page.locator("[aria-label='Columns of trees']").click();
  await until("its columns", () => line("kind").count());
  await line("orchard_dev").click();
  await until("why it doesn't answer", () => page.getByRole("button", { name: "Try again" }).count());
  await everywhere("the databases");
  await only("a database", line("orchard.db"), "Fold it up", "New question", "Roll back everything…");
  await only("a table", line("trees"), "Open", "Structure");
  await only("a column", line("kind"), "Show it in the table", "Filter by kind…", "Copy its name", "Its table");
  await only("a database that doesn't answer", page.locator(".tree .l2.wrap"), "Try again", "Copy this message");
  const tree = await page.locator(".tree").boundingBox(), below = [tree.x + tree.width / 2, tree.y + tree.height - 12];
  await only("the room below the databases", below, "Find a table…", "New question", "Refresh", "Copy the command that adds a database", "Find anything…", "All actions");
  await only("the name of the window", page.locator(".tool .head span"), "Databases", "Changes", "Record");
  await only("the field for a table", page.locator(".treefind input"), "Cut", "Copy", "Paste", "Select all", "Find a table…");
  await only("the edge", page.locator(".strip [aria-label=record]"), "Databases", "Changes", "Record", "All actions");
  await right("the room below", below); await choose("Find a table…");
  await until("the field has the keys", () => page.evaluate(() => document.activeElement?.closest(".treefind") !== null));
  await page.keyboard.type("harv"); await until("one table", async () => !(await line("trees").count())); await press("Escape");
  await act("Changes");
  await until("the checkpoints", () => page.locator(".tree .part").count());
  await everywhere("the changes");
  await only("the name of a database there", page.locator(".part .grp").first(), "What changed", "Remember it as it is now");
  await act("Record");
  await until("the record", () => page.locator(".tree .ev").count());
  await everywhere("the record");
  await only("a line of the record", page.locator(".tree .ev").first(), "Show all of it", "Copy the folder");
  await page.locator(".tree .ev").first().click();
  await until("one of them", () => page.locator(".pane .facts").count());
  await everywhere("one event");
  did("the window at the left");

  // A table: its bars, its rows, the room beside and below them, one row as a whole, and a cell in which somebody types.
  await table("trees");
  await until("its rows", () => page.locator(".lines [data-r='0']").count());
  await until("what changed in it", () => page.locator(".bar.since").count());
  const cell = (row, column) => page.locator(`.lines [data-r="${row}"] [data-c="${column}"]`);
  const g = await page.locator(".grid").boundingBox(), empty = [g.x + g.width / 2, g.y + 300];
  await everywhere("a table");
  const space = await only("the room below the rows", empty, "Add a row…", "Filter the rows…", "Columns", "Select every row that is here", "Save as CSV", "Structure", "Compare with the checkpoint", "Roll back this table…", "Refresh");
  assert.ok(!space.includes("Change"), "empty room isn't a cell");
  await only("a cell", cell(0, 1), "Change", "Only with “Cherry”", "Roll back this row…");
  await only("a header", page.locator(".headline [data-h='1']"), "Sort up", "Hide");
  await only("a row that is gone", page.locator(".row.gone [data-c='1']").first(), "Bring this row back…", "Copy the value as it was", "Show rows that are gone");
  await only("what changed since", page.locator(".bar.since .quiet").first(), "Compare with the checkpoint", "Next change", "Roll back this table…");
  await only("the button for columns", page.locator(".table-bar [aria-label=Columns]"), "id", "kind", "field");
  await only("the button for saving", page.locator("[aria-label='Save the rows']"), "Save as CSV", "Save as JSON");
  await only("the room beside the tabs", [(await page.locator(".tabs").boundingBox()).x + (await page.locator(".tabs").boundingBox()).width - 6, (await page.locator(".tabs").boundingBox()).y + 12], "New question", "Close this tab");
  await only("a tab", page.locator("[role=tab]", { hasText: "trees" }), "Close", "Open");
  await only("where the user is", page.locator(".standing"), "Copy", "Copy as", "Go to the first row");
  await only("the top line", page.locator(".top b"), "Find Anything", "Table", "Light or dark");
  if (width > 760) await only("the path", page.locator(".crumb"), "Open", "Structure");
  await only("the bottom line", page.locator(".hints"), "Find Anything", "Table");
  await right("the room below", empty); await choose("Add a row…");
  await see("A new row for trees");
  await everywhere("a new row");
  await only("a field of a form", page.locator(".dialog input").first(), "Paste", "Cancel");
  assert.ok(!(await right("a form", page.locator(".dialog h2"), "Cancel")).includes("Table"), "beside a form, nothing else can be done");
  await choose("Cancel"); await until("no form", async () => !(await page.locator(".dialog").count()));
  await cell(1, 1).click(); await press("Enter");
  await until("the whole row", () => page.locator(".side").count());
  await everywhere("the whole row");
  await only("a value of the whole row", page.locator(".side dd").nth(1), "Change", "Copy", "Only with “Pear”");
  await only("the room below it", page.locator(".side h2"), "Copy the row as", "Close");
  await right("beside it", page.locator(".side h2")); await choose("Close"); await until("no whole row", async () => !(await page.locator(".side").count()));

  // While somebody types in a cell, a menu neither ends that nor loses a letter.
  await cell(1, 1).dblclick();
  await until("typing", () => page.locator(".typing textarea").count());
  await page.keyboard.type("Pears");
  await only("that cell", page.locator(".typing textarea"), "Paste", "Keep it", "Leave the cell as it was");
  assert.equal(await page.locator(".typing textarea").inputValue(), "Pears");
  await page.keyboard.type("!"); assert.ok((await page.locator(".typing textarea").inputValue()).includes("!"), "the keys come back to the cell");
  await right("that cell", page.locator(".typing textarea")); await choose("Leave the cell as it was");
  await until("the cell as it was", async () => (await cell(1, 1).innerText()) === "Pear");
  assert.equal(await page.evaluate(() => Object.keys(window.rowcomb.state.tabs[window.rowcomb.state.tab].grid.edits).length), 0, "nothing waits");
  await cell(1, 1).dblclick();
  await until("typing again", () => page.locator(".typing textarea").count());
  await page.keyboard.type("Pears");
  await everywhere("a cell in which somebody types");
  // Asking a header ends the typing, and what was typed waits.
  await see("1 row changed here and not written yet");
  await everywhere("a table with something that waits");
  await right("the room below", empty, "Look and write…"); await choose("Drop what isn't written");
  await until("nothing waits", async () => !(await text()).includes("not written yet"));
  did("a table");

  // One menu follows the mouse. The second click means the new place, and not the one before.
  await right("the first cell", cell(0, 1), "Only with “Cherry”");
  await page.mouse.click(...await (async () => { const b = await cell(2, 1).boundingBox(); return [b.x + 8, b.y + 8]; })(), { button: "right" });
  await until("the menu of the other cell", async () => (await says()).includes("Only with “Quince”"));
  // Beside the menu that is open.
  const m = await page.locator(".menu").boundingBox(), free = [m.x > 200 ? m.x - 30 : m.x + m.width + 30, empty[1]];
  await page.mouse.click(...free, { button: "right" });
  await until("the menu of the room below", async () => (await says()).includes("Filter the rows…"));
  assert.equal(await page.locator(".menu").count(), 1);
  // At the bottom and in the corner, it opens to the side where there is room.
  await press("Escape");
  for (const [what, x, y] of [["bottom", g.x + 80, 790], ["corner", width - 6, 790], ["edge", width - 6, g.y + 200]]) await only(`the ${what}`, [x, y]);
  await right("the room below", empty);
  await page.mouse.click(...empty);
  await until("no menu", async () => !(await page.locator(".menu").count()));
  did("one click after the other");

  // Fields for text, with what belongs to them. The browser's own menu comes with Shift.
  const where = page.locator(".where input").first();
  await where.fill("id > 1");
  await only("a filter that is written", where, "Cut", "Paste", "Use this filter", "Show all rows again");
  await right("the filter", where); await choose("Use this filter");
  await until("the filter", async () => (await cell(0, 0).innerText()) === "2");
  await right("the filter", where); await page.locator(".menu .what", { hasText: "Earlier filters" }).hover();
  await until("the earlier filter", async () => (await says()).includes("id > 1")); await press("Escape"); if (await page.locator(".menu").count()) await away();
  await right("the filter", where); await choose("Show all rows again");
  await until("all rows", async () => (await cell(0, 0).innerText()) === "1");
  const own = await page.evaluate(() => { const e = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, shiftKey: true }); document.querySelector(".where input").dispatchEvent(e); return [e.defaultPrevented, !!window.rowcomb.state.menu]; });
  assert.deepEqual(own, [false, false], "with Shift, the browser's own menu comes");
  // Cut and paste, by the menu alone. Only Chromium lets a test allow reading the clipboard, and elsewhere the browser asks the user.
  if (which === "chromium") await alone(async () => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    await where.fill("kind = 'Pear'");
    await where.selectText();
    // Only what is selected can be cut, and a right click on it leaves it selected.
    await page.evaluate(() => { const f = document.querySelector(".where input"); f.setSelectionRange(0, 4); });
    const b = await where.boundingBox();
    await right("a part of the filter", [b.x + 34, b.y + b.height / 2]); await choose("Cut");
    await until("it is cut", async () => (await where.inputValue()) === " = 'Pear'");
    await page.evaluate(() => { const f = document.querySelector(".where input"); f.focus(); f.setSelectionRange(0, 0); });
    await press("Shift+F10"); await until("the menu of the field", async () => (await says()).includes("Paste")); await choose("Paste");
    await until("it is back", async () => (await where.inputValue()) === "kind = 'Pear'");
    assert.equal(await page.evaluate(() => window.rowcomb.state.tabs[window.rowcomb.state.tab].grid.where), "kind = 'Pear'", "the page knows what was pasted");
    await context.clearPermissions();
  });
  await where.fill(""); await press("Escape");
  did("fields for text");

  // The other tabs.
  await table("empty");
  await see("There is no row in it");
  await everywhere("a table without rows");
  await only("no rows", page.locator(".grid p"), "Add a row…", "Structure");
  await act("Structure of This Table");
  await until("the structure", () => page.locator(".pane table.plain").count());
  await everywhere("a structure");
  await only("a column of a structure", page.locator(".pane tbody tr").nth(1), "Show it in the table", "Filter by words…");
  await only("the room beside a structure", page.locator(".pane h1"), "Open", "Ask about it");
  await right("a column", page.locator(".pane tbody tr").nth(1)); await choose("Filter by words…");
  await until("the filter begins", async () => (await page.locator(".where input").first().inputValue()).startsWith("words"));
  await page.locator(".where input").first().fill(""); await press("Escape");
  // What a table is made of, in the words of the database, and what leads here from others.
  await table("trees");
  await act("Structure of This Table");
  await until("its index", async () => (await page.locator(".parts pre").allInnerTexts()).some((x) => /create index by_kind on trees \(kind\) where id > 0/i.test(x)));
  await see("points here, to");
  assert.deepEqual(await page.locator(".parts h2").allInnerTexts(), ["Links", "Indexes", "Triggers", "How it is made"]);
  await everywhere("a structure with all its parts");
  await only("an index", page.locator(".parts .part-of").first(), "Copy how it is made", "Copy its name");
  await page.locator(".parts .link", { hasText: "harvests" }).click();
  await until("the other table", async () => (await page.locator(".pane h1").innerText()) === "harvests");
  await until("how it is made", async () => (await page.locator(".parts pre").last().innerText()).includes("check (kilos >= 0)"));
  await act("Databases"); await right("the database", line("orchard.db")); await choose("About it");
  await see("There is nothing in it besides its tables and views");
  await see("This can read all 3 tables, and change all 3.");
  assert.match(await page.locator(".pane .facts").innerText(), /SQLite \d/);
  await everywhere("about a database");
  await table("trees");
  await act("Compare This Table with the Checkpoint");
  await until("the comparison", () => page.locator(".half").count());
  await everywhere("a comparison");
  await only("a changed row", page.locator(".half .row.chg .cell").nth(1), "Roll back this row…", "Reviewed");
  await only("a header there", page.locator(".half [role=columnheader]").nth(1), "Copy its name", "Side by side");
  await only("the room below a comparison", empty, "The whole table is reviewed", "Tick every row", "Only what differs", "Open the table", "Compare again");
  await right("the room below", empty); await choose("Tick every row"); await see("3 rows ticked");
  await right("the room below", empty); await choose("Take all ticks away"); await until("no ticks", async () => !(await text()).includes("ticked"));
  await act("What Changed in This Database");
  await until("the overview", () => page.locator(".point").count());
  await everywhere("what changed");
  await only("the room there", page.locator(".pane h2").first(), "Remember it as it is now", "Roll back everything…");
  // A checkpoint gets a name, and from then on it is found by it. The page can't delete one.
  const of = await right("a checkpoint", page.locator(".point").first(), "Compare with it", "Keep it under a name…", "Copy the command that deletes it");
  assert.ok(!of.some((x) => /^delete|^forget/i.test(x)), "an agent can press what is on the page");
  await choose("Keep it under a name…"); await see("With a name it stays");
  await everywhere("a name for a checkpoint");
  await page.locator(".dialog input").fill("before the harvest"); await press("Enter");
  await see("It is called before the harvest now, and stays");
  await until("its name", async () => (await page.locator(".point b").allInnerTexts()).includes("before the harvest"));
  assert.equal(run("checkpoints", "orchard.db").checkpoints[0].name, "before the harvest");
  // Nor can it take a name away from one, or put another state under it.
  const named = await right("one with a name", page.locator(".point").first(), "Copy the command that gives it another name");
  assert.ok(!named.some((x) => /^(give|keep)/i.test(x)), "an agent can press what is on the page");
  await press("Escape");
  await act("New Question");
  const question = page.locator(".editor textarea");
  await question.fill("select kind from trees");
  await everywhere("a question");
  await only("a question", question, "Paste", "Run", "Keep it under a name…", "Earlier questions…");
  await right("a question", question); await choose(/^Run$/);
  await until("its answer", () => page.locator(".lines [data-r='0']").count());
  await everywhere("an answer");
  await only("an answer", page.locator(".lines [data-r='0'] [data-c='0']"), "Copy", "Copy as", "Save as CSV");
  const a = await page.locator(".grid").boundingBox();
  assert.ok(!(await only("the room below an answer", [a.x + a.width / 2, a.y + 160], "Columns", "Save as CSV")).includes("Add a row…"), "an answer gets no rows");
  // How it runs: with its index, and without one it says so.
  await question.fill("select * from trees where field = 'North'");
  await right("a question", question, "How it runs"); await choose("How it runs");
  await until("its steps", () => page.locator(".plan tbody tr").count());
  assert.match(await page.locator(".plan tbody tr").first().innerText(), /Scan trees.*reads all of it/s);
  await see("Nothing was run");
  await everywhere("how a question runs");
  await only("a plan", page.locator(".plan tbody tr").first(), "Copy the plan as the database says it");
  await page.getByRole("button", { name: "In its own words" }).click(); await see("SCAN trees");
  await page.getByRole("button", { name: "In its own words" }).click();
  await question.fill("select id from trees where kind = 'Pear' and id > 0"); await press("Control+Alt+p");
  await until("its index", async () => /Search trees/.test(await page.locator(".plan tbody").innerText()) && !(await page.locator(".plan tbody").innerText()).includes("reads all"));
  // Names that know what stands where: a link after on, and the columns behind a short name.
  await question.fill(""); await question.pressSequentially("select * from harvests h join tre");
  await until("the table", async () => (await page.locator(".offer b").allInnerTexts())[0] === "trees"); await press("Tab");
  await page.keyboard.type(" t on h");
  await until("the link", async () => (await page.locator(".offer b").allInnerTexts())[0] === "h.tree = t.id"); await press("Enter");
  await page.keyboard.type(" where t.ki");
  await until("the column", async () => (await page.locator(".offer b").allInnerTexts()).join() === "kind"); await press("Tab");
  assert.equal(await question.inputValue(), "select * from harvests h join trees t on h.tree = t.id where t.kind");
  await question.fill("select nothing from nowhere"); await press("ControlOrMeta+Enter");
  await until("why not", () => page.locator("p.gone[role=alert]").count());
  await everywhere("a question that failed");
  await only("why it failed", page.locator("p.gone[role=alert]"), "Copy this message", "Run");
  await page.evaluate(() => { const s = window.rowcomb.state; s.tab = s.tabs.findIndex((t) => t.kind === "start"); s.shown = false; s.focus = "middle"; window.rowcomb.draw(); });
  await until("the start", async () => (await text()).includes("Rowcomb found 3 databases"));
  await everywhere("the start, with no window at the left");
  await only("a database at the start", page.locator(".pane tbody tr", { hasText: "live.db" }), "Show its tables", "Copy its address, without the password");
  await only("the room at the start", [width / 2, 640], "Refresh", "Copy the command that adds a database", "Databases");
  did("the other tabs");

  // What lies above the page. There, nothing below it can be reached, and no menu gives the answer to a question.
  const over = async (what, open, ...want) => {
    await open(); await until(what, () => page.locator(".dialog").count());
    await everywhere(what);
    const all = await right(what, page.locator(".dialog h2, .dialog .seekfield svg").first(), "Cancel", ...want);
    assert.ok(!all.some((x) => /roll back|show the rows|^table$|^go to$/i.test(x)), `${width}: ${what} offers ${all}`);
    await choose("Cancel"); await until(`${what} is closed`, async () => !(await page.locator(".dialog").count()));
  };
  await over("the search", () => act("Find Anything"));
  await over("the letters", () => act("Navigate"));
  await table("trees"); await until("its rows", () => page.locator(".lines [data-r='0']").count());
  await over("rolling back", () => act("Roll Back This Table"), "Copy what it says");
  if (!(await page.locator(".tool").count())) await page.locator(".strip [aria-label=databases]").click();
  await line("live.db").click(); await until("its table", () => line("people").count());
  // Only a person gets this question, and this page belongs to nobody. So it is shown here without being asked.
  await over("production", () => page.evaluate(() => { Object.assign(window.rowcomb.state, { overlay: "production", overlayText: "live.db\npeople" }); window.rowcomb.draw(); }), "Copy what it says");
  if (!(await page.locator(".tool").count())) await page.locator(".strip [aria-label=databases]").click();
  await line("people").click();
  await until("its warning", () => page.locator(".bar.alarm").count());
  await see("Refused by Rowcomb");
  await everywhere("a table of production");
  const live = await only("the room below production", empty, "Structure", "Refresh");
  assert.ok(!live.some((x) => /add a row|roll back|write|drop/i.test(x)), `production can't be changed: ${live}`);
  await right("the warning", page.locator(".bar.alarm"), "Show its tables", "Copy its name"); await choose("Copy its name");
  await see("The name copied");
  await everywhere("a message");
  await only("a message", page.locator(".toast .wrap"), "Copy this message", "Close");
  await right("a message", page.locator(".toast .wrap")); await choose(/^Close$/); await until("no message", async () => !(await page.locator(".toast").count()));
  assert.deepEqual(faults, []);
  did(`${asked} things were asked, and each of them had an answer`);
}

let browser;
try {
  browser = await engine.launch();
  const done = await Promise.allSettled([600, 1440].map((w) => use(browser, w)));
  const failed = done.filter((d) => d.status === "rejected");
  for (const f of failed) console.error(f.reason);
  if (failed.length) process.exitCode = 1;
  else console.log("The right mouse button answers everywhere, 600 and 1440 pixels wide");
} finally {
  await browser?.close();
  for (const s of servers) s.kill();
  rmSync(dir, { recursive: true, force: true });
}
