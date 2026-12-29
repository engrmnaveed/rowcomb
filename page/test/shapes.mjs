// The statements that the forms write to change structure, made on real servers. After each one the database is asked whether it is as meant, and
// in the end everything is rolled back and has to be as it was.
// Usage: node test/shapes.mjs <rowcomb>. It needs Docker, `sqlite3` and what scripts/duckdb.sh has fetched, and starts servers of its own.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { all, boxes, docker, duck, withDuckdb } from "./boxes.mjs";

const program = process.argv[2] ?? "../target/release/rowcomb", b = boxes("shapes");
await build({ stdin: { contents: 'export { statement } from "./src/shape"; export { languages, tableName } from "./src/lang"; export { state } from "./src/state";', resolveDir: join(import.meta.dirname, "..") }, bundle: true, format: "esm", outfile: join(b.dir, "page.mjs") });
Object.assign(globalThis, { location: { hash: "", pathname: "/" }, history: { replaceState() {} }, sessionStorage: { getItem: () => null, setItem() {} }, document: { documentElement: { dataset: {} } }, addEventListener() {}, innerWidth: 1200 });
const { statement, languages, tableName, state } = await import(pathToFileURL(join(b.dir, "page.mjs")));

async function check(name, kind, address) {
  const { api, names: [db] } = await b.rowcomb(program, name, [address]), l = languages[kind];
  let known = [];
  const structure = async (table) => { known = (await api("structure", { database: db })).tables; return table ? (await api("structure", { database: db, table })).tables[0] : known; };
  /** What the page would write. Other databases are asked at the same time, so the page only knows this one from here to the end of it. */
  const write = (t, w) => { state.start = { databases: [{ name: db, kind }] }; state.tables = { [db]: known }; return statement(kind, t, t?.parts ?? [], w, l.name, (x) => (kind === "mongodb" ? x : tableName(db, x))); };
  const whole = async () => { const out = {}; for (const t of await structure()) out[t.name] = { ...(await structure(t.name)), about_rows: 0, bytes: 0 }; return out; };
  const before = await whole(), first = (await api("checkpoint", { database: db })).checkpoint.id;
  let n = 0;
  /** Makes a wish come true, and says what the table is then. */
  const make = async (table, w, after = table) => {
    const t = table ? await structure(table) : (await structure(), null), said = write(t, w);
    assert.ok(said.text, `${name}: ${JSON.stringify(w)}: ${said.why}`);
    await api("change", { database: db, statement: said.text }).catch((e) => { throw new Error(`${name}: ${said.text}\n${e.message}`); });
    n++;
    return after ? structure(after) : null;
  };
  const cannot = async (table, w) => { const said = write(await structure(table), w); assert.ok(said.why && !said.text, `${name}: ${JSON.stringify(w)}`); };
  const column = (t, c) => t.columns.find((x) => x.name === c), index = (t, w) => t.parts.find((p) => p.kind === "index" && p.name === w);
  const T = "Tr ees", my = kind === "mysql", lite = kind === "sqlite";

  if (kind === "mongodb") {
    assert.ok(index(await make("trees", { do: "new index", columns: ["kind", "odd name"], unique: false, name: "by both" }), "by both"));
    assert.ok(!index(await make("trees", { do: "remove index", name: "by both" }), "by both"));
    assert.ok((await make("trees", { do: "new index", columns: ["kind"], unique: true, name: "" })).parts.some((p) => p.sql.includes('"unique":true') || p.sql.includes('"unique": true')));
    await make(null, { do: "new table", name: "pickers", columns: [] }, "pickers");
    await make("pickers", { do: "rename table", to: "helpers" }, "helpers");
    await make("rows", { do: "remove table" }, null);
    assert.deepEqual((await structure()).map((t) => t.name), ["helpers", "trees"]);
    await cannot("trees", { do: "remove column", column: "kind" });
  } else if (kind === "duckdb") {
    // It changes no table that has an index, and adds no rule to one that is there.
    let t = await make(T, { do: "new column", column: { name: "Best before", kind: "date", nullable: true, fallback: "" } });
    assert.ok(column(t, "Best before").nullable);
    t = await make(T, { do: "rename column", column: "Best before", to: "until" });
    assert.ok(column(t, "until") && !column(t, "Best before"));
    t = await make(T, { do: "type", column: "code", kind: "bigint" }); assert.equal(column(t, "code").kind, "BIGINT");
    await assert.rejects(make(T, { do: "type", column: "kind of", kind: "integer" }), /Could not convert/i);
    t = await make(T, { do: "default", column: "code", fallback: "7" }); assert.match(String(column(t, "code").default), /7/);
    t = await make(T, { do: "default", column: "code", fallback: "" }); assert.ok(!/7/.test(String(column(t, "code").default)));
    t = await make(T, { do: "may be empty", column: "code", may: false }); assert.ok(!column(t, "code").nullable);
    t = await make(T, { do: "may be empty", column: "code", may: true }); assert.ok(column(t, "code").nullable);
    t = await make(T, { do: "remove column", column: "until" }); assert.ok(!column(t, "until"));
    for (const w of [{ do: "new link", column: "row_id", to: "rows", toColumn: "id", gone: "" }, { do: "remove rule", name: "x" }, { do: "new column", column: { name: "x", kind: "text", nullable: false, fallback: "1" } }]) await cannot(T, w);
    t = await make(T, { do: "new index", columns: ["row_id", "kind of"], unique: false, name: "" });
    const made = `${T}_row_id_kind of_idx`; assert.ok(index(t, made), JSON.stringify(t.parts));
    assert.ok(!index(await make(T, { do: "remove index", name: made }), made));
    assert.match(index(await make(T, { do: "new index", columns: ["code"], unique: true, name: "one code" }), "one code").sql, /unique/i);
    t = await make(null, { do: "new table", name: "New table", columns: [{ name: "tree", kind: "integer", key: true, nullable: false, fallback: "" }, { name: "order", kind: "text", key: true, nullable: false, fallback: "" }, { name: "note", kind: "text", nullable: true, fallback: "'new'" }] }, "New table");
    assert.deepEqual([t.key, t.columns.map((c) => [c.name, c.nullable])], [["tree", "order"], [["tree", false], ["order", false], ["note", true]]]);
    await make("New table", { do: "rename table", to: "older" }, "older");
    t = await make("farm.barns", { do: "new index", columns: ["roof"], unique: false, name: "by roof" }); assert.ok(index(t, "by roof"), JSON.stringify(t.parts));
    await make("farm.barns", { do: "remove index", name: "by roof" });
    await make("farm.barns", { do: "rename table", to: "sheds" }, "farm.sheds");
    await make("farm.sheds", { do: "remove table" }, null);
    await make("tall ones", { do: "remove table" }, null);
    await make("rows", { do: "remove table" }, null);
    assert.ok(!(await structure()).some((t) => t.name === "rows"));
  } else {
    let t = await make(T, { do: "new column", column: { name: "Best before", kind: my ? "date" : "date", nullable: true, fallback: "" } });
    assert.ok(column(t, "Best before").nullable);
    t = await make(T, { do: "new column", column: { name: "stars", kind: my ? "int" : "integer", nullable: false, fallback: "3" } });
    assert.ok(!column(t, "stars").nullable && String(column(t, "stars").default).includes("3"));
    t = await make(T, { do: "rename column", column: "Best before", to: "until" });
    assert.ok(column(t, "until") && !column(t, "Best before"));
    t = await make(T, { do: "new index", columns: ["row_id", "kind of"], unique: false, name: "" });
    const made = `${T}_row_id_kind of_idx`;
    assert.ok(index(t, made), `${name}: ${JSON.stringify(t.parts)}`);
    assert.ok(!index(await make(T, { do: "remove index", name: made }), made));
    t = await make(T, { do: "new index", columns: ["code"], unique: true, name: "one code" });
    assert.match(index(t, "one code").sql, /unique/i);
    if (lite) {
      for (const w of [{ do: "type", column: "code", kind: "text" }, { do: "may be empty", column: "kind of", may: true }, { do: "default", column: "code", fallback: "1" }, { do: "new link", column: "row_id", to: "rows", toColumn: "id", gone: "" }]) await cannot(T, w);
      await cannot(T, { do: "new column", column: { name: "x", kind: "text", nullable: false, fallback: "" } });
    } else {
      // A text that is too long for its new type is refused, and never cut off.
      await assert.rejects(make(T, { do: "type", column: "kind of", kind: "varchar(5)" }), /too long|invalid default/i);
      if (my) {
        const own = (t) => t.parts.find((p) => p.kind === "table").sql;
        t = await make(T, { do: "may be empty", column: "size", may: true });
        assert.match(own(t), /`size` enum\('very  big','b'\) .*DEFAULT 'very  big' COMMENT 'two  spaces'/i);
        t = await make(T, { do: "type", column: "tag", kind: "varchar(30)" });
        assert.match(own(t), /`tag` varchar\(30\)( CHARACTER SET utf8mb4)? COLLATE utf8mb4_bin/i);
      }
      // Whatever else belongs to the column stays.
      const says = (t) => t.parts.find((p) => p.kind === "table").sql;
      t = await make(T, { do: "type", column: "kind of", kind: "varchar(90)" });
      assert.match(column(t, "kind of").kind, /90/);
      if (my) assert.match(says(t), /`kind of` varchar\(90\) NOT NULL DEFAULT 'not null, null' COMMENT 'null or not null, \(x\)'/i);
      t = await make(T, { do: "may be empty", column: "kind of", may: true });
      assert.ok(column(t, "kind of").nullable && String(column(t, "kind of").default).includes("not null, null"), `${name}: ${says(t)}`);
      t = await make(T, { do: "may be empty", column: "kind of", may: false });
      assert.ok(!column(t, "kind of").nullable && String(column(t, "kind of").default).includes("not null, null"));
      if (my) assert.match(says(t), /COMMENT 'null or not null, \(x\)'/);
      t = await make(T, { do: "default", column: "code", fallback: "7" });
      assert.match(String(column(t, "code").default), /7/);
      t = await make(T, { do: "default", column: "code", fallback: "" });
      assert.ok(!/7/.test(String(column(t, "code").default)));
      if (my) { t = await make(T, { do: "type", column: "id", kind: "bigint unsigned" }); assert.match(says(t), /`id` bigint(\(20\))? unsigned NOT NULL AUTO_INCREMENT/i); t = await make(T, { do: "type", column: "sort", kind: "enum('b','a)','c')" }); assert.match(says(t), /`sort` enum\('b','a\)','c'\)/); }
      t = await make(T, { do: "new link", column: "row_id", to: "rows", toColumn: "id", gone: "cascade" });
      assert.deepEqual(t.links.map((x) => [x.columns, x.to, x.to_columns]), [[["row_id"], "rows", ["id"]]]);
      const link = t.parts.find((p) => p.kind === "link"); assert.match(link.sql, /on delete cascade/i);
      assert.equal((await make(T, { do: "remove link", name: link.name })).links.length, 0);
      assert.ok(!(await make(T, { do: "remove rule", name: "tall" })).parts.some((p) => p.name === "tall"));
    }
    t = await make(T, { do: "remove column", column: "until" }); assert.ok(!column(t, "until"));
    assert.ok(!(await make(T, { do: "remove trigger", name: "grown" })).parts.some((p) => p.kind === "trigger"));
    const long = my ? "varchar(40)" : "text", N = "New table";
    t = await make(null, { do: "new table", name: N, columns: [{ name: "tree", kind: my ? "int" : "integer", key: true, nullable: false, fallback: "" }, { name: "order", kind: long, key: true, nullable: false, fallback: "" }, { name: "note", kind: long, nullable: true, fallback: "'new'" }] }, N);
    assert.deepEqual([t.key, t.columns.map((c) => [c.name, c.nullable])], [["tree", "order"], [["tree", false], ["order", false], ["note", true]]]);
    t = await make(null, { do: "new table", name: "alone", columns: [{ name: "id", kind: my ? "int" : "integer", key: true, nullable: false, fallback: "" }] }, "alone");
    assert.deepEqual(t.key, ["id"]);
    await make(N, { do: "rename table", to: "older" }, "older");
    if (kind === "postgresql") {
      // In another schema, everything stays there.
      const barns = "farm.barns"; t = await make(barns, { do: "new index", columns: ["roof"], unique: false, name: "by roof" }); assert.ok(index(t, "by roof")?.sql.includes('"by roof" ON farm.barns'), JSON.stringify(t.parts));
      await make(barns, { do: "remove index", name: "by roof" });
      await make(barns, { do: "rename table", to: "sheds" }, "farm.sheds");
      await make("farm.sheds", { do: "remove table" }, null);
      await make("tall ones", { do: "remove table" }, null);
    }
    // As long as something points to it, the database refuses.
    if (lite) { await assert.rejects(make("rows", { do: "remove table" }, null), /FOREIGN KEY/); await make(T, { do: "remove table" }, null); }
    await make("rows", { do: "remove table" }, null);
    assert.ok(!(await structure()).some((t) => t.name === "rows"));
  }

  // All of it back, by the memory that watched every step.
  const c = await api("changes", { database: db, since: first });
  await api("rollback", { database: db, since: first, seen: c.seen });
  assert.deepEqual(await whole(), before, `${name}: after rolling back`);
  console.log(`  ${name}: ${n} changes of structure are made as meant, and all of them rolled back`);
}

