// Files on the page: what is saved from a table is brought in again, into one that is there and into a new one. All of it, or nothing.
// Usage: node test/bring.mjs <rowcomb>. It needs `sqlite3`, and no Docker.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
const engine = (await import("playwright-core")).default[process.env.BROWSER ?? "chromium"];
const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb");
const dir = mkdtempSync(join(tmpdir(), "rowcomb-bring-")), sleep = (ms) => new Promise((r) => setTimeout(r, ms)), servers = [];

async function use(browser, width) {
  const at = join(dir, String(width), "orchard"), home = join(dir, String(width), "home"), env = { ...process.env, ROWCOMB_HOME: home };
  const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
  mkdirSync(join(at, ".git"), { recursive: true });
  const sql = (text) => execFileSync("sqlite3", ["-cmd", ".timeout 5000", join(at, "orchard.db"), text], { encoding: "utf8" }).trim();
  sql(`create table trees (id integer primary key, kind text, note text, twice integer generated always as (id * 2) stored); insert into trees (id, kind, note) values (1, 'Apple', null), (2, 'Pear', ''), (3, 'a, "b"', 'two' || char(10) || 'lines');
    create table live (id int)`);
  const file = (name, text) => { const p = join(dir, String(width), name); writeFileSync(p, text); return p; };
  servers.push(spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" }));
  const page = await (await browser.newContext({ viewport: { width, height: 800 }, acceptDownloads: true })).newPage(), faults = [];
  page.setDefaultTimeout(15_000);
  page.on("pageerror", (e) => faults.push(String(e)));
  page.on("console", (m) => { if (m.type() === "error" && !m.text().includes("400")) faults.push(m.text()); });
  const text = () => page.evaluate(() => document.body.innerText);
  const until = async (what, f) => {
    for (const start = Date.now(); ; await sleep(25)) {
      let r = false;
      try { r = await f(); } catch { /* Not yet. */ }
      if (r) return r;
      if (Date.now() - start > 20_000) throw new Error(`${width}: never came: ${what}\n${(await text()).replace(/\s*\n\s*/g, " | ").slice(-900)}`);
    }
  };
  const see = (what) => until(what, async () => (await text()).includes(what)), dialog = page.locator(".dialog");
  /** Where there is little room, the list closes by itself once something was chosen. So it counts only if it is still there a moment later. */
  const left = () => until("the list at the left", async () => { if (!(await page.locator(".tool").count())) await page.locator(".strip [aria-label=databases]").click(); await sleep(150); return page.locator(".tool").count(); });
  const line = (name) => page.locator("[role=treeitem] .name", { hasText: new RegExp(`^${name.replace(".", "\\.")}$`) }).first();
  const choose = (what) => page.locator(".menu .what", { hasText: what }).first().click();
  const pick = async (open, path) => { const [c] = await Promise.all([page.waitForEvent("filechooser"), open()]); await c.setFiles(path); };
  const button = (name) => dialog.getByRole("button", { name });
  const gone = () => until("the dialog is gone", async () => !(await dialog.count()));
  const count = (t) => sql(`select count(*) from ${t}`);

  await page.goto((await until("the server answers", () => run("page", "--link"))).url);
  await see("Found in this project");
  await line("orchard.db").click(); await line("trees").click();
  await until("its rows", () => page.locator(".lines [data-r='2']").count());

  // Saved as CSV, and brought in again as another table. The column that the database works out goes along as a plain one.
  const [saved] = await Promise.all([page.waitForEvent("download"), page.locator("[aria-label='Save the rows']").click().then(() => choose("Save as CSV"))]);
  const csv = readFileSync(await saved.path(), "utf8");
  assert.equal(csv, 'id,kind,note,twice\r\n1,Apple,,2\r\n2,Pear,"",4\r\n3,"a, ""b""","two\nlines",6\r\n');
  await left(); await line("orchard.db").click({ button: "right" });
  await pick(() => choose("Make a table of a file…"), file("More trees.csv", csv));
  await see("3 rows, CSV."); await see("The table is made with this");
  assert.equal(await dialog.evaluate((d) => { const b = d.getBoundingClientRect(); return [...d.querySelectorAll("button, textarea, p")].filter((e) => e.getBoundingClientRect().right > b.right).length; }), 0, "nothing sticks out");
  assert.equal(await dialog.locator("textarea").inputValue(), 'create table more_trees (\n  "id" integer primary key,\n  "kind" text not null,\n  "note" text,\n  "twice" integer not null\n)');
  assert.deepEqual(await dialog.locator("tbody tr").nth(1).locator("td").allInnerTexts(), ["2", "Pear", "empty", "4"]);
  await dialog.locator("textarea").fill((await dialog.locator("textarea").inputValue()).replace("more_trees", "saplings"));
  await button("Bring in 3 rows").click(); await gone();
  await see("3 rows are in saplings now");
  await until("the new table", async () => (await page.locator("[role=tab].on").innerText()).includes("saplings") && (await page.locator(".lines [data-r='2']").count()));
  assert.equal(sql("select group_concat(id || quote(kind) || quote(note), ' ') from saplings"), sql("select group_concat(id || quote(kind) || quote(note), ' ') from trees"));

  // Into a table that is there. What it doesn't have is left out by a click.
  await left(); await line("trees").click({ button: "right" });
  await pick(() => choose("Bring in a file…"), file("new.json", '[{"id": 10, "KIND": "Fig", "colour": "blue"}, {"id": 11, "KIND": "Plum", "note": null}]'));
  await see("trees has no column colour");
  assert.ok(await button("Bring in 2 rows").isDisabled());
  await dialog.getByLabel("Bring in colour").uncheck();
  await until("it fits", async () => !(await button("Bring in 2 rows").isDisabled()));
  await see("→ kind");
  await page.keyboard.press("Enter"); await gone();
  assert.equal(sql("select group_concat(id || kind) from trees where id >= 10"), "10Fig,11Plum");
  // One row doesn't fit, and then none is there.
  await left(); await line("trees").click({ button: "right" });
  await pick(() => choose("Bring in a file…"), file("bad.csv", "id,kind\n20,Quince\n21,Cherry\n10,Twice\n"));
  await button("Bring in 3 rows").click();
  await see("Row 3 doesn't fit, so nothing was written");
  assert.equal(count("trees"), "5");
  await button("Cancel").click(); await gone();

  // Dropped on the table, and large enough to come in several parts.
  let large = "id,kind,note\n"; for (let i = 100; i < 60_100; i++) large += `${i},Apple ${i},"some words, for the size"\n`;
  if (width < 760) await until("the table", async () => { await line("trees").click().catch(() => {}); return page.locator(".lines").count(); }); else await line("trees").click();
  const data = await page.evaluateHandle((t) => { const d = new DataTransfer(); d.items.add(new File([t], "large.csv", { type: "text/csv" })); return d; }, large);
  await page.dispatchEvent(".grid", "drop", { dataTransfer: data });
  await see("60,000 rows"); await button("Bring in 60,000 rows").click(); await gone();
  assert.equal(count("trees"), "60005");
  // And out again, in the order and with the columns that are on the screen.
  await until("its rows", () => page.locator(".lines [data-r='2']").count());
  const [all] = await Promise.all([page.waitForEvent("download"), page.locator("[aria-label='Save the rows']").click().then(() => choose("Save as JSON"))]);
  const json = JSON.parse(readFileSync(await all.path(), "utf8"));
  assert.deepEqual([json.length, json[0], json.at(-1)], [60_005, { id: 1, kind: "Apple", note: null, twice: 2 }, { id: 60_099, kind: "Apple 60099", note: "some words, for the size", twice: 120_198 }]);

  // Whatever was sent is gone, also what was only looked at.
  await until("no file is left", () => { try { return !readdirSync(join(home, "state", "incoming")).length; } catch { return false; } });
  assert.deepEqual(faults, []);
  console.log(`  ${width}: files go out, and come back`);
}
let browser;
try {
  browser = await engine.launch();
  const done = await Promise.allSettled([600, 1440].map((w) => use(browser, w))), failed = done.filter((d) => d.status === "rejected");
  for (const f of failed) console.error(f.reason);
  if (failed.length) process.exitCode = 1; else console.log("Files can be saved and brought in, 600 and 1440 pixels wide");
} finally { await browser?.close(); for (const s of servers) s.kill(); rmSync(dir, { recursive: true, force: true }); }
