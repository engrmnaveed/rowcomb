// The languages of the databases, as far as the page writes in them for the user: names, values and conditions. The database checks what
// comes of it, and `test/languages.mjs` asks each of them whether a condition finds exactly the value that it was made from.
import type { Value } from "./api";
import { parts } from "./parts";
import { db, state } from "./state";

export type Sign = ">" | "<" | ">=" | "<=";
export interface Language {
  /** What stands in an empty filter, when nothing better is known. */
  hint: string;
  name(column: string): string;
  /** A value of a table as it stands in a statement. */
  value(v: string, kind: string): string;
  /** Conditions for one value of one column. Empty if there is no way to say it. */
  is(column: string, v: Value, kind: string): string;
  isNot(column: string, v: Value, kind: string): string;
  than(column: string, sign: Sign, v: string, kind: string): string;
  /** A filter with one more condition. */
  and(filter: string, more: string): string;
  /** Words that can follow. */
  words: string[];
  /** The start of a condition about a column, with the cursor at its end. */
  begin(column: string): string;
}

const NUMBER = /^-?\d+(\.\d+)?([eE][+-]?\d+)?$/;
const PLAIN = /^[a-z_][a-z0-9_]*$/;
// Words that can't be a name as they stand, in at least one of the databases. The test asks the servers for theirs.
const RESERVED = new Set(`abort absent accessible account action add after all alter always analyse analyze and any array as asc asensitive asymmetric attach authorization autoincrement
  before begin between bigint binary blob both by call cascade case cast change char character check collate collation column commit concurrently condition conflict constraint continue convert create cross cube cume_dist current current_catalog current_date current_path current_role current_schema current_time current_timestamp current_user cursor
  database databases day_hour day_microsecond day_minute day_second dec decimal declare default deferrable deferred delayed delete delete_domain_id dense_rank desc describe detach deterministic distinct distinctrow div do do_domain_ids double drop dual each else elseif empty enclosed end escape escaped except exclude exclusive exists exit explain
  fail false fetch filter first first_value float float4 float8 following for force foreign freeze from full fulltext function general generated get glob grant group grouping groups having high_priority hour_microsecond hour_minute hour_second if ignore ignore_domain_ids ignore_server_ids ilike immediate in index indexed infile initially inner inout insensitive insert instead int int1 int2 int3 int4 int8 integer intersect interval into io_after_gtids io_before_gtids is isnull iterate
  join json_table key keys kill lag last last_value lateral lead leading leave left like limit linear lines load localtime localtimestamp lock long longblob longtext loop low_priority manual master_bind master_demote_to_replica master_demote_to_slave master_heartbeat_period master_ssl_verify_server_cert match materialized maxvalue mediumblob mediumint mediumtext middleint minute_microsecond minute_second mod modifies natural no no_write_to_binlog not nothing notnull nth_value ntile null nulls numeric
  of offset old on only optimize optimizer_costs option optionally or order others out outer outfile over overlaps page_checksum parallel parse_vcol_expr partition percent_rank period placing plan portion position pragma preceding precision primary procedure purge qualify query raise range rank read read_write reads real recursive ref_system_id references regexp reindex release rename repeat replace require resignal restrict return returning revoke right rlike rollback row row_number rows rownum
  savepoint schema schemas second_microsecond select sensitive separator session_user set show signal similar slow smallint some spatial specific sql sql_after_gtids sql_before_gtids sql_big_result sql_calc_found_rows sql_small_result sqlexception sqlstate sqlwarning ssl starting stats_auto_recalc stats_persistent stats_sample_pages stored straight_join symmetric system system_user table tablesample temp temporary terminated then ties tinyblob tinyint tinytext to trailing transaction trigger true
  unbounded undo union unique unlock unsigned update usage use user using utc_date utc_time utc_timestamp vacuum values varbinary varchar varcharacter variadic varying verbose view virtual when where while window with within without write xor year_month zerofill anti asof at lambda pivot pivot_longer pivot_wider positional semi summarize unpack unpivot`.split(/\s+/));
const single = (v: string) => `'${v.replace(/'/g, "''")}'`;

