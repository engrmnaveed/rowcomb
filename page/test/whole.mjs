// Drives the page in a real browser, with the keyboard alone, beside a chat (600 pixels) and in a wide window.
// Usage: node test/whole.mjs <rowcomb>. It needs Docker, and starts a PostgreSQL of its own with a million rows.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
// Another one with BROWSER=firefox or BROWSER=webkit, which is the engine of Safari.
const engine = (await import("playwright-core")).default[process.env.BROWSER ?? "chromium"];

const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb");
const box = `rowcomb-test-page-${process.pid}`;
const dir = mkdtempSync(join(tmpdir(), "rowcomb-page-"));
const docker = (...a) => execFileSync("docker", a, { encoding: "utf8", stdio: ["pipe", "pipe", "inherit"] }).trim();
const psql = (db, sql) => execFileSync("docker", ["exec", "-i", box, "psql", "-h", "127.0.0.1", "-U", "postgres", "-qAtX", "-v", "ON_ERROR_STOP=1", db], { encoding: "utf8", input: sql }).trim();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const servers = [];
let browser;

function project(name, port) {
  const at = join(dir, name, "orchard"), home = join(dir, name, "home");
  mkdirSync(join(at, ".git"), { recursive: true });
  writeFileSync(join(at, ".env"), `DATABASE_URL=postgres://postgres@localhost:${port}/${name}\nLIVE_URL=postgres://postgres:s3cret@localhost:${port}/orchard\n`);
  const env = { ...process.env, ROWCOMB_HOME: home };
  const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
  run("label", "orchard", "production");
  run("checkpoint", name);
  // What an agent did before anybody looked.
  const agent = (command) => execFileSync(rowcomb, ["guard", "--event"], { cwd: at, env, encoding: "utf8", input: JSON.stringify({ hook_event_name: "PreToolUse", tool_name: "Bash", cwd: at, tool_input: { command } }) });
  assert.match(agent(`psql postgres://postgres@localhost:${port}/${name} -c 'truncate table trees, harvests restart identity cascade'`), /took a checkpoint/);
  assert.match(agent(`psql postgres://postgres@localhost:${port}/orchard -c 'truncate people'`), /deny/);
  // Started here and not by `rowcomb page`, so that it can be ended for certain.
  const server = spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" });
  servers.push(server);
  return { name, run, home, server };
}

