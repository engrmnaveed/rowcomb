//! What there is in a PostgreSQL database, for looking at it and for making it again.
use super::{Postgres, said};
use crate::{Column, Link, Object, Result, Table};

/// Schemas that belong to people and not to PostgreSQL.
const OWN: &str = "n.nspname !~ '^pg_' and n.nspname <> 'information_schema'";
/// Nothing that an extension brought, because the extension brings it again.
const NOT_EXTENSION: &str = "not exists (select from pg_depend e where e.objid = X.oid and e.deptype = 'e')";

pub fn tables(p: &mut Postgres) -> Result<Vec<Table>> {
    let sql = format!(
        "select n.nspname::text, c.relname::text, c.relkind::text, c.reltuples::int8, coalesce(pg_total_relation_size(c.oid), 0)::int8, c.oid
         from pg_class c join pg_namespace n on n.oid = c.relnamespace
         where c.relkind in ('r', 'p', 'v', 'm', 'f') and not c.relispartition and {OWN} and {} order by 1, 2",
        NOT_EXTENSION.replace('X', "c")
    );
    let columns = "select a.attrelid, a.attname::text, format_type(a.atttypid, a.atttypmod), not a.attnotnull, pg_get_expr(d.adbin, d.adrelid), a.attgenerated <> '', a.attidentity <> ''
         from pg_attribute a join pg_class c on c.oid = a.attrelid join pg_namespace n on n.oid = c.relnamespace
         left join pg_attrdef d on d.adrelid = a.attrelid and d.adnum = a.attnum
         where a.attnum > 0 and not a.attisdropped and c.relkind in ('r', 'p', 'v', 'm', 'f') and OWN order by a.attrelid, a.attnum"
        .replace("OWN", OWN);
    // The primary key, or else a unique index that covers every row and whose columns are never empty.
    let keys = "select distinct on (i.indrelid) i.indrelid, (select array_agg(a.attname::text order by k.n) from unnest(i.indkey::int2[]) with ordinality k(num, n)
             join pg_attribute a on a.attrelid = i.indrelid and a.attnum = k.num where k.n <= i.indnkeyatts)
         from pg_index i where i.indisunique and i.indisvalid and i.indimmediate and i.indpred is null and i.indexprs is null
             and not exists (select from unnest(i.indkey::int2[]) with ordinality k(num, n) join pg_attribute a on a.attrelid = i.indrelid and a.attnum = k.num where k.n <= i.indnkeyatts and not a.attnotnull)
         order by i.indrelid, i.indisprimary desc, i.indnkeyatts, i.indexrelid";
    let links = "select c.conrelid, n.nspname::text, t.relname::text,
             (select array_agg(a.attname::text order by k.n) from unnest(c.conkey) with ordinality k(num, n) join pg_attribute a on a.attrelid = c.conrelid and a.attnum = k.num),
             (select array_agg(a.attname::text order by k.n) from unnest(c.confkey) with ordinality k(num, n) join pg_attribute a on a.attrelid = c.confrelid and a.attnum = k.num)
         from pg_constraint c join pg_class t on t.oid = c.confrelid join pg_namespace n on n.oid = t.relnamespace where c.contype = 'f' and c.conparentid = 0 order by c.conname";
    let e = |e: ::postgres::Error| said(&e);
    let mut all = vec![];
    for r in p.client.query_typed(&sql, &[]).map_err(e)? {
        let kind = match r.get::<_, String>(2).as_str() {
            "v" => "view",
            "m" => "materialized view",
            "f" => "foreign table",
            _ => "table",
        };
        let rows = Some(r.get::<_, i64>(3)).filter(|n| *n >= 0 && kind != "view");
        let t = Table {
            schema: r.get(0),
            name: r.get(1),
            kind: kind.into(),
            columns: vec![],
            key: vec![],
            links: vec![],
            rows,
            bytes: r.get(4),
        };
        all.push((r.get::<_, u32>(5), t));
    }
    let mut of = |oid: u32, f: &mut dyn FnMut(&mut Table)| {
        if let Some((_, t)) = all.iter_mut().find(|t| t.0 == oid) {
            f(t)
        }
    };
    for r in p.client.query_typed(&columns, &[]).map_err(e)? {
        let default: Option<String> = r.get(4);
        let default = if r.get(6) { Some("counts up by itself".into()) } else { default };
        let c = Column { name: r.get(1), kind: r.get(2), nullable: r.get(3), default, generated: r.get(5) };
        of(r.get(0), &mut |t| t.columns.push(c.clone()));
    }
    for r in p.client.query_typed(keys, &[]).map_err(e)? {
        of(r.get(0), &mut |t| t.key = r.get(1));
    }
    for r in p.client.query_typed(links, &[]).map_err(e)? {
        let (schema, name): (String, String) = (r.get(1), r.get(2));
        let to = if schema == "public" { name } else { format!("{schema}.{name}") };
        of(r.get(0), &mut |t| t.links.push(Link { columns: r.get(3), to: to.clone(), to_columns: r.get(4) }));
    }
    Ok(all.into_iter().map(|t| t.1).collect())
}

