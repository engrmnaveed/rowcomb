// Finding one's way and asking: one search for everything, the tree, the menu, the look, and questions with colours, a memory and names.
// Usage: node test/asking.mjs <rowcomb>. It needs `sqlite3`, and no Docker.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
// Another one with BROWSER=firefox or BROWSER=webkit, which is the engine of Safari.
const engine = (await import("playwright-core")).default[process.env.BROWSER ?? "chromium"];

const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb");
const dir = mkdtempSync(join(tmpdir(), "rowcomb-asking-"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const servers = [];

async function use(browser, width) {
  const at = join(dir, String(width), "orchard"), env = { ...process.env, ROWCOMB_HOME: join(dir, String(width), "home") };
  const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
  mkdirSync(join(at, ".git"), { recursive: true });
  const sql = (name, text) => execFileSync("sqlite3", ["-cmd", ".timeout 5000", join(at, name), text], { encoding: "utf8" }).trim();
  sql("orchard.db", "create table trees (id integer primary key, kind text); insert into trees values (1, 'Apple'), (2, 'Pear'), (3, 'Apple'); create table harvests (id integer primary key, tree integer, kilos real); insert into harvests values (1, 1, 2.5), (2, 3, 4.0); create view heavy as select * from harvests where kilos > 3");
  sql("notes.db", "create table notes (id integer primary key, words text)");
  sql("live.db", "create table people (id integer primary key, name text)");
  run("label", "live.db", "production");
  // Nothing listens on this port.
  writeFileSync(join(at, ".env"), "DATABASE_URL=postgres://ann@127.0.0.1:1/orchard_dev\n");
  const server = spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" });
  servers.push(server);

  const page = await (await browser.newContext({ viewport: { width, height: 800 }, colorScheme: "dark" })).newPage(), faults = [], asked = [], lost = [];
  page.setDefaultTimeout(15_000);
  page.on("response", (r) => asked.push(`${new URL(r.url()).pathname.replace(/^.open.*/, "/open/…")} ${r.status()}`));
  page.on("requestfailed", (r) => lost.push(`${new URL(r.url()).pathname}: ${r.failure()?.errorText}`));
  page.on("pageerror", (e) => faults.push(String(e)));
  page.on("console", (m) => { if (m.type() === "error" && !m.text().includes("400")) faults.push(m.text()); });
  const press = async (...keys) => { for (const k of keys) await page.keyboard.press(k); };
  const type = (t) => page.keyboard.type(t);
  const text = () => page.evaluate(() => document.body.innerText);
  const until = async (what, f) => {
    for (const start = Date.now(); ; await sleep(25)) {
      let r = false;
      try { r = await f(); } catch { /* Not yet. */ }
      if (r) return r;
      if (Date.now() - start > 15_000) throw new Error(`${width}: never came: ${what}\n${(await text()).replace(/\s*\n\s*/g, " | ").slice(-900)}\nThe browser said: ${[...faults, ...lost].join(" | ") || "nothing"}. It is at ${page.url().replace(/#.*/, "")}, and has asked for: ${asked.slice(0, 12).join(", ")}`);
    }
  };
  let last;
  const is = (what, f, want) => until(`${what}: ${JSON.stringify(want)}`, async () => { last = await f(); try { assert.deepEqual(last, want); return true; } catch { return false; } }).catch((e) => { throw new Error(`${e.message}\nIt was ${JSON.stringify(last)}`); });
  const see = (what) => until(what, async () => (await text()).includes(what));
  const did = (what) => console.log(`  ${width}: ${what}`);
  const names = () => page.locator(".tree [role=treeitem] .name").allInnerTexts();
  const tabs = () => page.locator("[role=tab] > span").allInnerTexts();
  const field = () => page.locator("textarea[aria-label^='A question']").inputValue();
  const answer = () => page.evaluate(() => [...document.querySelectorAll(".lines .row")].map((r) => [...r.querySelectorAll(".cell")].map((c) => c.textContent)));

  /** No letters below 11 pixels, and nothing to press that is hard to hit. */
  const large = async (where) => assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll("body *")].filter((e) => e.getClientRects().length).flatMap((e) => {
    const r = e.getBoundingClientRect(), own = [...e.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim());
    return [e.matches("button, [role=treeitem], [role=tab], input:not([type=checkbox], [type=date]), select, a, label.check") && (r.height < 22 || r.width < 20) && `${e.className || e.tagName} is ${Math.round(r.width)} by ${Math.round(r.height)}`, own && parseFloat(getComputedStyle(e).fontSize) < 11 && `${e.className || e.tagName} is written in ${getComputedStyle(e).fontSize}`].filter(Boolean);
  })), [], `${width}: ${where} has parts that are too small`);

  await page.goto((await until("the server answers", () => run("page", "--link"))).url);
  await see("Found in this project");

  // The tree: a server that doesn't answer says so in plain words, and can be asked again.
  await page.locator(".tree .name", { hasText: /^orchard_dev$/ }).click();
  await see("Nothing answers at 127.0.0.1:1. Is the server running?");
  await page.locator(".tree button", { hasText: "Try again" }).click();
  await see("Nothing answers at 127.0.0.1:1");
  await page.locator(".tree .name", { hasText: /^orchard_dev$/ }).click();
  await page.locator(".tree .name", { hasText: /^orchard.db$/ }).click();
  await is("the tables", async () => (await names()).filter((n) => !n.includes(".") && n !== "orchard_dev"), ["harvests", "trees", "heavy"].sort());
  await press("Home", "ArrowDown");
  await until("a table is marked", async () => { if ((await page.locator(".tree .sel .name").innerText()) === "trees") return true; await press("ArrowDown"); return false; });
  await press("ArrowRight");
  await until("its columns", async () => (await names()).join().includes("trees,id,kind"));
  await press("ArrowDown", "ArrowLeft", "ArrowLeft");
  await until("no columns", async () => !(await names()).join().includes("trees,id,kind"));
  await press("/");
  await type("harv");
  await is("what is looked for", names, ["orchard.db", "harvests"]);
  await press("Enter");
  await until("the table", async () => (await page.title()).startsWith("harvests · orchard.db"));
  did("the tree is searched, unfolded, and a server that doesn't answer explains itself");

  // One search: tables also of a database that nobody has opened, if it is on this computer. Production isn't even asked for its tables.
  await press("ControlOrMeta+k");
  await until("the tables of the other database", async () => (await page.locator(".actions").innerText()).includes("notes.db"));
  assert.ok(!(await page.locator(".actions").innerText()).includes("people"));
  await large("the search");
  await type("nts");
  await is("letters in the right order find it", () => page.locator(".actions [role=option] > span").first().innerText(), "notes");
  await press("Enter");
  await until("the other table", async () => (await page.title()).startsWith("notes · notes.db"));
  await press("ControlOrMeta+k");
  await type("light look");
  await press("Enter");
  const paper = () => page.evaluate(() => getComputedStyle(document.querySelector(".mid")).color);
  await is("the light look", paper, "rgb(22, 24, 29)");
  did("one search for tables and actions");

  // The menu holds every action that can be used, in groups.
  await page.locator(".top button").first().click();
  await page.locator(".menu .what", { hasText: "Question" }).hover();
  await page.locator(".menu .what", { hasText: "New Question" }).click();
  await is("a question", field, "");
  did("the menu in groups");

  // Taking a text apart. The database never relies on it, but the user does.
  const spans = (t, kind) => page.evaluate(([t, kind]) => window.rowcomb.statements(t, kind).map((s) => t.slice(s.from, s.to)), [t, kind]);
  for (const [kind, t, want] of [
    ["sqlite", "select ';' ; -- a; b\nselect 2 /* ; */ ;;", ["select ';'", "select 2 /* ; */"]],
    ["postgresql", "select $a$ ; $b$ ; $a$; select 'it''s;', E'\\';'; select \"a;b\" /* /* ; */ ; */ from x", ["select $a$ ; $b$ ; $a$", "select 'it''s;', E'\\';'", "select \"a;b\" /* /* ; */ ; */ from x"]],
    ["mysql", "select 'a\\';' # ; no\n; select `x;`, \"y;\"", ["select 'a\\';' # ; no\n", "select `x;`, \"y;\""]],
    // What only looks like a comment stays, or a statement would lose its condition.
    ["mysql", "update trees set kilos = 9--1 where id = 3; select 1", ["update trees set kilos = 9--1 where id = 3", "select 1"]],
    ["mysql", "delete from trees /*! where id = 3 */; delete from x /*!50000 where ';' = 1 */ -- all", ["delete from trees /*! where id = 3 */", "delete from x /*!50000 where ';' = 1 */ -- all"]],
    ["mysql", "/*!40101 set names utf8 */; -- no\nselect 1", ["/*!40101 set names utf8 */", "select 1"]],
    ["sqlite", "create trigger t after insert on x begin delete from y; update z set a = 1; end; select 1", ["create trigger t after insert on x begin delete from y; update z set a = 1; end; select 1"]],
    // Where it isn't certain, everything is one, and the database says that this is too much. It never runs a part of a trigger alone.
    ["sqlite", "select 0; create temp trigger if not exists t after insert on x begin update y set a = case when b then 1 else 2 end; delete from z; end;", ["select 0; create temp trigger if not exists t after insert on x begin update y set a = case when b then 1 else 2 end; delete from z; end;"]],
    ["mysql", "create definer = 'a'@'b' procedure p() begin declare exit handler for sqlexception begin rollback; end; delete from z; end", ["create definer = 'a'@'b' procedure p() begin declare exit handler for sqlexception begin rollback; end; delete from z; end"]],
    ["mysql", "delimiter //\ncreate table a (b int);\ndelete from z//", ["delimiter //\ncreate table a (b int);\ndelete from z//"]],
    ["mysql", "alter event e do begin delete from a; delete from b; end", ["alter event e do begin delete from a; delete from b; end"]],
    ["mysql", "alter table a add column event text; update a set event = 'x'", ["alter table a add column event text", "update a set event = 'x'"]],
    ["sqlite", "create table visits (id integer, event text); select 1", ["create table visits (id integer, event text)", "select 1"]],
    ["mysql", "begin not atomic delete from a; delete from b; end", ["begin not atomic delete from a; delete from b; end"]],
    ["mysql", "if 1 then delete from a; end if", ["if 1 then delete from a; end if"]],
    ["mysql", "x: loop delete from a; leave x; end loop", ["x: loop delete from a; leave x; end loop"]],
    ["mysql", "begin; delete from a; commit; select if(a, 1, 2), repeat('x', 3) from b", ["begin", "delete from a", "commit", "select if(a, 1, 2), repeat('x', 3) from b"]],
    ["postgresql", "create or replace rule r as on insert to a do also (delete from b; delete from c); select 1", ["create or replace rule r as on insert to a do also (delete from b; delete from c); select 1"]],
    ["postgresql", "create function f() returns int begin atomic select 1; select case when true then 1 end; end; select 2", ["create function f() returns int begin atomic select 1; select case when true then 1 end; end; select 2"]],
    ["postgresql", "create function f() returns int language sql as $$ select 1; $$; select 2", ["create function f() returns int language sql as $$ select 1; $$", "select 2"]],
    ["postgresql", "select 'create rule' as a; delete from b", ["select 'create rule' as a", "delete from b"]],
    ["mongodb", "db.a.find({k: /;x/, s: ';'}); // ;\ndb.b.find()", ["db.a.find({k: /;x/, s: ';'})", "db.b.find()"]],
    ["redis", "GET a\n\nHGETALL 'b c'\n", ["GET a", "HGETALL 'b c'"]],
    ["sqlite", " -- only a comment\n", []],
  ]) assert.deepEqual(await spans(t, kind), want, `${kind}: ${t}`);
  // Every letter is in exactly one part, or the colours would show another text than the one that runs.
  for (const kind of ["sqlite", "postgresql", "mysql", "mongodb", "redis"]) for (const t of ["select 'x", "/* a", "\"", "`", "$$", "a.b 1.5e3 \u{1f34e} \u00c4pfel; \\", "db.x.find({a: /b", "#\n--\n//"])
    assert.equal(await page.evaluate(([t, kind]) => window.rowcomb.parts(t, kind).map((p) => t.slice(p.from, p.to)).join("|x|").replaceAll("|x|", ""), [t, kind]), t);

  // Several statements in one field: the one with the cursor runs, or what is selected.
  await page.locator("[role=tab]", { hasText: "harvests" }).click();
  await press("Control+Alt+q");
  await see("Asks orchard.db");
  await large("a question");
  await type("-- all tre");
  assert.equal(await page.locator(".offer").count(), 0, "nothing is offered in a comment");
  await press("Enter");
  await type("select kind from trees where id = 1;\n\nselect count(*) from harvests;");
  await press("Control+Enter");
  await is("the last statement", answer, [["2"]]);
  await press("ArrowUp", "ArrowUp");
  await is("which one is meant", () => page.locator(".paint .meant").allInnerTexts().then((x) => x.map((l) => l.replace("\u200b", ""))), ["select kind from trees where id = 1;"]);
  await press("Control+Enter");
  await is("the first statement", answer, [["Apple"]]);
  assert.equal((await page.locator(".paint").innerText()).replaceAll("\u200b", ""), await field(), "the colours show another text");
  // To the beginning of the line. On a Mac, Home only scrolls in some browsers.
  await press(process.platform === "darwin" ? "Meta+ArrowLeft" : "Home");
  for (let i = 0; i < 22; i++) await press("Shift+ArrowRight");
  await see("Run what is selected");
  await press("Control+Enter");
  await is("only what is selected", answer, [["Apple"], ["Pear"], ["Apple"]]);
  did("one of several statements");

  // A change shows exactly what will run.
  await press("End");
  await press("ControlOrMeta+a");
  await type("select 1;\ndelete from trees where id = 2;");
  await press("ArrowLeft", "Control+Shift+Enter");
  await see("Change 1 row in orchard.db?");
  assert.equal(await page.locator(".dialog .words").innerText(), "delete from trees where id = 2");
  await press("Escape");
  assert.equal(sql("orchard.db", "select count(*) from trees"), "3");
  did("a change shows its statement");

  // What was asked is there again, also after a reload, and under a name.
  await press("ControlOrMeta+a");
  await type("select kind, count(*) as n from trees group by kind order by 1");
  await press("Control+Enter");
  await is("an answer", answer, [["Apple", "2"], ["Pear", "1"]]);
  assert.deepEqual(await page.locator(".lines .row").first().locator(".cell").evaluateAll((all) => all.map((c) => c.classList.contains("num"))), [false, true], "a number that was worked out stands as one");
  assert.ok((await page.locator(".bar.answer").boundingBox()).height < 40, "the answer's bar has one line");
  await page.locator(".bar button", { hasText: "Keep…" }).click();
  await type("Trees by kind");
  await press("Enter");
  await is("its name on the tab", async () => (await tabs()).includes("Trees by kind"), true);
  await page.locator("[role=tab].on [aria-label^=Close]").click();
  await is("closed", async () => (await tabs()).includes("Trees by kind"), false);
  await sleep(600);
  await page.reload();
  await is("the light look again", paper, "rgb(22, 24, 29)");
  await until("the tabs again", async () => (await tabs()).includes("harvests"));
  await press("ControlOrMeta+k");
  await type("trees by");
  await press("Enter");
  await is("the kept question", field, "select kind, count(*) as n from trees group by kind order by 1");
  assert.equal(await page.locator(".mid .grid").count(), 0, "it doesn't run by itself");
  await press("Control+Alt+e");
  await is("the earlier questions", async () => (await page.locator(".actions [role=option] > span").allInnerTexts()).slice(0, 2), ["Trees by kind", "select kind from trees"]);
  await until("a time that makes sense", async () => /^\d\d:\d\d$/.test(await page.locator(".actions [role=option] small").nth(1).innerText()));
  await press("ArrowDown", "Enter");
  await is("an earlier one in a tab of its own", field, "select kind from trees");
  assert.deepEqual(faults, []);
  did("questions are kept");
}

let browser;
try {
  browser = await engine.launch();
  const done = await Promise.allSettled([600, 1440].map((w) => use(browser, w)));
  const failed = done.filter((d) => d.status === "rejected");
  for (const f of failed) console.error(f.reason);
  if (failed.length) process.exitCode = 1;
  else console.log("The page can be searched and asked, 600 and 1440 pixels wide");
} finally {
  await browser?.close();
  for (const s of servers) s.kill();
  rmSync(dir, { recursive: true, force: true });
}