async function walk(p, width, height) {
  const link = await until("the server answers", () => { try { return readdirSync(join(p.home, "state/serve")).length && p.run("page", "--link").url; } catch { return false; } });
  const context = await browser.newContext({ viewport: { width, height } });
  const page = await context.newPage();
  const elsewhere = [], faults = [], took = [];
  page.on("requestfinished", (r) => { if (r.url().endsWith("/api/rows")) took.push(r.timing().responseEnd); });
  page.on("request", (r) => { if (!r.url().startsWith("http://127.0.0.1:")) elsewhere.push(r.url()); });
  // Comparing goes through whole tables. Twice at the same time would only take the memory twice.
  let comparing = 0, most = 0, compared = 0;
  page.on("request", (r) => { if (r.url().endsWith("/api/changes")) { most = Math.max(most, ++comparing); compared++; } });
  for (const over of ["requestfinished", "requestfailed"]) page.on(over, (r) => { if (r.url().endsWith("/api/changes")) comparing--; });
  page.on("console", (m) => { if (m.type() === "error" && !m.text().includes("400")) faults.push(m.text()); });
  page.on("pageerror", (e) => faults.push(String(e)));
  // There is no mouse in here. Whatever this does, a person can do with the keys alone.
  const press = async (...keys) => { for (const k of keys) await page.keyboard.press(k); };
  const text = () => page.evaluate(() => document.body.innerText);
  const see = (what, more = "") => until(`${what} ${more}`, async () => (await text()).includes(what), text);
  const gone = (what) => until(`${what} is gone`, async () => !(await text()).includes(what), text);
  const cursor = () => page.evaluate(() => document.querySelector(".row.cur .cell")?.textContent ?? document.querySelector(".row.cur .mark")?.textContent);
  // What is cut off can't be seen, and doesn't make the window scroll either. So every part is asked where it ends.
  const fits = async (where) => assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll(".top, .top .right, .tool, .tool .head kbd, .tree [role=treeitem], .tree .end, .mid, .bar, .btn, .side, .dialog")]
    .filter((e) => e.getClientRects().length && e.getBoundingClientRect().right > innerWidth + 0.5 && !e.closest(".halves")).map((e) => `${e.className}: ${e.textContent.slice(0, 40)}`)), [], `${where} is wider than the window`);
  const did = (what) => console.log(`  ${width}: ${what} (${memory(p.server)} MB)`);

  await page.goto(link);
  await see("Found in this project");
  assert.ok(!page.url().includes("open"), "the secret stays in the address");
  await fits("the start");

  await press("Enter");
  await see("harvests");
  await press("ArrowDown");
  const start = Date.now();
  await press("Enter");
  await until("rows", async () => (await cursor()) === "1", text);
  limit(`${width}: from Enter to the first rows`, Date.now() - start, 1000, "ms");
  await see("of about 1,000,");
  await fits("a table");
  await press("PageDown", "ArrowDown", "ArrowRight");
  assert.equal(await cursor(), "22");
  // To the end and back, and through several loads on the way.
  await press("Control+End");
  await until("the last row", async () => (await cursor()) === "1000000", text);
  await see("Last row of about 1,000,");
  // As fast as the rows come. Through every load, the cursor has to stay on its row.
  const loaded = () => page.evaluate(() => { const t = window.rowcomb.state.tabs[window.rowcomb.state.tab]; return !t.grid.busy && (t.grid.row > 60 || !t.grid.before); });
  const inView = () => page.evaluate(() => { const r = document.querySelector(".row.cur")?.getBoundingClientRect(), g = document.querySelector(".grid").getBoundingClientRect(); return !!r && r.top >= g.top && r.bottom <= g.bottom; });
  for (let i = 0; i < 25; i++) { await press("PageUp"); await until("more rows", loaded); await until("the marked row in view", inView, cursor); }
  await until("rows before", async () => (await cursor()) === "999500", cursor);
  await see("Row 501 from the end");
  // Opening a table and scrolling through it is no reason to compare once more.
  assert.equal(compared, 1, `compared ${compared} times although nothing has changed`);
  // What changes far away from the start shows up as well, and nothing moves meanwhile.
  psql(p.name, "update harvests set picker = 'Zoe' where id = 999500");
  await until("a change far down", () => page.evaluate(() => document.querySelector(".row.cur")?.textContent.includes("Zoe")), text);
  assert.equal(await cursor(), "999500");
  psql(p.name, "update harvests set picker = 'Ann' where id = 999500");
  const drawn = await page.evaluate(() => document.querySelectorAll(".row").length);
  assert.ok(drawn < 140, `${drawn} rows are drawn`);
  const windows = took.splice(0).sort((a, b) => a - b);
  limit(`${width}: the next rows while scrolling`, Math.round(windows[windows.length >> 1]), 50, "ms");
  await press("Control+Home");
  await until("the first row", async () => (await cursor()) === "1", cursor);
  // The server throws everybody out, as when it is started again. The page finds its way back, and hears of the next change by itself.
  psql(p.name, "select count(pg_terminate_backend(pid)) from pg_stat_activity where application_name = 'rowcomb' and datname = current_database()");
  await sleep(300);
  psql(p.name, "update harvests set picker = 'Zoe' where id = 2");
  const second = () => page.evaluate(() => document.querySelectorAll(".lines .row, .row")[1]?.parentElement.innerText.includes("Zoe"));
  await until("news after the connection was lost", second, text);
  psql(p.name, "update harvests set picker = 'Cem' where id = 2");
  await until("and the next one", async () => !(await second()), text);
  did("a million rows, to the end and back");

  // Sorting, and searching.
  await press("Home", "ArrowRight", "ArrowRight", "ArrowRight", "s", "s");
  await see("Sorted by kilos ↓");
  await press("s");
  await gone("Sorted by");
  await press("/");
  // The page can be drawn again at any moment, because somebody else changes something. That must not take away what is being typed.
  await page.keyboard.type("day = '2020-01-02' and tree > 0");
  await page.evaluate(() => { window.rowcomb.draw(); return new Promise((go) => setTimeout(go, 50)); });
  await press("Enter");
  await until("rows of that day", async () => (await cursor()) === "450", text);
  await see("Row 1 of 450");
  await press("Escape");
  await until("all rows", async () => (await cursor()) === "1", text);
  await press("Control+f");
  await page.keyboard.type("2020-01-02");
  await press("Enter");
  await until("rows with that text", async () => (await cursor()) === "450", text);
  await see("Row 1 of 450");
  await press("Escape");
  await until("all rows", async () => (await cursor()) === "1", text);
  // A condition that is wrong says why, and one can't get out of a filter to change something.
  for (const [wrong, why] of [["kilo > 5", "kilo"], ["true); delete from harvests; --", "syntax error"]]) {
    await press("/");
    await page.keyboard.type(wrong);
    await press("Enter");
    await see(why, "about a wrong filter");
    await until("it is said beside the filter", () => page.evaluate(() => !!document.querySelector(".bar.bad")), text);
    await fits("a wrong filter");
    await press("Escape");
    await until("all rows", async () => !(await page.evaluate(() => !!document.querySelector(".bar.bad"))) && (await cursor()) === "1", text);
  }

  // Somebody else changes something, and nobody presses a key.
  psql(p.name, "update harvests set kilos = 0 where id in (5, 9, 14); delete from harvests where id = 12; insert into harvests values (1000001, 4, '2026-12-26', 6.1, 'Ann')");
  await see("+1 new ~3 changed −1 gone", "without a key");
  await press("F7", "F7");
  assert.equal(await cursor(), "9");
  await press("Enter");
  await see("was ", "in the whole row");
  await fits("a whole row");
  did("changes show up by themselves");

  await press("Control+d");
  await see("~3 changed");
  assert.equal(await cursor(), "9", "the comparison begins where the table was");
  assert.equal(await page.evaluate(() => document.querySelectorAll(".half").length), width < 760 ? 1 : 2);
  await fits("a comparison");
  await press("Space");
  await see("✓ reviewed");
  await press("u", "u");

  // One row.
  await press("Shift+F7");
  const before = psql(p.name, "select kilos from harvests where id = 14");
  assert.equal(await cursor(), "9");
  await press("Control+Alt+z");
  await see(`Roll back this row of harvests in ${p.name} to`);
  await press("Escape");
  await gone("Roll back this row of harvests");
  assert.equal(psql(p.name, "select kilos from harvests where id = 9"), "0.0", "Esc must change nothing");
  await press("Control+Alt+z");
  await see("Puts the old values back.");
  await sleep(300);
  await press("Enter");
  await see("~2 changed");
  assert.equal(psql(p.name, "select kilos > 0 from harvests where id = 9"), "t");
  assert.equal(psql(p.name, "select kilos from harvests where id = 14"), before, "only one row was meant");
  did("one row rolled back");

  // Somebody changes the table while the question is on the screen.
  await press("Control+Alt+t");
  await see(`Roll back harvests in ${p.name} to`);
  psql(p.name, "update harvests set kilos = 77 where id = 5");
  await sleep(300);
  await press("Enter");
  await until("the roll back is refused", async () => /changed something since you looked/.test(await text()), text);
  assert.equal(psql(p.name, "select kilos from harvests where id = 5"), "77.0");
  await press("Escape");
  await see("77.0");
  await press("Control+Alt+t");
  await see("changes 2 rows back");
  await sleep(300);
  await press("Enter");
  await see("Nothing has changed in harvests");
  assert.equal(psql(p.name, "select count(*), sum(kilos), max(id) from harvests"), psql("orchard_first", "select count(*), sum(kilos), max(id) from harvests"));
  did("a table rolled back, but not over somebody else's change");

  // What changed, with a checkpoint whose reason is long.
  await press("Alt+0");
  await see("Checkpoints of");
  await see("before: psql");
  await fits("the changes");

  // Changing by hand: two cells and a row that goes. Nothing is written before it was looked at.
  await press("F4");
  await until("the table again", async () => (await text()).includes("Row ") && !!(await cursor()), text);
  await press("Control+Home");
  await until("the first row", async () => (await cursor()) === "1", cursor);
  const row = (id) => psql(p.name, `select kilos, coalesce(picker, 'NULL') from harvests where id = ${id}`);
  const [one, two, four] = [row(1), row(2), row(4)];
  await press("Home", "ArrowRight", "ArrowRight", "ArrowRight", "F2");
  await page.keyboard.type("12.5");
  // A refresh in the middle of typing takes nothing away here either.
  await page.evaluate(() => { window.rowcomb.draw(); return new Promise((go) => setTimeout(go, 50)); });
  await press("Tab");
  await page.keyboard.type("Ann O'Neill");
  await press("Enter");
  await see("1 row changed here and not written yet");
  await press("ArrowDown", "F2");
  await page.keyboard.type("nobody will see this");
  await press("Escape", "Delete", "ArrowDown", "ArrowDown", "Control+Alt+n");
  await see("3 rows changed here and not written yet");
  await fits("a table with changes by hand");
  assert.deepEqual([row(1), row(2)], [one, two], "nothing is written yet");
  await press("Control+s");
  await see("Write 3 changed rows to harvests");
  const edits = () => page.evaluate(() => [...document.querySelectorAll(".edits tbody tr")].map((r) => [...r.children].map((c) => c.textContent)));
  await until("the look at them", async () => (await edits()).length > 0, text);
  assert.deepEqual(await edits(), [["1", "kilos", "0.2", "12.5"], ["", "picker", "Bo", "Ann O'Neill"], ["2", "the row is removed"], ["4", "picker", four.split("|")[1], "NULL"]]);
  await fits("the look at the changes");
  await sleep(300);
  await press("Enter");
  await see("Written");
  assert.deepEqual([row(1), row(2), row(4)], ["12.5|Ann O'Neill", "", "0.5|NULL"]);
  await press("Control+Alt+Backspace");
  await see("Take back your last change");
  await sleep(300);
  await press("Enter");
  await see("Taken back");
  assert.deepEqual([row(1), row(2), row(4)], [one, two, four]);
  // A row that somebody else has changed in the meantime isn't written over.
  await press("Control+Home");
  await until("the first row", async () => (await cursor()) === "1", cursor);
  await press("Home", "ArrowRight", "ArrowRight", "ArrowRight", "F2");
  await page.keyboard.type("5");
  await press("Enter");
  await see("1 row changed here and not written yet");
  psql(p.name, "update harvests set kilos = 44 where id = 1");
  await press("Control+s");
  await see("Write 1 changed row");
  await sleep(300);
  await press("Enter");
  await see("Somebody has changed this row since you looked");
  assert.equal(row(1), "44.0|Bo");
  psql(p.name, "update harvests set kilos = 0.2 where id = 1");
  await press("Escape", "Control+Alt+d");
  await see("1 change dropped");
  // A new row.
  await press("n");
  await see("A new row for harvests");
  for (const v of ["1000007", "3", "2026-12-27", "7.5"]) { await page.keyboard.type(v); await press("Tab"); }
  await fits("a new row");
  await press("Enter");
  await see("Add a row to harvests");
  await sleep(300);
  await press("Enter");
  await see("Written");
  assert.equal(psql(p.name, "select tree, kilos, picker is null from harvests where id = 1000007"), "3|7.5|t");
  await press("Control+Alt+Backspace");
  await see("Take back your last change");
  await sleep(300);
  await press("Enter");
  await see("Taken back");
  assert.equal(psql(p.name, "select count(*) from harvests"), "1000000");
  did("cells, a removed row and a new one, by hand and taken back");

  // A question.
  await press("Control+.");
  await see("Press a letter");
  await press("q");
  await see("It can only read.");
  await page.keyboard.type("select h.ki");
  await press("Control+Space");
  await gone("kilosnumeric");
  await press("ControlOrMeta+a");
  await page.keyboard.type("select picker, count(*) from harvests h where h.kil");
  await until("names are offered", () => page.evaluate(() => document.querySelector(".offer .sel b")?.textContent === "kilos"), text);
  await press("Enter");
  await page.keyboard.type(" > 1 group by 1 order by 1");
  await press("Control+Enter");
  await see("rows in");
  await see("Cem");
  await fits("a question");
  await press("ControlOrMeta+a");
  await page.keyboard.type("with x as (delete from harvests returning 1) select count(*) from x");
  await press("Control+Enter");
  await until("a question can't change anything", async () => !!(await page.evaluate(() => document.querySelector("p.gone")?.textContent)), text);
  assert.equal(psql(p.name, "select count(*) from harvests"), "1000000");
  // The same as a change that somebody means.
  await press("ControlOrMeta+a");
  await page.keyboard.type("update harvests set picker = 'Dee' where id < 4");
  await press("Control+Enter");
  await see("Only questions that read");
  await press("Control+Shift+Enter");
  await see("Change 3 rows in");
  assert.equal(psql(p.name, "select count(*) from harvests where picker = 'Dee'"), "0");
  await sleep(300);
  await press("Enter");
  await see("Written");
  assert.equal(psql(p.name, "select count(*) from harvests where picker = 'Dee'"), "3");
  did("a question, one that wants to delete, and one that may");

  // Production. This page was opened by a script, so it is told no rows.
  await press("Alt+1");
  await until("the databases", () => page.evaluate(() => document.querySelector(".tool .head")?.textContent.includes("Databases")), text);
  await press("End", "ArrowRight");
  await see("people");
  await press("End", "Enter");
  await see("This is production");
  await see("Refused by Rowcomb");
  assert.ok(!(await text()).includes("Somebody real"));
  assert.ok(await page.evaluate(() => !!document.querySelector(".app.live")), "production has its frame");
  await fits("production");
  const offered = await page.evaluate(() => window.rowcomb.actions.filter((a) => !a.when || a.when()).map((a) => a.name));
  assert.ok(!offered.some((n) => /Roll Back|Remember|Cell|Add a Row|Remove|Write|as a Change/.test(n)), `production offers ${offered}`);
  did("production shows no rows and offers no roll back");

  // The record, and every action by its name.
  await press("Alt+9");
  await see("Rolled back");
  await see("Stopped");
  await fits("the record");
  await press("Control+Shift+a");
  await page.keyboard.type("databases");
  await press("Enter");
  await until("the databases by name", () => page.evaluate(() => document.querySelector(".tool .head")?.textContent.includes("Databases")), text);
  const twice = await page.evaluate(() => {
    const all = window.rowcomb.actions, count = (of) => of.filter((k, i) => k && of.indexOf(k) !== i);
    return [...count(all.flatMap((a) => [a.key, ...(a.also ?? [])])), ...count(all.map((a) => a.letter))];
  });
  assert.deepEqual(twice, [], "two actions have the same key");

  // What was reviewed is still known after a reload, and the page still works without its link.
  psql(p.name, "update harvests set picker = 'Eve' where id < 4");
  await page.reload();
  // What was open is there again. The question is one that changes rows, so it mustn't run by itself.
  await until("the question again", () => page.evaluate(() => document.querySelector("textarea")?.value === "update harvests set picker = 'Dee' where id < 4"), text);
  await until("the open tabs", () => page.evaluate(() => ["harvests", "Question 1"].every((n) => [...document.querySelectorAll("[role=tab]")].some((t) => t.textContent.includes(n)))), text);
  await sleep(300);
  assert.equal(await page.evaluate(() => document.querySelectorAll(".mid .grid").length), 0, "a question was asked again without anybody");
  assert.equal(psql(p.name, "select count(*) from harvests where picker = 'Eve'"), "3");
  assert.deepEqual(elsewhere, [], "the page loads something from elsewhere");
  assert.equal(most, 1, `the page asked for ${most} comparisons at once`);
  assert.deepEqual(faults, []);
  await context.close();
  did("everything");
}

