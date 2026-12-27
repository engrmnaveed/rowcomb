// Makes the pictures of the README from the real page, with the made-up orchard.
// Usage: node pictures.mjs <rowcomb> [folder]. It needs `sqlite3`.
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";
const { chromium } = await import("playwright-core");

const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb"), to = resolve(process.argv[3] ?? "../docs/images");
const dir = mkdtempSync(join(tmpdir(), "rowcomb-pictures-")), at = join(dir, "orchard"), env = { ...process.env, ROWCOMB_HOME: join(dir, "home") };
const sql = (text) => execFileSync("sqlite3", [join(at, "orchard_dev.db"), text]);
const run = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let browser, server;
try {
  mkdirSync(join(at, ".git"), { recursive: true });
  writeFileSync(join(at, ".env"), "LIVE_URL=postgres://ann@db.orchard.example/orchard\n");
  sql(`create table trees (id integer primary key, kind text, field text, height real, planted date);
    with recursive n(i) as (select 1 union all select i + 1 from n where i < 240) insert into trees select i, case i % 5 when 0 then 'Apple' when 1 then 'Pear' when 2 then 'Plum' when 3 then 'Cherry' else 'Quince' end, case i % 3 when 0 then 'North' when 1 then 'River' else 'South' end, 1.5 + (i * 7 % 45) / 10.0, date('2010-02-01', '+' || (i * 13) || ' days') from n;
    create table pickers (id integer primary key, name text, phone text); insert into pickers values (1, 'Ann', '555-0101'), (2, 'Bo', '555-0102'), (3, 'Cem', null);
    create table harvests (id integer primary key, tree integer references trees, day date, kilos real, picker text);
    with recursive n(i) as (select 1 union all select i + 1 from n where i < 12480) insert into harvests select i, 1 + i * 37 % 240, date('2026-12-26', '-' || ((12480 - i) / 8) || ' days'), 1.5 + (i * 23 % 97) / 10.0, case i % 3 when 0 then 'Ann' when 1 then 'Bo' else 'Cem' end from n`);
  run("label", "orchard", "production");
  run("checkpoint", "orchard_dev.db");
  sql("update harvests set kilos = 9.0 where id = 12471; update harvests set kilos = 0 where id in (12474, 12478); delete from harvests where id in (12470, 12476); insert into harvests (tree, day, kilos, picker) values (2, '2026-12-27', 5.4, 'Ann'), (3, '2026-12-27', 6.1, 'Ann'), (4, '2026-12-27', 6.8, 'Ann'), (5, '2026-12-27', 7.5, 'Bo'), (6, '2026-12-27', 8.2, 'Bo'), (7, '2026-12-27', 8.9, 'Bo'); alter table trees add column sold date");
  server = spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" });
  browser = await chromium.launch();
  let link;
  for (let i = 0; !link && i < 200; i++) { try { link = run("page", "--link").url; } catch { await sleep(50); } }
  const page = await (await browser.newContext({ viewport: { width: 1280, height: 560 }, deviceScaleFactor: 2, colorScheme: "dark" })).newPage();
  await page.goto(link);
  await page.locator(".tree .name", { hasText: /^orchard_dev.db$/ }).click();
  await page.locator(".tree .name", { hasText: /^harvests$/ }).click();
  await page.locator(".lines [data-r='0']").waitFor();

  // The table: a filter, columns as somebody likes them, and the menu on a value.
  await page.locator(".where input").first().fill("kilos > 9 and picker = 'Ann'");
  await page.keyboard.press("Enter");
  await page.locator(".table-bar", { hasText: /\d rows/ }).waitFor();
  const cell = page.locator(".lines [data-r='3'] [data-c='1']");
  await cell.click({ button: "right" });
  await page.locator(".menu .what", { hasText: "Greater or smaller" }).hover();
  await sleep(300);
  await page.screenshot({ path: join(to, "table.png") });
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");

  // What changed, with three rows ticked.
  await page.locator("[aria-label='Clear the filter']").click();
  await page.keyboard.press("Control+d");
  await page.locator(".half .row.flow").first().waitFor();
  await page.setViewportSize({ width: 1280, height: 510 });
  await page.locator(".half").first().locator(".row.flow:not(.headline) input").nth(1).click();
  await page.locator(".half").first().locator(".row.flow:not(.headline) input").nth(2).click();
  await page.mouse.move(640, 5);
  await sleep(300);
  await page.screenshot({ path: join(to, "page.png") });
} finally {
  await browser?.close();
  server?.kill();
  rmSync(dir, { recursive: true, force: true });
}