function sql(kind: string, l: { quote: string; value: Language["value"]; is?(name: string, v: string, kind: string, value: string): string | undefined }): Language {
  const name = (c: string) => (PLAIN.test(c) && !RESERVED.has(c) ? c : l.quote + c.replaceAll(l.quote, l.quote + l.quote) + l.quote);
  const is = (c: string, v: string, k: string) => l.is?.(name(c), v, k, l.value(v, k)) ?? `${name(c)} = ${l.value(v, k)}`;
  return {
    hint: "kilos > 5 and picker = 2",
    name,
    value: l.value,
    is: (c, v, k) => (v === null ? `${name(c)} is null` : is(c, v, k)),
    isNot: (c, v, k) => (v === null ? `${name(c)} is not null` : `(not ${is(c, v, k)} or ${name(c)} is null)`),
    than: (c, s, v, k) => `${name(c)} ${s} ${l.value(v, k)}`,
    and: (f, more) => {
      const own = without(f, kind);
      // Together with something weaker, a condition needs brackets.
      const weak = parts(own, kind).some((p) => (p.kind === "key" || p.kind === "word") && /^(or|xor)$/i.test(own.slice(p.from, p.to))) || /\|\||\/\*M?!/.test(own);
      return own ? `${weak ? `(${own})` : own} and ${more}` : more;
    },
    words: ["and", "or", "not", "is null", "is not null", "in (", "like '%", "between"],
    begin: (c) => `${name(c)} = `,
  };
}
/** A condition without its comments and without what ends it, so that something can follow. */
function without(f: string, kind: string): string {
  let all = parts(f, kind).map((p) => (p.kind === "comment" ? " " : f.slice(p.from, p.to))).join("").trim();
  while (all.endsWith(";")) all = all.slice(0, -1).trim();
  return all;
}

const postgres = sql("postgresql", {
  quote: '"',
  value: (v, kind) => (/^(bool|boolean)$/.test(kind) && /^[tf]$/.test(v) ? (v === "t" ? "true" : "false") : /^(small|big)?int(eger|\d)?$|^numeric|^decimal|^double precision$|^float8$/.test(kind) && NUMBER.test(v) ? v : single(v)),
  // These can't be compared as they are.
  is: (name, _, kind, value) => (/^(json|xml|point|polygon|line|path|box|circle|lseg)$/.test(kind) ? `${name}::text = ${value}` : undefined),
});
const mysql = sql("mysql", {
  quote: "`",
  value: (v, kind) => {
    if (/^(var)?binary|blob/i.test(kind) && /^\\x([0-9a-f]{2})*$/.test(v)) return `x'${v.slice(2)}'`;
    if (/^bit/i.test(kind) && /^\d+$/.test(v)) return v;
    if (/^((tiny|small|medium|big)?int|decimal|double|float)/i.test(kind) && NUMBER.test(v)) return v;
    return single(v.replace(/\\/g, "\\\\"));
  },
  is: (name, v, kind, value) => (/^float/i.test(kind) ? `concat(${name}) = '${v}'` : /^json$/i.test(kind) ? `${name} = cast(${value} as json)` : undefined),
});

/** Whether SQLite writes a number in this way. A text that looks different, such as `05`, is a text. */
function isWritten(v: string): boolean {
  if (/^(0|-?[1-9]\d*)$/.test(v)) { const n = BigInt(v); return n >= -(2n ** 63n) && n < 2n ** 63n; }
  if (!/^-?(0|[1-9]\d*)(\.(0|\d*[1-9]))?(e-?[1-9]\d*)?$/.test(v) || !Number.isFinite(Number(v))) return false;
  // Very large and very small ones have an exponent, and all others a point.
  const size = Math.abs(Number(v)), far = size >= 1e16 || (size < 1e-5 && size > 0);
  if (far ? !v.includes("e") || v.includes(".0e") : v.includes("e") || !v.includes(".")) return false;
  const digits = (t: string) => t.replace(/e.*$/, "").replace(/[-.]/g, "").replace(/^0+|0+$/g, "");
  return digits(v) === digits(String(Number(v)));
}
/** SQLite's own rule for what a column does with a value. */
const holdsText = (kind: string) => !/int/i.test(kind) && /char|clob|text/i.test(kind);
const sqlite = sql("sqlite", {
  quote: '"',
  // Every value has a type of its own there. Where the text alone doesn't say which, there is a mark in front of it.
  value: (v, kind) => {
    const mark = /^\\([irtx])(.*)$/s.exec(v);
    if (mark?.[1] === "x" && /^([0-9a-f]{2})*$/.test(mark[2]!)) return `x'${mark[2]}'`;
    if (mark?.[1] === "i" && /^-?\d+$/.test(mark[2]!)) return mark[2]!;
    if (mark?.[1] === "r") return mark[2] === "inf" ? "9e999" : mark[2] === "-inf" ? "-9e999" : mark[2]!;
    if (mark?.[1] === "t") return single(mark[2]!);
    return !holdsText(kind) && isWritten(v) ? v : single(v);
  },
  // With a plus in front, the column's own rule doesn't change what it is compared with.
  is: (name, v, _, value) => (/^\\[irt]/.test(v) ? `+${name} = ${value}` : undefined),
});

