// What the page writes for the user, asked of the databases themselves: for each value of a table with odd contents, the condition that the
// menu writes has to find exactly that value, and the statement that is copied has to make the same row again.
// Usage: node test/languages.mjs <rowcomb>. It needs Docker, `sqlite3` and what scripts/duckdb.sh has fetched, and starts servers of its own.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { duck, withDuckdb } from "./boxes.mjs";

const rowcomb = resolve(process.argv[2] ?? "../target/release/rowcomb"), dir = mkdtempSync(join(tmpdir(), "rowcomb-languages-"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms)), boxes = [], servers = [];
await build({ stdin: { contents: 'export { languages } from "./src/lang"; export { written } from "./src/select"; export { state } from "./src/state";', resolveDir: resolve(import.meta.dirname, "..") }, bundle: true, format: "esm", outfile: join(dir, "page.mjs"), jsx: "automatic", jsxImportSource: "preact", logLevel: "error" });
// The little of a browser that the page asks for when it begins.
Object.assign(globalThis, { location: { hash: "", pathname: "/" }, history: { replaceState() {} }, sessionStorage: { getItem: () => null, setItem() {} }, document: { documentElement: { dataset: {} } }, addEventListener() {}, innerWidth: 1200 });
const { languages, written, state } = await import(pathToFileURL(join(dir, "page.mjs")));