const ORCHARD = (q, own) => `create table ${q("rows")} (id int primary key); insert into ${q("rows")} values (1), (2);
  create table ${q("Tr ees")} (${own}); insert into ${q("Tr ees")} (row_id, code) values (1, 5), (2, 6);`;
try {
  await all([
    ["PostgreSQL", async () => {
      const { box, address, ask } = await b.postgres(), q = (n) => `"${n}"`;
      ask(`${ORCHARD(q, `id int generated by default as identity primary key, row_id int not null, "kind of" varchar(20) not null default 'not null, null', code int, height int constraint tall check (height > 0)`)}
        create function grow() returns trigger language plpgsql as 'begin return new; end'; create trigger grown before update on "Tr ees" for each row execute function grow();
        create schema farm; create table farm.barns (id int primary key, roof text); create view "tall ones" as select id from "Tr ees" where height > 9;`);
      await check("PostgreSQL", "postgresql", address); docker("rm", "-f", box);
    }],
    ...[["MySQL", "mysql:8.4", "mysql"], ["MariaDB", "mariadb:11.4", "mariadb"]].map(([name, image, client]) => [name, async () => {
      const { box, address, ask } = await b.mysql(image, client), q = (n) => `\`${n}\``;
      ask(`${ORCHARD(q, "id int primary key auto_increment, row_id int not null, `kind of` varchar(20) not null default 'not null, null' comment 'null or not null, (x)', code int, sort enum('a)','b') character set utf8mb4 null, size enum('very  big','b') not null default 'very  big' comment 'two  spaces', tag varchar(9) character set utf8mb4 collate utf8mb4_bin, height int, constraint tall check (height > 0)")}
        create trigger grown before update on \`Tr ees\` for each row set new.height = 1;`);
      await check(name, "mysql", address); docker("rm", "-f", box);
    }]),
    ["MongoDB", async () => {
      const { box, address, ask } = await b.mongo();
      ask("db.trees.insertMany([{kind: 'Apple'}, {kind: 'Pear', 'odd name': 1}]); db.rows.insertOne({_id: 1}); db.trees.createIndex({'odd name': -1})");
      await check("MongoDB", "mongodb", address); docker("rm", "-f", box);
    }],
    ["SQLite", async () => {
      const file = join(b.dir, "orchard.db");
      execFileSync("sqlite3", [file], { input: `${ORCHARD((n) => `"${n}"`, `id integer primary key autoincrement, row_id int not null references rows, "kind of" text not null default 'not null, null', code int, height int check (height > 0)`)} create trigger grown after update on "Tr ees" begin select 1; end;` });
      await check("SQLite", "sqlite", `sqlite:///${file}`);
    }],
    ["DuckDB", async () => {
      const file = join(b.dir, "orchard.duckdb"), q = (n) => `"${n}"`;
      withDuckdb(join(b.dir, "DuckDB-home"));
      duck(file, `${ORCHARD(q, `id integer default nextval('numbers') primary key, row_id integer not null, "kind of" varchar not null default 'not null, null', code integer, height integer check (height > 0)`).replace(/^/, "create sequence numbers; ")}
        create schema farm; create table farm.barns (id integer primary key, roof text); create view "tall ones" as select id from "Tr ees" where height > 9;`);
      await check("DuckDB", "duckdb", `duckdb:///${file}`);
    }],
  ], 3, "Structure can be changed by forms, and rolled back");
} finally { b.tidy(); }