pub fn objects(p: &mut Postgres) -> Result<Vec<Object>> {
    let own = |x: &str| format!("{OWN} and {}", NOT_EXTENSION.replace('X', x));
    let parts: Vec<(&str, String)> = vec![
        ("schema", format!("select format('%I', n.nspname), null::text, format('create schema if not exists %I', n.nspname) from pg_namespace n where {} order by 1", own("n"))),
        (
            "extension",
            "select format('%I', e.extname), null::text, format('create extension if not exists %I with schema %I', e.extname, n.nspname) from pg_extension e join pg_namespace n on n.oid = e.extnamespace where e.extname <> 'plpgsql' order by 1".into(),
        ),
        (
            "type",
            format!(
                "select t.oid::regtype::text, null::text, case t.typtype
                    when 'e' then format('create type %s as enum (%s)', t.oid::regtype, (select string_agg(quote_literal(enumlabel), ', ' order by enumsortorder) from pg_enum where enumtypid = t.oid))
                    when 'd' then format('create domain %s as %s%s%s%s', t.oid::regtype, format_type(t.typbasetype, t.typtypmod), coalesce(' default ' || t.typdefault, ''), case when t.typnotnull then ' not null' else '' end,
                        (select string_agg(format(' constraint %I %s', conname, pg_get_constraintdef(oid)), '' order by conname) from pg_constraint where contypid = t.oid and contype = 'c'))
                    else format('create type %s as (%s)', t.oid::regtype, (select string_agg(format('%I %s', attname, format_type(atttypid, atttypmod)), ', ' order by attnum) from pg_attribute where attrelid = t.typrelid and attnum > 0 and not attisdropped)) end
                 from pg_type t join pg_namespace n on n.oid = t.typnamespace left join pg_class c on c.oid = t.typrelid
                 where (t.typtype in ('e', 'd') or t.typtype = 'c' and c.relkind = 'c') and {} order by t.oid",
                own("t")
            ),
        ),
        (
            "sequence",
            format!(
                "select c.oid::regclass::text, null::text, format('create sequence %s as %s increment by %s minvalue %s maxvalue %s start with %s cache %s%s', c.oid::regclass, format_type(s.seqtypid, null), s.seqincrement, s.seqmin, s.seqmax, s.seqstart, s.seqcache, case when s.seqcycle then ' cycle' else '' end)
                 from pg_class c join pg_sequence s on s.seqrelid = c.oid join pg_namespace n on n.oid = c.relnamespace
                 where not exists (select from pg_depend d where d.objid = c.oid and d.deptype = 'i') and {} order by c.oid",
                own("c")
            ),
        ),
        ("function", format!("select f.oid::regprocedure::text, null::text, pg_get_functiondef(f.oid) from pg_proc f join pg_namespace n on n.oid = f.pronamespace where f.prokind <> 'a' and {} order by f.oid", own("f"))),
        (
            "table",
            format!(
                "select c.oid::regclass::text, c.oid::regclass::text, case when c.relispartition
                    then format('create table %s partition of %s %s%s', c.oid::regclass, (select inhparent::regclass from pg_inherits where inhrelid = c.oid), pg_get_expr(c.relpartbound, c.oid), case when c.relkind = 'p' then ' partition by ' || pg_get_partkeydef(c.oid) else '' end)
                    else format('create %stable %s (%s)%s', case c.relpersistence when 'u' then 'unlogged ' else '' end, c.oid::regclass, coalesce((select string_agg(format('%I %s%s%s%s', a.attname, format_type(a.atttypid, a.atttypmod),
                            case when a.attcollation <> 0 and a.attcollation <> t.typcollation then ' collate ' || a.attcollation::regcollation else '' end,
                            case when a.attidentity <> '' then format(' generated %s as identity', case a.attidentity when 'a' then 'always' else 'by default' end)
                                 when a.attgenerated <> '' then format(' generated always as (%s) stored', pg_get_expr(d.adbin, d.adrelid))
                                 when d.adbin is not null then ' default ' || pg_get_expr(d.adbin, d.adrelid) else '' end,
                            case when a.attnotnull then ' not null' else '' end), ', ' order by a.attnum)
                        from pg_attribute a join pg_type t on t.oid = a.atttypid left join pg_attrdef d on d.adrelid = a.attrelid and d.adnum = a.attnum where a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped), ''),
                        case when c.relkind = 'p' then ' partition by ' || pg_get_partkeydef(c.oid) else '' end) end
                 from pg_class c join pg_namespace n on n.oid = c.relnamespace where c.relkind in ('r', 'p') and {} order by c.relispartition, c.oid",
                own("c")
            ),
        ),
        (
            "sequence owner",
            format!(
                "select c.oid::regclass::text, d.refobjid::regclass::text, format('alter sequence %s owned by %s.%I', c.oid::regclass, d.refobjid::regclass, a.attname)
                 from pg_class c join pg_depend d on d.objid = c.oid and d.classid = 'pg_class'::regclass and d.refclassid = 'pg_class'::regclass and d.deptype = 'a' join pg_attribute a on a.attrelid = d.refobjid and a.attnum = d.refobjsubid
                 join pg_namespace n on n.oid = c.relnamespace where c.relkind = 'S' and {} order by c.oid",
                own("c")
            ),
        ),
        (
            "constraint",
            format!(
                "select format('%s %I', c.oid::regclass, k.conname), c.oid::regclass::text, format('alter table %s add constraint %I %s', c.oid::regclass, k.conname, pg_get_constraintdef(k.oid))
                 from pg_constraint k join pg_class c on c.oid = k.conrelid join pg_namespace n on n.oid = c.relnamespace where k.contype in ('p', 'u', 'c', 'x') and k.conislocal and k.conparentid = 0 and {} order by k.contype <> 'p', k.oid",
                own("c")
            ),
        ),
        (
            "index",
            format!(
                "select i.indexrelid::regclass::text, i.indrelid::regclass::text, pg_get_indexdef(i.indexrelid) from pg_index i join pg_class c on c.oid = i.indrelid join pg_class x on x.oid = i.indexrelid join pg_namespace n on n.oid = c.relnamespace
                 where not x.relispartition and c.relkind in ('r', 'p', 'm') and not exists (select from pg_constraint k where k.conindid = i.indexrelid and k.contype in ('p', 'u', 'x')) and {} order by c.relkind = 'm', i.indexrelid",
                own("c")
            ),
        ),
        (
            "link",
            format!(
                "select format('%s %I', c.oid::regclass, k.conname), c.oid::regclass::text, format('alter table %s add constraint %I %s', c.oid::regclass, k.conname, pg_get_constraintdef(k.oid))
                 from pg_constraint k join pg_class c on c.oid = k.conrelid join pg_namespace n on n.oid = c.relnamespace where k.contype = 'f' and k.conparentid = 0 and {} order by k.oid",
                own("c")
            ),
        ),
        (
            "view",
            format!(
                "select c.oid::regclass::text, null::text, format('create %sview %s as %s', case c.relkind when 'm' then 'materialized ' else '' end, c.oid::regclass, pg_get_viewdef(c.oid)) from pg_class c join pg_namespace n on n.oid = c.relnamespace where c.relkind in ('v', 'm') and {} order by c.oid",
                own("c")
            ),
        ),
        (
            "trigger",
            format!(
                "select format('%s %I', c.oid::regclass, t.tgname), c.oid::regclass::text, pg_get_triggerdef(t.oid) || case t.tgenabled when 'O' then '' else format('; alter table %s %s trigger %I', c.oid::regclass, case t.tgenabled when 'D' then 'disable' when 'A' then 'enable always' else 'enable replica' end, t.tgname) end from pg_trigger t join pg_class c on c.oid = t.tgrelid join pg_namespace n on n.oid = c.relnamespace where not t.tgisinternal and t.tgparentid = 0 and {} order by t.oid",
                own("c")
            ),
        ),
        (
            "row security",
            format!(
                "select c.oid::regclass::text, c.oid::regclass::text, format('alter table %s enable row level security', c.oid::regclass) from pg_class c join pg_namespace n on n.oid = c.relnamespace where c.relrowsecurity and {} order by c.oid",
                own("c")
            ),
        ),
        (
            "policy",
            format!(
                "select format('%s %I', c.oid::regclass, p.polname), c.oid::regclass::text, format('create policy %I on %s as %s for %s to %s%s%s', p.polname, c.oid::regclass, case when p.polpermissive then 'permissive' else 'restrictive' end,
                    case p.polcmd when 'r' then 'select' when 'a' then 'insert' when 'w' then 'update' when 'd' then 'delete' else 'all' end, (select string_agg(case when r = 0 then 'public' else quote_ident(pg_get_userbyid(r)) end, ', ') from unnest(p.polroles) r),
                    coalesce(' using (' || pg_get_expr(p.polqual, p.polrelid) || ')', ''), coalesce(' with check (' || pg_get_expr(p.polwithcheck, p.polrelid) || ')', ''))
                 from pg_policy p join pg_class c on c.oid = p.polrelid join pg_namespace n on n.oid = c.relnamespace where {} order by p.oid",
                own("c")
            ),
        ),
        (
            "owner",
            format!(
                "select 'schema ' || quote_ident(n.nspname), null::text, format('alter schema %I owner to %I', n.nspname, pg_get_userbyid(n.nspowner)) from pg_namespace n where {}
                 union all select c.oid::regclass::text, case when c.relkind in ('r', 'p') then c.oid::regclass::text end, format('alter %s %s owner to %I', case c.relkind when 'S' then 'sequence' when 'v' then 'view' when 'm' then 'materialized view' else 'table' end, c.oid::regclass, pg_get_userbyid(c.relowner))
                    from pg_class c join pg_namespace n on n.oid = c.relnamespace where (c.relkind in ('r', 'p', 'v', 'm') or c.relkind = 'S' and not exists (select from pg_depend d where d.objid = c.oid and d.deptype in ('i', 'a'))) and {}
                 union all select f.oid::regprocedure::text, null, format('alter routine %s owner to %I', f.oid::regprocedure, pg_get_userbyid(f.proowner)) from pg_proc f join pg_namespace n on n.oid = f.pronamespace where f.prokind <> 'a' and {}
                 union all select 'type ' || t.oid::regtype::text, null, format('alter type %s owner to %I', t.oid::regtype, pg_get_userbyid(t.typowner)) from pg_type t join pg_namespace n on n.oid = t.typnamespace where t.typtype in ('e', 'd') and {} order by 1",
                own("n"), own("c"), own("f"), own("t")
            ),
        ),
        (
            "rights",
            format!(
                "select 'schema ' || quote_ident(n.nspname) || ' ' || r.who, null::text, format('grant %s on schema %I to %s', r.what, n.nspname, r.who) from pg_namespace n
                 cross join lateral (select case when grantee = 0 then 'public' else quote_ident(pg_get_userbyid(grantee)) end who, string_agg(privilege_type, ', ' order by privilege_type) what from aclexplode(n.nspacl) where grantee <> n.nspowner group by grantee) r
                 where {} order by 1",
                own("n")
            ),
        ),
        ("comment", format!("select 'schema ' || quote_ident(n.nspname), null::text, format('comment on schema %I is %L', n.nspname, obj_description(n.oid, 'pg_namespace')) from pg_namespace n where obj_description(n.oid, 'pg_namespace') is not null and {} order by 1", own("n"))),
        (
            "rights",
            format!(
                "select c.oid::regclass::text || ' ' || r.who, case when c.relkind in ('r', 'p') then c.oid::regclass::text end, format('grant %s on %s%s to %s', r.what, case c.relkind when 'S' then 'sequence ' else '' end, c.oid::regclass, r.who)
                 from pg_class c join pg_namespace n on n.oid = c.relnamespace
                 cross join lateral (select case when grantee = 0 then 'public' else quote_ident(pg_get_userbyid(grantee)) end who, string_agg(privilege_type, ', ' order by privilege_type) what from aclexplode(c.relacl) where grantee <> c.relowner group by grantee) r
                 where c.relacl is not null and c.relkind in ('r', 'p', 'v', 'm', 'S') and {} order by c.oid, r.who",
                own("c")
            ),
        ),
        (
            "comment",
            format!(
                "select c.oid::regclass::text || coalesce('.' || quote_ident(a.attname), ''), case when c.relkind in ('r', 'p') then c.oid::regclass::text end, format('comment on %s %s is %L', case when a.attname is not null then 'column' when c.relkind = 'v' then 'view' when c.relkind = 'm' then 'materialized view' else 'table' end, c.oid::regclass || coalesce('.' || quote_ident(a.attname), ''), d.description)
                 from pg_description d join pg_class c on c.oid = d.objoid and d.classoid = 'pg_class'::regclass join pg_namespace n on n.oid = c.relnamespace left join pg_attribute a on a.attrelid = c.oid and a.attnum = d.objsubid and d.objsubid > 0
                 where c.relkind in ('r', 'p', 'v', 'm') and {} order by c.oid, d.objsubid",
                own("c")
            ),
        ),
    ];
    // Names get their schema, whatever the login's own search path is.
    let path: String = p.client.query_typed_one("show search_path", &[]).map_err(|e| said(&e))?.get(0);
    p.client.batch_execute("set local search_path = ''").map_err(|e| said(&e))?;
    let mut all = vec![];
    let mut failed = None;
    for (kind, sql) in parts {
        match p.client.query_typed(&sql, &[]) {
            Ok(rows) => all.extend(rows.iter().map(|r| Object { kind: kind.into(), name: r.get(0), of: r.get(1), sql: r.get(2) })),
            Err(e) => {
                failed = Some(format!("The {kind}s can't be read. {}", said(&e)));
                break;
            }
        }
    }
    let back = p
        .client
        .execute_typed("select set_config('search_path', $1, true)", &[(&path, ::postgres::types::Type::TEXT)])
        .map_err(|e| said(&e));
    match failed {
        Some(why) => Err(why),
        None => back.map(|_| all),
    }
}