/** Also when somebody stops this test, so that no server stays behind. */
let tidied = false;
function tidy() {
  if (tidied) return;
  tidied = true;
  for (const s of servers) s.kill();
  for (const b of boxes) try { docker("rm", "-f", b); } catch { /* It is gone already. */ }
  rmSync(dir, { recursive: true, force: true });
}
for (const s of ["SIGINT", "SIGTERM"]) process.on(s, () => { tidy(); process.exit(1); });
const docker = (...a) => execFileSync("docker", a, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
const into = (box, command, input) => execFileSync("docker", ["exec", "-i", box, ...command], { encoding: "utf8", input, stdio: ["pipe", "pipe", "pipe"] }).trim();
async function server(name, image, port, more, ready) {
  const box = `rowcomb-test-languages-${name}-${process.pid}`;
  boxes.push(box);
  docker("run", "-d", "--rm", "--name", box, "--memory", "1g", "-p", `127.0.0.1::${port}`, ...more[0], image, ...more[1]);
  const at = docker("port", box, String(port)).split("\n")[0].split(":").pop();
  for (const start = Date.now(); ; await sleep(250)) {
    try { ready(box); return [box, at]; } catch (e) { if (Date.now() - start > 90_000) throw new Error(`${name} never answered: ${e.stderr ?? e}`); }
  }
}

async function check(name, kind, address, { setup, run, reserved }) {
  const at = join(dir, name), env = { ...process.env, ROWCOMB_HOME: join(dir, `${name}-home`) };
  mkdirSync(join(at, ".git"), { recursive: true });
  writeFileSync(join(at, ".env"), `DATABASE_URL=${address(at)}\n`);
  setup(at);
  const cli = (...a) => JSON.parse(execFileSync(rowcomb, a, { cwd: at, env, encoding: "utf8" }));
  const database = cli("list").databases[0].name, l = languages[kind];
  // As the page asks, so that not every question starts a program.
  servers.push(spawn(rowcomb, ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" }));
  let link;
  for (const start = Date.now(); !link; await sleep(50)) { try { link = cli("page", "--link").url; } catch (e) { if (Date.now() - start > 15_000) throw e; } }
  const opened = await fetch(link, { redirect: "manual" }), cookie = opened.headers.get("set-cookie").split(";")[0], secret = opened.headers.get("location").split("#")[1], origin = new URL(link).origin;
  const rows = async (table, where) => {
    const r = await fetch(`${origin}/api/rows`, { method: "POST", headers: { "Content-Type": "application/json", "X-Rowcomb": secret, Cookie: cookie, Origin: origin }, body: JSON.stringify({ database, table, limit: 1000, filter: where }) });
    const said = await r.json();
    if (!r.ok) throw new Error(said.why);
    return said;
  };
  // Some values are the same to a database although they look different.
  const same = (a, b) => a === b || (a != null && b != null && ((kind === "sqlite" && a !== "" && b !== "" && Number(a) === Number(b)) || (kind === "mysql" && a.trimEnd() === b.trimEnd())));
  const tables = cli("structure", database).tables;

  const odd = await rows(kind === "redis" ? "keys" : "odd"), faults = [];
  let n = 0;
  const one = [];
  for (const [i, column] of odd.columns.entries()) {
    if (kind === "redis" && column !== "key") continue;
    const seen = new Set();
    for (const row of odd.rows) {
      if (seen.has(row[i] ?? null)) continue;
      seen.add(row[i] ?? null);
      const v = row[i] ?? null, key = (r) => JSON.stringify(r[0]), k = odd.kinds[i] ?? "";
      const is = l.is(column, v, k), not = l.isNot(column, v, k);
      if (!is) { assert.ok(kind === "redis" ? v.startsWith("\\x") : /[.$]/.test(column), `${name}: nothing is written for ${column} ${v}`); continue; }
      n++;
      one.push(async () => { try {
        const found = await rows(odd.table, is), at = found.columns.indexOf(column);
        if (!found.rows.some((r) => key(r) === key(row))) faults.push(`${is}   doesn't find ${column} = ${v}`);
        const others = found.rows.filter((r) => !same(at < 0 ? null : r[at] ?? null, v));
        if (others.length) faults.push(`${is}   also finds ${others.map((r) => r[at])}`);
        if (not && (await rows(odd.table, not)).rows.length + found.rows.length !== odd.rows.length) faults.push(`${not}   isn't the opposite`);
        // Together with a filter that ends in odd ways.
        for (const before of kind === "mongodb" ? ["{_id: {$exists: true}}; // all", "_id: {$gte: 0}"] : kind === "redis" ? [] : ["id > 0 -- all of them", "id < 0 or id > 0;", "id > 0 /* a */ ; -- b", ...(kind === "mysql" ? ["id > 0--0", "id > 0 /*!50000 or id < 0 */"] : [])]) {
          const both = l.and(before, is);
          if ((await rows(odd.table, both)).rows.length !== found.rows.length) faults.push(`${both}   finds something else`);
        }
      } catch (e) { faults.push(`${is}   ${e.message.slice(0, 200)}`); } });
    }
  }
  // Four at a time. More would only wait for each other.
  await Promise.all([0, 1, 2, 3].map(async () => { for (let f = one.pop(); f; f = one.pop()) await f(); }));
  assert.deepEqual(faults, [], `${name}: conditions`);
  if (run) {
    // Copied as statements, into an empty table of the same shape.
    Object.assign(state, { start: { databases: [{ name: database, kind }] }, tables: { [database]: tables } });
    const text = written("sql", odd.columns, odd.kinds, odd.rows, { db: database, table: "odd" }).replaceAll("insert into odd ", "insert into again ");
    run(text);
    const again = (await rows("again")).rows;
    odd.rows.forEach((r, i) => assert.deepEqual(again[i], r, `${name}: a copied row is another one`));
    // Words that the server keeps for itself.
    const words = reserved();
    assert.ok(words.length > 20, `${name} names only ${words}`);
    const quote = (w) => (kind === "mysql" ? `\`${w}\`` : `"${w}"`);
    run(`create table words (id int primary key, ${words.map((w) => `${quote(w)} int`).join(", ")}); insert into words (id) values (1);`);
    const wrong = [], plain = words.filter((w) => l.name(w) === w);
    await Promise.all([0, 1, 2, 3].map(async () => { for (let w = plain.pop(); w; w = plain.pop()) if ((await rows("words", kind === "clickhouse" ? `${w} = 0` : `${w} is null`).catch(() => null))?.rows.length !== 1) wrong.push(w); }));
    assert.deepEqual(wrong, [], `${name}: words that need quotes`);
  }
  console.log(`  ${name}: ${n} values are found by what is written for them${run ? ", and copied exactly" : ""}`);
}

const TEXTS = ["", " ", "Apple", "It's", 'a "b"', "back\\slash", "\\x41", "\\t5", "5", "05", "1e3", "null", "NULL", "true", "a--b", "/* c */", "; d", "%_", "two\nlines", "Äpfel 🍎", "$1", "{x}", "?"];
const one = (v) => `'${v.replace(/'/g, "''")}'`;
try {
  const every = [
    async () => {
      const [box, port] = await server("postgres", "postgres:17-alpine", 5432, [["-e", "POSTGRES_HOST_AUTH_METHOD=trust", "-e", "POSTGRES_DB=orchard_dev"], ["-c", "fsync=off"]], (b) => into(b, ["psql", "-h", "127.0.0.1", "-U", "postgres", "-d", "orchard_dev", "-c", "select 1"]));
      const psql = (sql) => into(box, ["psql", "-h", "127.0.0.1", "-U", "postgres", "-d", "orchard_dev", "-qAtX", "-v", "ON_ERROR_STOP=1"], sql);
      const shape = `(id int primary key, t text, r real, d double precision, n numeric, b bool, raw bytea, j json, jb jsonb, code char(5), day date, at timestamptz, list text[], ip inet, span interval, dots point, u uuid, big bigint, "Odd ""Name" text, twice int generated always as (id * 2) stored)`;
      await check("PostgreSQL", "postgresql", () => `postgres://postgres@localhost:${port}/orchard_dev`, {
        setup: () => psql(`create table odd ${shape}; create table again ${shape};
          insert into odd (id, t) values ${TEXTS.map((t, i) => `(${i + 1}, ${one(t)})`).join(", ")};
          insert into odd (id, r, d, n, b, raw, j, jb, code, day, at, list, ip, span, dots, u, big, "Odd ""Name") values
            (101, 0.1, 0.1, 0.10, true, '\\x00ff5c27', '{"a": [1, "it''s"]}', '{"a": [1, "it''s"]}', 'ab', '2026-10-01', '2026-10-01 08:00:00.123456+02', '{a,"b c",null}', '10.0.0.1', '1 day 02:03:04', '(1,2.5)', 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', 9007199254740993, 'x'),
            (102, 1e20, 1e300, 12345678901234567890.123, false, '', '[]', '"5"', '', '0044-03-15 BC', '1999-12-31', '{}', '10.0.0.0/8', '-1 mon', '(0,0)', null, -5, ''),
            (103, 'NaN', 'Infinity', 'NaN', null, null, 'null', 'null', null, 'infinity', '-infinity', null, '::1', '0', null, null, 0, null)`),
        run: psql, reserved: () => psql("select word from pg_get_keywords() where catcode <> 'U'").split("\n"),
      });
      docker("rm", "-f", box);
    },
    ...[["MySQL", "mysql:8.4", "mysql"], ["MariaDB", "mariadb:11.4", "mariadb"]].map(([name, image, client]) => async () => {
      const [box, port] = await server(client, image, 3306, [["-e", "MYSQL_ROOT_PASSWORD=s3cret", "-e", "MYSQL_DATABASE=orchard", "--tmpfs", "/var/lib/mysql"], []], (b) => into(b, [client, "-h", "127.0.0.1", "-uroot", "-ps3cret", "orchard", "-e", "select 1"]));
      const ask = (sql) => into(box, [client, "-h", "127.0.0.1", "-uroot", "-ps3cret", "--default-character-set=utf8mb4", "-N", "-B", "orchard"], sql);
      const shape = "(id int primary key, t varchar(40) character set utf8mb4 collate utf8mb4_bin, f float, d double, n decimal(30,3), yes tinyint(1), raw varbinary(9), blobs blob, bits bit(8), j json, day date, at datetime(6), y year, e enum('int','b c'), some set('a','b'), big bigint unsigned, `Odd ``Name` text, twice int generated always as (id * 2) stored)";
      const text = (v) => one(v.replace(/\\/g, "\\\\"));
      await check(name, "mysql", () => `mysql://root:s3cret@127.0.0.1:${port}/orchard`, {
        setup: () => ask(`create table odd ${shape}; create table again ${shape};
          insert into odd (id, t) values ${TEXTS.map((t, i) => `(${i + 1}, ${text(t)})`).join(", ")};
          insert into odd (id, f, d, n, yes, raw, blobs, bits, j, day, at, y, e, some, big, \`Odd \`\`Name\`) values
            (101, 0.1, 0.1, 0.1, 1, x'00ff5c27', x'00', 5, '{"a": [1, "it''s"]}', '2026-10-01', '2026-10-01 08:00:00.123456', 2026, 'int', 'a,b', 18446744073709551615, 'x'),
            (102, 1e20, 1e300, 12345678901234567890.123, 0, '', '', 0, '[]', '1000-01-01', '1999-12-31', 1901, 'b c', '', 5, '')`),
        run: ask, reserved: () => ask(`select lower(word) from information_schema.keywords ${client === "mysql" ? "where reserved = 1" : ""}`).split("\n").filter((w) => /^[a-z_][a-z0-9_]*$/.test(w) && w !== "id"),
      });
      docker("rm", "-f", box);
    }),
    async () => {
      await check("SQLite", "sqlite", () => "sqlite:///odd.db", {
        setup: (at) => execFileSync("sqlite3", [join(at, "odd.db")], { input: `create table odd (id integer primary key, t text, n numeric, i integer, r real, none, raw blob, "Odd ""Name" text, twice integer generated always as (id * 2) stored);
          create table again (id integer primary key, t text, n numeric, i integer, r real, none, raw blob, "Odd ""Name" text, twice integer generated always as (id * 2) stored);
          insert into odd (id, t, none) values ${TEXTS.map((t, i) => `(${i + 1}, ${one(t)}, ${one(t)})`).join(", ")};
          insert into odd (id, n, i, r, none, raw) values (101, 5, 5, 5, 5, x'00ff'), (102, 0.1, 9223372036854775807, 1e300, 0.1, x''), (103, 'abc', 'abc', 'abc', 5.0, 'text'), (104, 1e999, -5, -0.5, x'35', 5), (105, x'35', x'35', x'35', 1e20, 5.5), (106, null, null, null, -1e999, null), (107, 1e-7, 0, 0.1234567890123456, 123456789.125, '5')` }),
        run: (sql) => execFileSync("sqlite3", ["-bail", join(dir, "SQLite", "odd.db")], { input: sql, encoding: "utf8" }),
        // It has no list of its own, so every word of ours is tried as it is.
        reserved: () => "abort add after all alter always analyze and as asc attach autoincrement before begin between by cascade case cast check collate column commit conflict constraint create cross current current_date current_time current_timestamp database default deferrable deferred delete desc detach distinct do drop each else end escape except exclude exclusive exists explain fail filter first following for foreign from full generated glob group groups having if ignore immediate in index indexed initially inner insert instead intersect into is isnull join key last left like limit match materialized natural no not nothing notnull null nulls of offset on or order others outer over partition plan pragma preceding primary query raise range recursive references regexp reindex release rename replace restrict returning right rollback row rows savepoint select set table temp temporary then ties to transaction trigger unbounded union unique update using vacuum values view virtual when where window with without".split(" "),
      });
    },
    async () => {
      const shape = `(id integer primary key, t varchar, r float, d double, n decimal(38, 10), h hugeint, b boolean, raw blob, j json, day date, seen timestamptz, moment timestamp, span interval, list varchar[], place struct(x integer, "y z" varchar), more map(varchar, integer), u uuid, how enum('ok', 'it''s bad'), bits bit, "Odd ""Name" varchar, twice integer generated always as (id * 2) virtual)`;
      const file = () => join(dir, "DuckDB", "odd.duckdb");
      await check("DuckDB", "duckdb", () => "duckdb:///odd.duckdb", {
        setup: () => {
          withDuckdb(join(dir, "DuckDB-home"));
          duck(file(), `create table odd ${shape}; create table again ${shape};
            insert into odd (id, t, "Odd ""Name") values ${TEXTS.map((t, i) => `(${i + 1}, ${one(t)}, ${one(t)})`).join(", ")};
            insert into odd (id, r, d, n, h, b, raw, j, day, seen, moment, span, list, place, more, u, how, bits) values
              (101, 0.1, 0.1, 0.10, 170141183460469231731687303715884105727, true, '\\x00\\xFF\\x5C'::blob, '{"a": [1, "it''s"]}', '2026-10-01', '2026-10-01 08:00:00.123456+02', '2026-10-01 08:00:00.123456', interval '1 day 2 hours', ['a', 'b, c', 'it''s', null, ''], {'x': 1, 'y z': 'q, }'}, map {'k=1': 2}, 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', 'it''s bad', '0101'),
              (102, 1e20, 1e300, 1234567890123456789012345678.123, -5, false, ''::blob, '[]', '0044-03-15 (BC)', 'infinity', '1999-12-31', interval '-1 month', [], {'x': null, 'y z': null}, map {}, null, 'ok', '1');`);
        },
        run: (sql) => duck(file(), sql),
        reserved: () => duck(file(), "select keyword_name from duckdb_keywords() where keyword_category in ('reserved', 'type_function') order by 1;").split("\n").filter((w) => w !== "id"),
      });
    },
    async () => {
      const [box, port] = await server("mongo", "mongo:8.0", 27017, [["--tmpfs", "/data/db"], ["mongod", "--bind_ip_all", "--wiredTigerCacheSizeGB", "0.25"]], (b) => into(b, ["mongosh", "--quiet", "--norc", "orchard_dev", "--eval", "db.runCommand({ping: 1}).ok"]));
      await check("MongoDB", "mongodb", () => `mongodb://localhost:${port}/orchard_dev`, {
        setup: () => into(box, ["mongosh", "--quiet", "--norc", "orchard_dev", "--eval", `
          const texts = ${JSON.stringify(TEXTS)}, more = [5, 0.1, -5, true, false, null, new Date("2026-10-01T08:00:00.123Z"), new Date("1999-12-31T00:00:00Z"), ObjectId("65a1b2c3d4e5f60718293a4b"), "65a1b2c3d4e5f60718293a4b", "2026-10-01T08:00:00Z", Long("9007199254740993"), Decimal128("0.10"), [1, "a", null], [], {a: 1, b: {c: "d"}}, {}, BinData(0, "AP8="), UUID("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"), Timestamp(5, 6), Double(7)];
          db.odd.insertMany([...texts, ...more].map((v, i) => ({_id: i + 1, v, "odd name": v, "a-b": i})).concat([{_id: 900}, {_id: 901, "with.point": 1, "wi$th": 2}]))`]),
      });
      docker("rm", "-f", box);
    },
    async () => {
      const [box, port] = await server("redis", "redis:8-alpine", 6379, [[], []], (b) => { if (into(b, ["redis-cli", "ping"]) !== "PONG") throw new Error("not yet"); });
      await check("Redis", "redis", () => `redis://localhost:${port}/0`, {
        setup: () => into(box, ["redis-cli", "-x", "eval", "for _, k in ipairs(cjson.decode(ARGV[1])) do redis.call('set', k, 1) end redis.call('set', '\\255\\1', 1)", "0"], JSON.stringify([...TEXTS.filter(Boolean), "a*", "a[b]", "ends;", "ends ", "^x", "[!a]"])),
      });
      docker("rm", "-f", box);
    },
    async () => {
      const own = ["clickhouse-client", "--host", "127.0.0.1", "-u", "ann", "--password", "s3cret", "-d", "orchard", "--multiquery"];
      const [box, port] = await server("clickhouse", "clickhouse/clickhouse-server:25.8", 8123, [["--tmpfs", "/var/lib/clickhouse", "-e", "CLICKHOUSE_USER=ann", "-e", "CLICKHOUSE_PASSWORD=s3cret", "-e", "CLICKHOUSE_DB=orchard"], []], (b) => into(b, [...own, "-q", "select 1"]));
      const ask = (sql) => into(box, own, sql), text = (v) => one(v.replace(/\\/g, "\\\\"));
      const shape = "(id Int32, t Nullable(String), f Nullable(Float32), d Nullable(Float64), n Nullable(Decimal(30, 3)), b Nullable(Bool), low LowCardinality(String), fixed Nullable(FixedString(3)), day Nullable(Date32), at Nullable(DateTime64(6, 'UTC')), list Array(String), pairs Map(String, Int32), two Tuple(Int32, String), u Nullable(UUID), ip Nullable(IPv4), e Nullable(Enum8('int' = 1, 'b c' = 2)), big Nullable(UInt64), huge Nullable(Int256), `Odd \\`Name` Nullable(String)) engine = Memory";
      await check("ClickHouse", "clickhouse", () => `clickhouse://ann:s3cret@localhost:${port}/orchard`, {
        setup: () => ask(`create table odd ${shape}; create table again ${shape};
          insert into odd (id, t, low) values ${TEXTS.map((t, i) => `(${i + 1}, ${text(t)}, ${text(t)})`).join(", ")};
          insert into odd (id, f, d, n, b, fixed, day, at, list, pairs, two, u, ip, e, big, huge, \`Odd \\\`Name\`) values
            (101, 0.1, 0.1, 0.1, true, 'abc', '2026-10-01', '2026-10-01 08:00:00.123456', ['a', 'b''c', 'd\\\\'], {'a': 1}, (1, 'x''y'), 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', '10.0.0.1', 'int', 18446744073709551615, -57896044618658097711785492504343953926634992332820282019728792003956564819968, 'x'),
            (102, 1e20, 1e300, 12345678901234567890.123, false, 'a', '1900-01-01', '1999-12-31 00:00:00', [], {}, (0, ''), null, '255.255.255.255', 'b c', 5, 5, ''),
            (103, nan, inf, -5, null, null, null, null, [''], {'': 0}, (-1, 'ü🍎'), null, null, null, 0, 0, null)`),
        run: ask, reserved: () => ask("select lower(keyword) from system.keywords where match(keyword, '^[A-Za-z_]+$') and lower(keyword) != 'id' format TabSeparated").split("\n"),
      });
      docker("rm", "-f", box);
    },
  ];
  // One of them alone, for trying something out: node test/languages.mjs <rowcomb> DuckDB
  const only = process.argv[3], jobs = only ? every.filter((j) => String(j).includes(`check("${only}"`)) : every;
  // Not all servers at once, because they share a computer with others.
  const all = [], left = [...jobs];
  await Promise.all([0, 1, 2].map(async () => { for (let j = left.shift(); j; j = left.shift()) all.push(...await Promise.allSettled([j()])); }));
  assert.equal(all.length, jobs.length, "every database was asked");
  const failed = all.filter((d) => d.status === "rejected");
  for (const f of failed) console.error(f.reason);
  if (failed.length) process.exitCode = 1;
  else console.log("What the page writes is what each database understands");
} finally {
  tidy();
}