const mongoName = (c: string) => (/^[a-z_][\w$]*$/i.test(c) ? c : JSON.stringify(c));
/** A field whose name has a point or a dollar in it would mean another one. */
const canSay = (c: string) => !/[.$]/.test(c) && c !== "";
/** Null itself, and not a list with a null in it. */
const isNull = (c: string) => `{${mongoName(c)}: {$type: "null", $not: {$type: "array"}}}`;
const mongo: Language = {
  hint: '{kind: "Apple", kilos: {$gt: 5}}',
  name: mongoName,
  // A value shows by itself what it is, whatever other documents hold in this field.
  value: (v) => {
    if (v.trim() !== v || v === "") return JSON.stringify(v);
    if (/^[0-9a-f]{24}$/.test(v)) return `ObjectId("${v}")`;
    if (/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z$/.test(v)) return `ISODate("${v}")`;
    if (/^(true|false|null)$/.test(v) || /^-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?$/.test(v) || /^[{["]/.test(v)) return v;
    return JSON.stringify(v);
  },
  // A field that isn't there is another thing than one that holds null.
  is: (c, v) => (!canSay(c) ? "" : v === null ? `{${mongoName(c)}: {$exists: false}}` : v === "null" ? isNull(c) : `{${mongoName(c)}: ${mongo.value(v, "")}}`),
  isNot: (c, v) => (!canSay(c) ? "" : v === null ? `{${mongoName(c)}: {$exists: true}}` : v === "null" ? `{$nor: [${isNull(c)}]}` : `{${mongoName(c)}: {$ne: ${mongo.value(v, "")}}}`),
  than: (c, s, v) => (canSay(c) ? `{${mongoName(c)}: {${{ ">": "$gt", "<": "$lt", ">=": "$gte", "<=": "$lte" }[s]}: ${mongo.value(v, "")}}}` : ""),
  and: (f, more) => {
    let own = without(f, "mongodb");
    if (!own) return more;
    if (!own.startsWith("{")) own = `{${own}}`;
    const inner = own.slice(1, -1).trim().replace(/,$/, ""), next = more.slice(1, -1), name = next.slice(0, next.indexOf(":")).replace(/"/g, "");
    if (!inner) return more;
    // The same field twice would count only once.
    return inner.includes(name) ? `{$and: [${own}, ${more}]}` : `{${inner}, ${next}}`;
  },
  words: ["$gt", "$gte", "$lt", "$lte", "$ne", "$in", "$nin", "$exists", "$regex", "$or", "$and", "$elemMatch", "$size", "$type"],
  begin: (c) => `{${mongoName(c)}: `,
};
const redis: Language = {
  hint: "cache:tree:*",
  name: (c) => c,
  value: (v) => v.replace(/[*?[\]\\^]/g, "\\$&"),
  // A name of bytes is shown by their numbers, and no pattern can say those.
  is: (_, v) => (v === null || v.startsWith("\\x") ? "" : redis.value(v, "")),
  isNot: () => "",
  than: () => "",
  and: (_, more) => more,
  words: [],
  begin: () => "",
};
const clickhouse = sql("clickhouse", {
  quote: "`",
  // A backslash means something in its texts, and a number is never compared with a text.
  value: (v, kind) => (/^(Nullable\(|LowCardinality\()*(U?Int|Float|Decimal)/.test(kind) && NUMBER.test(v) ? v : single(v.replace(/\\/g, "\\\\"))),
  // What isn't plain, such as a list or a map, is compared as it is shown.
  is: (name, v, kind, value) => (/^(Nullable\()?(Array|Map|Tuple|Nested|JSON|Object|Variant|Dynamic|Point|Ring|Polygon|MultiPolygon|Float)/.test(kind) ? `toString(${name}) = ${/^(Nullable\()?Float/.test(kind) ? `'${v}'` : value}` : undefined),
});
const duckdb = sql("duckdb", {
  quote: '"',
  // A text in quotes becomes whatever the column holds, also a list or a date. Only a number is written as one, and not where the column is less
  // exact than a number in a question.
  value: (v, kind) => (/^(U?(TINY|SMALL|BIG|HUGE)?INT|INTEGER|UINTEGER|DECIMAL|DOUBLE)/i.test(kind) && !kind.endsWith("[]") && NUMBER.test(v) ? v : single(v)),
});
export const languages: Record<string, Language> = { duckdb, postgresql: postgres, sqlite, mysql, mongodb: mongo, redis, clickhouse };
export const languageOf = (name: string): Language => languages[db(name)?.kind ?? ""] ?? postgres;

/** A table as it stands in a statement, with its schema if the page shows one. */
export function tableName(name: string, table: string): string {
  const all = state.tables[name], schema = Array.isArray(all) ? all.find((t) => t.name === table)?.schema : undefined, l = languageOf(name);
  return schema && table.startsWith(`${schema}.`) ? `${l.name(schema)}.${l.name(table.slice(schema.length + 1))}` : l.name(table);
}
/** Up to 30 values that a column holds most often, asked in the language of the database. */
export function commonValues(name: string, table: string, column: string): string | null {
  const l = languageOf(name), kind = db(name)?.kind;
  if (kind === "redis") return null;
  if (kind === "mongodb") return canSay(column) ? `db.getCollection(${JSON.stringify(table)}).aggregate([{$group: {_id: ${JSON.stringify(`$${column}`)}, n: {$sum: 1}}}, {$sort: {n: -1}}, {$limit: 30}])` : null;
  return `select ${l.name(column)}, count(*) from ${tableName(name, table)} group by 1 order by 2 desc limit 30`;
}
