// Documents on the page, with the keyboard alone: fields in place of columns, what changed in them, and changing them by hand.
// Usage: node test/documents.mjs <rowcomb>. It needs Docker, and starts a MongoDB of its own.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
// Another one with BROWSER=firefox or BROWSER=webkit, which is the engine of Safari.
const engine = (await import("playwright-core")).default[process.env.BROWSER ?? "chromium"];

const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb");
const box = `rowcomb-test-documents-${process.pid}`, dir = mkdtempSync(join(tmpdir(), "rowcomb-documents-"));
const docker = (...a) => execFileSync("docker", a, { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
const mongo = (script) => docker("exec", box, "mongosh", "--quiet", "--norc", "orchard_dev", "--eval", script);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(what, f, shown) {
  for (const start = Date.now(); ; await sleep(25)) {
    let r = false;
    try { r = await f(); } catch { /* Not yet. */ }
    if (r) return r;
    if (Date.now() - start > 15_000) throw new Error(`Never came: ${what}\n${shown ? String(await shown()).replace(/\s*\n\s*/g, " | ").slice(-900) : ""}`);
  }
}

let browser, server;
try {
  docker("run", "-d", "--rm", "--name", box, "--memory", "1g", "--tmpfs", "/data/db", "-p", "127.0.0.1::27017", "mongo:8.0", "mongod", "--bind_ip_all", "--wiredTigerCacheSizeGB", "0.25");
  const port = docker("port", box, "27017").split("\n")[0].split(":").pop();
  // Fields that only later documents have, so that the columns grow while somebody scrolls.
  await until("MongoDB answers", () => mongo("db.trees.insertMany([...Array(3000).keys()].map((i) => ({_id: i + 1, kind: ['Apple', 'Pear', 'Quince'][i % 3], size: {height: i / 10}, ...(i > 1500 ? {late: 'yes ' + i} : {})}))).acknowledged") === "true");
  const at = join(dir, "orchard"), env = { ...process.env, ROWCOMB_HOME: join(dir, "home") };
  mkdirSync(join(at, ".git"), { recursive: true });
  writeFileSync(join(at, ".env"), `MONGODB_URI=mongodb://localhost:${port}/orchard_dev\n`);
  const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
  run("checkpoint", "orchard_dev");
  server = spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" });
  const link = await until("the server answers", () => run("page", "--link").url);

  browser = await engine.launch();
  const page = await (await browser.newContext({ viewport: { width: 1300, height: 800 } })).newPage(), faults = [];
  page.on("pageerror", (e) => faults.push(String(e)));
  page.on("console", (m) => { if (m.type() === "error" && !m.text().includes("400")) faults.push(m.text()); });
  const press = async (...keys) => { for (const k of keys) await page.keyboard.press(k); };
  const text = () => page.evaluate(() => document.body.innerText);
  const see = (what) => until(what, async () => (await text()).includes(what), text);
  const columns = () => page.evaluate(() => [...document.querySelectorAll(".mid [role=columnheader]")].map((e) => (e.querySelector(".name") ?? e).textContent));
  const cells = () => page.evaluate(() => [...document.querySelectorAll(".row.cur .cell")].map((e) => e.textContent));

  await page.goto(link);
  await see("Found in this project");
  await press("Enter");
  await see("trees");
  await press("ArrowDown", "Enter");
  await until("the first document", async () => (await cells())[0] === "1", text);
  assert.deepEqual(await columns(), ["_id", "kind", "size"]);
  assert.deepEqual(await cells(), ["1", "Apple", '{"height":0}']);
  // A field that shows up later becomes a column, and the documents before it keep their values in the right places.
  await press("Control+End");
  await until("the last document", async () => (await cells())[0] === "3000", text);
  assert.deepEqual((await columns()).slice(0, 4), ["_id", "kind", "size", "late"]);
  // The marked row is always drawn, but not at the very moment of the key.
  const marked = () => until("the marked document in view", () => page.evaluate(() => {
    const r = document.querySelector(".row.cur"), g = document.querySelector(".grid");
    if (!r) return false;
    const a = r.getBoundingClientRect(), b = g.getBoundingClientRect();
    return a.top >= b.top && a.bottom <= b.bottom && [...r.querySelectorAll(".cell")].map((e) => e.textContent);
  }), text);
  for (let i = 0; i < 200 && Number((await marked())[0]) > 1400; i++) { await press("PageUp"); await sleep(15); }
  const early = await marked();
  assert.ok(Number(early[0]) <= 1400 && early[3] === "no field", early.join(" | "));
  assert.equal(early[1], ["Apple", "Pear", "Quince"][(Number(early[0]) - 1) % 3]);
  console.log("  fields become columns, also while scrolling");

  // Somebody else changes something inside of a document.
  await press("Control+Home");
  await until("the first document again", async () => (await cells())[0] === "1", text);
  mongo("db.trees.updateOne({_id: 2}, {$set: {'size.height': 99, note: 'cut'}}); db.trees.deleteOne({_id: 3})");
  await see("~1 changed −1 gone");
  await press("F7", "Enter");
  await see('"height": 99');
  await see("was");
  await press("Escape", "Control+d");
  await see("~1 changed");
  await until("both values", async () => (await text()).includes('{"height":0.1}') && (await text()).includes('{"height":99}'), text);
  // Back to how it was, one document only.
  await press("Control+Alt+z");
  await see("Roll back this row of trees in orchard_dev to");
  await sleep(300);
  await press("Enter");
  await until("the document is back", () => mongo("JSON.stringify(db.trees.findOne({_id: 2}))") === '{"_id":2,"kind":"Pear","size":{"height":0.1}}');
  console.log("  a change inside of a document is seen, and rolled back alone");

  // By hand: a field that is there, one that isn't yet, and one that goes.
  await press("Alt+1", "Home", "ArrowDown", "Enter", "Control+Home");
  await until("the table", async () => (await cells())[0] === "1", text);
  await press("Home", "ArrowRight", "F2", "ControlOrMeta+a");
  await page.keyboard.type("Medlar");
  await press("Enter", "Home", "ArrowRight", "ArrowRight", "ArrowRight", "F2");
  await page.keyboard.type("[1, 2.5]");
  await press("Enter", "Control+s");
  await see("Write 1 changed row");
  await see("no field");
  await sleep(300);
  await press("Enter");
  await until("it is written", () => mongo("JSON.stringify(db.trees.findOne({_id: 1}))") === '{"_id":1,"kind":"Medlar","size":{"height":0},"late":[1,2.5]}', text);
  await see("Written");
  await press("Control+Alt+Backspace");
  await see("Take back your last change");
  await sleep(300);
  await press("Enter");
  await until("it is taken back", () => mongo("JSON.stringify(db.trees.findOne({_id: 1}))") === '{"_id":1,"kind":"Apple","size":{"height":0}}', text);
  console.log("  a document is changed by hand, and that is taken back");

  // A question in MongoDB's own language, and one that wants to write.
  await press("Control+Alt+q");
  await page.keyboard.type("db.");
  await see("collection");
  await page.keyboard.type("trees.aggregate([{$group: {_id: '$kind', n: {$sum: 1}}}, {$sort: {_id: 1}}])");
  await press("Control+Enter");
  await see("Quince");
  await press("ControlOrMeta+a");
  await page.keyboard.type("db.trees.aggregate([{$out: 'stolen'}])");
  await press("Control+Enter");
  await see("Only questions that read");
  assert.equal(mongo("db.getCollectionNames().join()"), "trees");
  assert.deepEqual(faults, []);
  console.log("The page works with documents");
} finally {
  await browser?.close();
  server?.kill();
  try { docker("rm", "-f", box); } catch { /* It never started. */ }
  rmSync(dir, { recursive: true, force: true });
}