/** What a program takes now, in megabytes. */
const memory = (s) => Math.round(Number(execFileSync("ps", ["-o", "rss=", "-p", String(s.pid)], { encoding: "utf8" })) / 1000);
/** From docs/architecture.md. */
function limit(what, is, most, unit) {
  console.log(`  ${what}: ${is} ${unit} of at most ${most}`);
  assert.ok(is <= most, `${what}: ${is} ${unit} is more than ${most}`);
}

/** Waits for something. How long it may take is said by the limits. This only ends a test that hangs, also on a slow machine. */
async function until(what, f, shown) {
  const start = Date.now();
  for (;;) {
    const r = await f();
    if (r) return r;
    if (Date.now() - start > 45_000) throw new Error(`Never came: ${what}\n${shown ? String(await shown()).replace(/\s*\n\s*/g, " | ").slice(-600) : ""}`);
    await sleep(25);
  }
}

try {
  docker("run", "-d", "--rm", "--name", box, "--memory", "1g", "--shm-size", "128m", "-p", "127.0.0.1::5432", "-e", "POSTGRES_HOST_AUTH_METHOD=trust", "-e", "POSTGRES_DB=orchard_first", "postgres:17-alpine", "-c", "fsync=off", "-c", "max_wal_size=2GB");
  const port = docker("port", box, "5432").split(":").pop();
  await until("PostgreSQL answers", () => { try { execFileSync("docker", ["exec", box, "pg_isready", "-q", "-h", "127.0.0.1", "-d", "orchard_first"], { stdio: "ignore" }); return true; } catch { return false; } });
  psql("orchard_first", `create table trees (id int primary key, kind text not null, height numeric(4,1));
    insert into trees select i, (array['Apple','Pear','Quince'])[1 + i % 3], (i % 70) / 10.0 from generate_series(1, 1200) i;
    create table harvests (id int not null, tree int not null, day date not null, kilos numeric(8,1) not null, picker text);
    insert into harvests select i, 1 + i % 1200, date '2020-01-01' + i / 450, 0.1 + (i % 251) / 10.0, (array['Ann','Bo','Cem',null])[1 + i % 4] from generate_series(1, 1000000) i;
    alter table harvests add primary key (id), add foreign key (tree) references trees;
    vacuum analyze`);
  psql("postgres", "create database orchard; create database orchard_beside template orchard_first; create database orchard_wide template orchard_first");
  psql("orchard", "create table people (id int primary key, name text); insert into people values (1, 'Somebody real')");
  const places = [[project("orchard_beside", port), 600, 900], [project("orchard_wide", port), 1440, 900]];
  browser = await engine.launch();
  // Both at once, because they have nothing in common but the server.
  const done = await Promise.allSettled(places.map((p) => walk(...p)));
  // After everything that was done with a million rows.
  for (const s of servers) limit("the server's memory", memory(s), 50, "MB");
  const failed = done.filter((d) => d.status === "rejected");
  for (const f of failed) console.error(f.reason);
  if (failed.length) process.exitCode = 1;
  else console.log("The page works with the keyboard alone, 600 and 1440 pixels wide");
} finally {
  await browser?.close();
  for (const s of servers) s.kill();
  try { docker("rm", "-f", box); } catch { /* It never started. */ }
  rmSync(dir, { recursive: true, force: true });
}
