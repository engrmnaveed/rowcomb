// What is offered while somebody types a question: half-written questions, with | where the cursor is, and what has to come first.
// Usage: node test/names.mjs. It needs neither a browser nor a database.
import assert from "node:assert/strict";
import { build } from "esbuild";

const { outputFiles } = await build({ entryPoints: ["src/names.ts"], bundle: true, format: "esm", write: false });
const { namesFor } = await import(`data:text/javascript;base64,${Buffer.from(outputFiles[0].text).toString("base64")}`);

const table = (name, columns, links = [], schema = "public", kind = "table") => ({ name, schema, kind, key: ["id"], columns: columns.map((c) => ({ name: c, kind: "text" })), links });
const tables = [
  table("trees", ["id", "kind", "row_id", "height"], [{ columns: ["row_id"], to: "rows", to_columns: ["id"] }]),
  table("rows", ["id", "name", "field_id"], [{ columns: ["field_id"], to: "fields", to_columns: ["id"] }]),
  table("fields", ["id", "name"]),
  table("harvests", ["id", "tree_id", "kilos", "picked on"], [{ columns: ["tree_id"], to: "trees", to_columns: ["id"] }]),
  table("pickers", ["id", "name"]),
  table("farm.barns", ["id", "roof"], [], "farm"),
  table("heavy", ["id", "kilos"], [], "public", "view"),
];
const quote = (n) => (/^[a-z_][a-z0-9_]*$/.test(n) ? n : `"${n}"`);
const offers = (text, kind = "postgresql") => { const at = text.indexOf("|"), r = namesFor(tables, kind, text.replace("|", ""), at, quote); return { ...r, put: r.names.map((n) => n.text ?? n.name) }; };

/** What must stand first, in this order. */
const first = [
  // Where a table belongs, tables come and no columns.
  ["select * from tr|", ["trees"]],
  ["select * from |", ["trees", "rows", "fields", "harvests", "pickers"]],
  ["select * from trees, ha|", ["harvests"]],
  ["update pi|", ["pickers"]],
  ["insert into ha|", ["harvests"]],
  ["select * from ba|", ["farm.barns"]],
  ["select * from farm.|", ["barns"]],
  // After join, those that are linked with the tables that are there come first.
  ["select * from trees t join |", ["rows", "harvests"]],
  ["select * from fields join |", ["rows"]],
  // After on, how the two belong together.
  ["select * from harvests h join trees t on |", ["h.tree_id = t.id"]],
  ["select * from trees join harvests on |", ["harvests.tree_id = trees.id"]],
  ["select * from trees t join rows r on r.id = t.row_id join fields f on |", ["r.field_id = f.id"]],
  // Behind a short name, the columns of the table that it stands for.
  ["select * from trees t where t.|", ["id", "kind", "row_id", "height"]],
  ["select t.k| from trees t", ["kind"]],
  ["select t.| from trees as t", ["id", "kind", "row_id", "height"]],
  ["select harvests.ki| from harvests", ["kilos"]],
  ["select h.p| from trees t join harvests h on h.tree_id = t.id", ['"picked on"']],
  ["select b.r| from farm.barns b", ["roof"]],
  // Columns of the tables in this question. Those that two of them have need the name of the table.
  ["select * from trees where he|", ["height"]],
  ["select * from trees where kind = 'x' and ro|", ["row_id"]],
  ["select ki| from trees join harvests on true", ["kind", "kilos"]],
  ["select * from trees t join rows r on r.id = t.row_id where r.name = 'x' and i|", ["t.id", "r.id"]],
  ["update trees set he|", ["height"]],
  ["select count(*) from trees group by k|", ["kind"]],
  ["select * from trees order by hei|", ["height"]],
  // Before from, nobody knows the table yet.
  ["select ro|", ["row_id", "roof"]],
  // The words of the language come last.
  ["sel|", ["select"]],
  ["select * from trees wh|", ["where"]],
  ["select * from trees t gro|", ["group by"]],
];
for (const [text, want] of first) {
  const { put } = offers(text);
  assert.deepEqual(put.slice(0, want.length), want, `${text}\n offers ${put.join(", ")}`);
}
/** What must not be offered. */
const never = [
  ["select * from tr|", ["kind", "row_id", "true"]],
  ["select * from trees where |", ["name", "kilos"]],
  ["select t.| from trees t join harvests h on true", ["kilos", "tree_id"]],
  ["select * from trees join trees2 on |", ["trees.id = trees.id"]],
  ["select kind| from trees", ["kind"]],
];
for (const [text, not] of never) { const { put } = offers(text); for (const n of not) assert.ok(!put.includes(n), `${text} offers ${n}`); }
// What replaces the letters begins where they begin, also in the middle of a text.
assert.equal(offers("select t.ki| from trees t").from, 9);
assert.equal(offers("select 1; select * from tre|").from, 24);
// Nothing breaks, wherever the cursor stands, also in what no database would take.
const odd = ["select * from (select * from trees t) x where x.", "from from from , , . . .", "select 'it''s from trees t where t.", "with a as (select 1) select * from a join", "\"", "`", "[", "select * from trees t join t on t on t.", "🍎 from 🍎.", "update set where", ""];
for (const text of odd) for (let i = 0; i <= text.length; i++) for (const kind of ["postgresql", "mysql", "sqlite", "sqlserver", "clickhouse"]) offers(`${text.slice(0, i)}|${text.slice(i)}`, kind);
console.log(`Names are offered rightly for ${first.length + never.length} half-written questions`);
