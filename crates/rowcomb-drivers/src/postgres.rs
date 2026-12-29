//! PostgreSQL, and what speaks its language.
mod memory;
mod secure;
mod structure;

use crate::{
    Driver, Edit, HOURS, Next, Object, Piece, Pieces, Plan, Refused, Result, Rights, Rows, Run, Table, Way, Window, counted_window, edit,
    plan,
};
use ::postgres::{Client, Config, NoTls, SimpleQueryMessage, config::SslMode, types::Type};
use rowcomb_reach::{
    address::{Address, At, is_this_computer},
    text::Vars,
};
use std::{
    net::{SocketAddr, TcpStream},
    path::Path,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    time::Duration,
};

pub struct Postgres {
    pub(crate) client: Client,
    pub version: u32,
    /// This login may do everything, so the server stops it from nothing.
    pub all_rights: bool,
    /// How long one question may take, in milliseconds.
    pub patience: u32,
    /// Whether every reading has to bring the rows in the same order, although nobody asked for one.
    steady: bool,
    /// Whether something of ours has begun and not ended yet.
    open: bool,
    /// The library that speaks to the server has looked up a type of the user's own. It keeps statements with names for that.
    looked_up: bool,
    /// Nobody may go on with this connection, because what the library remembers about it isn't true any more.
    used_up: bool,
}

type Values = Vec<Option<String>>;
/// The names of the columns, and rows of values as text.
type Texts = (Vec<String>, Vec<Values>);
struct Select {
    sql: String,
    order: Vec<String>,
    skip: String,
    /// It has neither a key nor places of its own, and is counted from the start.
    counted: bool,
}

static READER: AtomicU32 = AtomicU32::new(0);
/// The same text for a value, whatever the server or the user's own settings say, and no waiting for ever. All of it only counts until the end
/// of a transaction of ours. A pooler can give the connection to somebody else's program at that moment, which must never go on with
/// settings that it didn't make. So nothing at all may be set for longer, and nothing with a name may stay on the server.
const OWN: &str = "set local standard_conforming_strings = on; set local datestyle = 'ISO'; set local intervalstyle = 'postgres'; \
    set local extra_float_digits = 1; set local bytea_output = 'hex'; set local client_min_messages = 'warning'; set local lock_timeout = '10s'; \
    set local synchronize_seqscans = off; set local idle_in_transaction_session_timeout = '10min'";
/// More lines than any plan has.
const MOST_LINES: usize = 1_000_000;
const ONLY_READING: &str = "Only questions that read are answered here";

/// A name in SQL, whatever it holds.
pub fn name(n: &str) -> String {
    format!("\"{}\"", n.replace('"', "\"\""))
}
/// A text in SQL. The backslash has no meaning, because every transaction sets `standard_conforming_strings` before anything else.
pub fn text(t: &str) -> String {
    format!("'{}'", t.replace('\'', "''"))
}

/// What the server said, without the question, because that can hold anything.
pub fn said(e: &::postgres::Error) -> String {
    match e.as_db_error() {
        // A statement with a name is gone, or somebody else's. That only happens where one connection belongs to several programs.
        Some(d) if ["26000", "42P05"].contains(&d.code().code()) => {
            "This address leads to a pooler that mixes up what its programs have prepared. Use the address of the server itself, or a newer pooler".into()
        }
        Some(d) => {
            let more = d.detail().map(|t| format!(" {t}")).unwrap_or_default();
            let hint = d.hint().map(|t| format!(" {t}")).unwrap_or_default();
            format!("PostgreSQL says: {}.{more}{hint}", d.message())
        }
        None => {
            let why = std::error::Error::source(e).map(|s| format!("{e}: {s}")).unwrap_or(e.to_string());
            format!("The connection to PostgreSQL failed: {why}")
        }
    }
}

/// The line for this server in the user's own password file.
fn pass_file(shell: &Vars, host: &str, port: u16, database: &str, user: &str) -> Option<String> {
    let file = shell.get("PGPASSFILE").map(Into::into).or_else(|| shell.get("HOME").map(|h| Path::new(h).join(".pgpass")))?;
    let text = std::fs::read_to_string(file).ok()?;
    text.lines().filter(|l| !l.starts_with('#')).find_map(|l| {
        let part: Vec<&str> = l.splitn(5, ':').collect();
        let fits = |i: usize, v: &str| part.get(i).is_some_and(|p| *p == "*" || *p == v);
        (fits(0, host) && fits(1, &port.to_string()) && fits(2, database) && fits(3, user))
            .then(|| part.get(4).map(|p| p.replace("\\:", ":")))?
    })
}

impl Postgres {
    pub fn connect(address: &Address, way: &Way) -> Result<Postgres> {
        let shell = &way.shell;
        let (user, password) = address.login();
        let set = |n: &str| shell.get(n).filter(|v| !v.is_empty()).cloned();
        let user = user.or_else(|| set("PGUSER")).or_else(|| set("USER")).or_else(|| set("USERNAME")).unwrap_or("postgres".into());
        let database = if address.database.is_empty() { user.clone() } else { address.database.clone() };
        let mut c = Config::new();
        c.user(&user).dbname(&database).application_name("rowcomb").connect_timeout(Duration::from_secs(10));
        // The usual two hours are too long to notice that a server is gone in the middle of an answer.
        c.keepalives_idle(Duration::from_secs(30)).keepalives_interval(Duration::from_secs(10)).keepalives_retries(3);
        let mut encrypted = false;
        let (host, port) = match &address.at {
            At::Host(h, p) if is_this_computer(h) => {
                // `localhost` can be two addresses, and a server may listen on only one of them.
                // The one that answers counts. With both, a wrong password at the first would be reported as nobody at the second.
                let answers = |ip: &str| {
                    ip.parse().is_ok_and(|ip| TcpStream::connect_timeout(&SocketAddr::new(ip, *p), Duration::from_secs(5)).is_ok())
                };
                let place =
                    if h == "localhost" { ["127.0.0.1", "::1"].into_iter().find(|ip| answers(ip)).unwrap_or("127.0.0.1") } else { h };
                c.host(place).port(*p);
                (h.clone(), *p)
            }
            At::Host(h, p) => {
                c.host(h).port(way.at.map_or(*p, |a| a.port()));
                if let Some(a) = way.at {
                    c.hostaddr(a.ip());
                }
                c.ssl_mode(if way.unencrypted { SslMode::Prefer } else { SslMode::Require });
                encrypted = true;
                (h.clone(), *p)
            }
            At::Behind { host, port, .. } => {
                let here = way.at.ok_or("The tunnel isn't open")?;
                c.host(host).hostaddr(here.ip()).port(here.port()).ssl_mode(SslMode::Prefer);
                encrypted = true;
                (host.clone(), *port)
            }
            #[cfg(unix)]
            At::Socket(path) => {
                let usual = ["/var/run/postgresql", "/tmp", "/private/tmp"];
                let found = usual.iter().find(|d| Path::new(d).join(".s.PGSQL.5432").exists()).unwrap_or(&usual[0]);
                c.host_path(if path.is_empty() { found } else { path.as_str() });
                ("localhost".into(), 5432)
            }
            At::Unclear(why) => return Err(why.clone()),
            _ => return Err("This is no address of a server".into()),
        };
        if let Some(p) = password
            .map(|p| p.reveal().to_string())
            .or_else(|| way.password.as_ref().map(|p| p.reveal().to_string()))
            .or_else(|| set("PGPASSWORD"))
            .or_else(|| pass_file(shell, &host, port, &database, &user))
        {
            c.password(p);
        }
        let mut client = if encrypted {
            let roots = address.setting("sslrootcert").filter(|r| r != "system").map(|r| way.folder.join(r));
            let config = crate::tls::config(address, way, roots.as_deref())?;
            c.connect(secure::Secure(config.into())).map_err(|e| {
                let mut refused = way.refused.lock().unwrap();
                if refused.is_none() && std::error::Error::source(&e).is_some_and(|s| s.to_string().contains("does not support TLS")) {
                    *refused = Some(Refused::Unencrypted);
                }
                match &*refused {
                    Some(Refused::Certificate { why, .. }) => format!("Its certificate is refused. {why}"),
                    Some(Refused::Unencrypted) => "It offers no encryption".into(),
                    None => said(&e),
                }
            })?
        } else {
            c.connect(NoTls).map_err(|e| said(&e))?
        };
        let ask = "select current_setting('server_version_num')::int, (select rolsuper from pg_roles where rolname = current_user)";
        let row = client.query_typed_one(ask, &[]).map_err(|e| said(&e))?;
        let (version, all_rights) = (row.get::<_, i32>(0) as u32, row.get(1));
        Ok(Postgres { client, version, all_rights, patience: 30_000, steady: false, open: false, looked_up: false, used_up: false })
    }

    /// Begins something, and says how. What follows comes as another message, because the server reads a message as a whole before it does
    /// the first thing in it.
    fn start(&mut self, how: &str) -> Result<()> {
        self.open = true;
        let begun = self.client.batch_execute(&format!("{how}; {OWN}")).map_err(|e| said(&e));
        if begun.is_err() {
            let _ = self.end("rollback");
        }
        begun
    }
    fn end(&mut self, how: &str) -> Result<()> {
        self.open = false;
        self.client.batch_execute(how).map_err(|e| said(&e))
    }
    /// The same after a question by somebody else. It may have taken a lock that outlives its transaction, and others could wait for that as
    /// long as this connection is kept. Both go as one message, so that no pooler can come in between.
    fn end_question(&mut self) -> Result<()> {
        self.open = false;
        if self.client.is_closed() {
            return Ok(());
        }
        if std::mem::take(&mut self.looked_up) {
            self.used_up = true;
            self.client.batch_execute("rollback; begin transaction read only").map_err(|e| said(&e))?;
            let theirs = "select 'deallocate ' || quote_ident(name) from pg_prepared_statements where name ~ '^s[0-9]+$' and statement ~ 'pg_catalog.pg_(type|enum|attribute)'";
            let names: Vec<String> = self.texts(theirs)?.1.into_iter().filter_map(|r| r[0].clone()).collect();
            self.client.batch_execute(&names.join("; ")).map_err(|e| said(&e))?;
        }
        // Whoever isn't allowed to call this can't be helped, but then the connection has to work all the same.
        let _ = self.client.batch_execute("rollback; select pg_advisory_unlock_all()");
        self.client.batch_execute("").map_err(|e| said(&e))
    }
    /// Our own looking around. Inside of something that has begun, it is a part of that.
    fn looking<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.open {
            return f(self);
        }
        self.start("begin transaction read only")?;
        let done = f(self);
        let left = self.end("rollback");
        done.and_then(|d| left.map(|_| d))
    }

    /// Runs our own SQL and returns every value as text.
    fn texts(&mut self, sql: &str) -> Result<Texts> {
        let (mut columns, mut rows) = (vec![], vec![]);
        for m in self.client.simple_query(sql).map_err(|e| said(&e))? {
            match m {
                SimpleQueryMessage::RowDescription(c) => columns = c.iter().map(|c| c.name().to_string()).collect(),
                SimpleQueryMessage::Row(r) => rows.push((0..r.len()).map(|i| r.get(i).map(String::from)).collect()),
                _ => {}
            }
        }
        Ok((columns, rows))
    }

    pub fn is_closed(&self) -> bool {
        self.used_up || self.client.is_closed()
    }

    /// Something that is different when rows may have changed. It costs the server nothing, and it can be late by a second.
    pub fn pulse(&mut self) -> Result<String> {
        let sql = "select concat_ws(' ', tup_inserted, tup_updated, tup_deleted, (select count(*) from pg_class)) from pg_stat_database where datname = current_database()";
        self.client.query_typed_one(sql, &[]).map(|r| r.get(0)).map_err(|e| said(&e))
    }

    pub fn tables(&mut self) -> Result<Vec<Table>> {
        self.looking(structure::tables)
    }

    /// Everything that can be made again, in an order in which that mostly works.
    pub fn objects(&mut self) -> Result<Vec<Object>> {
        self.looking(structure::objects)
    }

    /// What a row has to fulfil. A condition can end with a comment, so its bracket stands on a line of its own.
    fn wanted(t: &Table, w: &Window) -> Vec<String> {
        let mut wanted: Vec<String> = w.condition().map(|c| format!("(\n{c}\n)")).into_iter().collect();
        if let Some(find) = w.find.as_ref().filter(|f| !f.is_empty()) {
            let like = text(&format!("%{}%", find.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")));
            let any: Vec<_> = t.columns.iter().map(|c| format!("{}::text ilike {like}", name(&c.name))).collect();
            wanted.push(format!("({})", any.join(" or ")));
        }
        wanted
    }

    /// How many rows there are for which that holds.
    pub fn matching(&mut self, t: &Table, w: &Window) -> Result<u64> {
        let (from, wanted) = (format!("{}.{}", name(&t.schema), name(&t.name)), Self::wanted(t, w));
        let condition = if wanted.is_empty() { String::new() } else { format!(" where {}", wanted.join(" and ")) };
        let question = format!("select count(*) from {from}{condition}");
        let rows =
            if w.condition().is_some() { self.question(&question, 1, false)?.rows } else { self.reading(false, |p| p.texts(&question))?.1 };
        rows.first().and_then(|r| r[0].as_ref()?.parse().ok()).ok_or("The database didn't count".into())
    }

    /// The statement for a table without its order and its end. `whole` is for all rows at once, which need no place to go on from.
    fn select(&self, t: &Table, w: &Window, whole: bool) -> Result<Select> {
        let is_table = t.kind == "table";
        // Without a key, the place of a row in the file is the next best thing. It holds until the row changes.
        let by_place = t.key.is_empty() && is_table;
        let key: Vec<String> = if by_place { vec!["ctid".into()] } else { t.key.iter().map(|k| name(k)).collect() };
        let from = format!("{}.{}", name(&t.schema), name(&t.name));
        let mut wanted = Self::wanted(t, w);
        // What has neither a key nor places of its own, such as a view, is counted from the start.
        let counted = t.key.is_empty() && !is_table && w.sort.is_none();
        let kind = |c: &str| t.columns.iter().find(|x| x.name == c).map_or("text".to_string(), |x| x.kind.clone());
        let (up, down) = if w.back { ("<", "desc") } else { (">", "asc") };
        let by_place = by_place && !whole;
        let mut order: Vec<String> = if whole && t.key.is_empty() { vec![] } else { key.iter().map(|k| format!("{k} {down}")).collect() };
        let mut skip = String::new();
        if let Some((column, falling)) = &w.sort {
            if !t.columns.iter().any(|c| c.name == *column) {
                return Err(format!("{} has no column {column}", t.name));
            }
            // Sorted by something else than the key, windows can only be counted. That is slow far down in a large table.
            order.insert(0, format!("{} {}", name(column), if *falling != w.back { "desc nulls last" } else { "asc nulls first" }));
            let n: u64 = w.after.first().and_then(|n| n.parse().ok()).unwrap_or(0);
            skip = format!(" offset {n}");
        } else if !w.after.is_empty() && !counted {
            if w.after.len() != key.len() {
                return Err(format!("The key of {} has {} parts", t.name, key.len()));
            }
            let values: Vec<String> = if by_place {
                vec![format!("{}::tid", text(&w.after[0]))]
            } else {
                t.key.iter().zip(&w.after).map(|(k, v)| format!("{}::{}", text(v), kind(k))).collect()
            };
            wanted.push(format!("({}) {up} ({})", key.join(", "), values.join(", ")));
        }
        let columns: Vec<String> = t.columns.iter().map(|c| name(&c.name)).collect();
        let place = if by_place { ", ctid as rowcomb_place" } else { "" };
        let mut sql = format!("select {}{place} from {from}", columns.join(", "));
        if !wanted.is_empty() {
            sql += &format!(" where {}", wanted.join(" and "));
        }
        Ok(Select { sql, order, skip, counted })
    }
    pub fn rows(&mut self, t: &Table, w: &Window) -> Result<Rows> {
        let Select { mut sql, order, mut skip, counted } = self.select(t, w, false)?;
        if counted {
            // A view has no order. Every window has to read it in the same way, or rows would come twice or never. As a part of its own, it is
            // planned as if all of it were wanted, whichever window is, and only read as far as needed.
            sql = format!(
                "with rowcomb_all as {}({sql}) select * from rowcomb_all",
                if self.version >= 120_000 { "materialized " } else { "" }
            );
        }
        if !order.is_empty() {
            sql += &format!(" order by {}", order.join(", "));
        }
        let (first, most) = if counted { counted_window(w, || self.matching(t, w))? } else { (0, w.limit as u64 + 1) };
        if counted {
            skip = format!(" offset {first}");
        }
        sql += &format!(" limit {most}{skip}");
        // With a condition that somebody has written, all of it is a question, with every protection that questions have.
        self.steady = counted;
        let read = if w.condition().is_some() {
            self.question(&sql, w.limit + 1, false).map(|r| r.rows)
        } else {
            self.reading(false, |p| p.texts(&sql)).map(|r| r.1)
        };
        self.steady = false;
        let mut rows = read?;
        let more = if counted && w.back { first > 0 } else { rows.len() > w.limit };
        rows.truncate(w.limit);
        if counted {
            (first + 1..).zip(&mut rows).for_each(|(n, r)| r.push(Some(n.to_string())));
        } else if w.back {
            rows.reverse();
        }
        Ok(Rows {
            columns: t.columns.iter().map(|c| c.name.clone()).collect(),
            kinds: t.columns.iter().map(|c| c.kind.clone()).collect(),
            rows,
            more,
            cut: false,
        })
    }

    fn all_rows(&mut self, t: &Table, w: &Window, out: &mut Pieces) -> Result<()> {
        let Select { mut sql, order, .. } = self.select(t, &Window { after: vec![], back: false, ..w.clone() }, true)?;
        if !order.is_empty() {
            sql += &format!(" order by {}", order.join(", "));
        }
        let foreign = w.condition().is_some();
        if foreign && self.all_rights {
            return self.with_fewer_rights(&sql, None, &mut |row| out.push(row)).map(drop);
        }
        self.reading(foreign, |p| {
            p.client.execute_typed(&format!("declare rowcomb no scroll cursor for {sql}"), &[]).map_err(|e| said(&e))?;
            p.fetch(|p, many| p.texts(&format!("fetch forward {many} from rowcomb")).map(|r| r.1), &mut |row| out.push(row))
        })
    }
    /// Reads a cursor to its end, always as many rows as fit into little memory.
    fn fetch(&mut self, some: impl Fn(&mut Self, usize) -> Result<Vec<Values>>, take: &mut dyn FnMut(Values) -> Result<()>) -> Result<()> {
        let mut many = 200;
        loop {
            let rows = some(self, many)?;
            let (got, bytes) = (rows.len(), rows.iter().flatten().flatten().map(String::len).sum::<usize>());
            rows.into_iter().try_for_each(&mut *take)?;
            if got < many {
                return Ok(());
            }
            many = ((4 << 20) / (bytes / got).max(1)).clamp(1, 5_000);
        }
    }

    /// Several processes that share a table hand its rows over in another order each time.
    fn alone(&self) -> &'static str {
        if self.steady { "; set local max_parallel_workers_per_gather = 0" } else { "" }
    }
    /// Does something in a transaction that can't write, and always leaves it. `foreign` is a question by somebody else.
    fn reading<T>(&mut self, foreign: bool, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.start(&format!("begin transaction read only; set local statement_timeout = {}{}", self.patience, self.alone()))?;
        let done = f(self);
        let left = if foreign { self.end_question() } else { self.end("rollback") };
        done.and_then(|d| left.map(|_| d))
    }

    /// One question by somebody else. The server keeps it from writing:
    ///
    /// - It runs in a transaction that can't write, and that is always taken back
    /// - It goes to the server as one single statement, so nothing can follow it
    /// - It becomes a cursor, which only a question can be, so `COPY … TO PROGRAM` and `SET` can't be asked at all
    /// - A login with all rights is another matter, see `with_fewer_rights`
    pub fn ask(&mut self, question: &str, limit: usize) -> Result<Rows> {
        self.question(question, limit, true)
    }
    /// `kinds` asks for the types of the columns as well.
    fn question(&mut self, question: &str, limit: usize, kinds: bool) -> Result<Rows> {
        let question = question.trim().trim_end_matches(';').trim_end();
        if question.is_empty() {
            return Err("There is no question".into());
        }
        if self.all_rights {
            let mut rows = vec![];
            let shape = self.with_fewer_rights(question, Some(limit), &mut |row| {
                rows.push(row);
                Ok(())
            })?;
            let more = rows.len() > limit;
            rows.truncate(limit);
            let (columns, kinds) = shape.into_iter().unzip();
            return Ok(Rows { columns, kinds, rows, more, cut: false });
        }
        self.reading(true, |p| {
            // These answer with text and can't be a cursor.
            let first = question.split_whitespace().next().unwrap_or("").to_lowercase();
            if first == "explain" || first == "show" {
                return p.plain(question, limit);
            }
            let kinds = if kinds { p.shape(question)?.into_iter().map(|c| c.1).collect() } else { vec![] };
            p.client.execute_typed(&format!("declare rowcomb no scroll cursor for {question}"), &[]).map_err(|e| match e.code() {
                // The question itself is fine, or its shape wouldn't be known. It only isn't one.
                Some(c) if c.code() == "42601" && !kinds.is_empty() => ONLY_READING.into(),
                _ => said(&e),
            })?;
            let (names, mut rows) = p.texts(&format!("fetch forward {} from rowcomb", limit + 1))?;
            let more = rows.len() > limit;
            rows.truncate(limit);
            Ok(Rows { columns: names, kinds, rows, more, cut: false })
        })
    }

    /// The names and types of the columns. Only the statement as a whole is read for that, and nothing in it is run.
    fn shape(&mut self, question: &str) -> Result<Vec<(String, String)>> {
        let plan = self.client.prepare(question);
        // Types that every server has are known without a look.
        self.looked_up |= plan.as_ref().map_or(true, |p| p.columns().iter().any(|c| Type::from_oid(c.type_().oid()).is_none()));
        let plan = plan.map_err(|e| said(&e))?;
        Ok(plan.columns().iter().map(|c| (c.name().to_string(), c.type_().name().to_string())).collect())
    }
    /// For `show` and `explain`, which can't be a cursor.
    fn plain(&mut self, question: &str, limit: usize) -> Result<Rows> {
        // This refuses several statements in one text.
        self.client.prepare(question).map_err(|e| said(&e))?;
        let (columns, mut rows) = self.texts(question)?;
        let more = rows.len() > limit;
        rows.truncate(limit);
        Ok(Rows { kinds: vec!["text".into(); columns.len()], columns, rows, more, cut: false })
    }

    /// A login with all rights could do more than read even in a transaction that can't write, for example keep the server's log for ever or
    /// read its files. Giving the rights up with `set role` isn't enough, because a question can take them back. So it runs in a function
    /// that belongs to somebody who may only read, and there PostgreSQL lets nobody change the role. That somebody sees every row, also
    /// where policies hide some from others. Neither the function nor the role ever becomes final, so nobody else gets to see them.
    ///
    /// Without a limit, all rows are taken, and otherwise one more. Returns the names and the types of the columns.
    fn with_fewer_rights(
        &mut self,
        question: &str,
        limit: Option<usize>,
        take: &mut dyn FnMut(Values) -> Result<()>,
    ) -> Result<Vec<(String, String)>> {
        const LESS: &str = "Use a login with fewer rights for questions";
        if self.version < 140_000 {
            return Err(format!("This login may do everything, and PostgreSQL can only give that up since version 14. {LESS}"));
        }
        let sql = "select string_agg(name, ', ') from (select extname::text name from pg_extension where extname in ('dblink', 'postgres_fdw', 'file_fdw', 'adminpack') \
            union select lanname::text from pg_language where not lanpltrusted and lanname not in ('internal', 'c')) x";
        let found: Option<String> = self.client.query_typed_one(sql, &[]).map_err(|e| said(&e))?.get(0);
        if let Some(found) = found {
            return Err(format!(
                "This login may do everything, and this database has {found}, which can write past every protection. {LESS}"
            ));
        }
        let first = question.split_whitespace().next().unwrap_or("").to_lowercase();
        let down = "set local role pg_read_all_data";
        // First only its shape. This also makes sure that it is one single statement.
        let shape = self.reading(true, |p| {
            p.client.batch_execute(down).map_err(|e| said(&e))?;
            if first == "show" {
                return p.plain(question, limit.unwrap_or(MOST_LINES)).map(Err);
            }
            p.shape(question).map(Ok)
        })?;
        let shape = match shape {
            Ok(shape) => shape,
            Err(done) => {
                done.rows.into_iter().try_for_each(&mut *take)?;
                return Ok(done.columns.into_iter().zip(done.kinds).collect());
            }
        };
        let (language, body) = if first == "explain" {
            let each = "return next array[r.\"QUERY PLAN\"::text]";
            ("plpgsql", format!("declare r record; begin for r in execute {} loop {each}; end loop; end", text(question)))
        } else {
            // As the server itself would write each value.
            let one = |(i, (_, kind)): (usize, &(String, String))| match kind.as_str() {
                "bool" => format!("case when c{i} then 't' when not c{i} then 'f' end"),
                "bpchar" | "inet" => format!("case when c{i} is not null then format('%s', c{i}) end"),
                _ => format!("c{i}::text"),
            };
            let values: Vec<String> = shape.iter().enumerate().map(one).collect();
            let names: Vec<String> = (0..shape.len()).map(|i| format!("c{i}")).collect();
            let names = if names.is_empty() { String::new() } else { format!("({})", names.join(", ")) };
            // The question can end with a comment, so the bracket stands on a line of its own.
            let end = limit.map(|l| format!(" limit {}", l + 1)).unwrap_or_default();
            ("sql", format!("select array[{}]::text[] from (\n{question}\n) x{names}{end}", values.join(", ")))
        };
        // Two of them at the same time must not have the same name.
        let reader = format!("rowcomb_reader_{}_{}", std::process::id(), READER.fetch_add(1, Relaxed));
        self.start(&format!("begin transaction read write; set local statement_timeout = {}{}", self.patience, self.alone()))?;
        let make = format!(
            "set local check_function_bodies = off;
             create role {reader} nologin bypassrls; grant pg_read_all_data to {reader};
             create function pg_temp.rowcomb_question() returns setof text[] language {language} security definer as {};
             alter function pg_temp.rowcomb_question() owner to {reader}; set transaction read only; set local role {reader}",
            text(&body)
        );
        let done = self
            .client
            .batch_execute(&make)
            .map_err(|e| format!("This login may do everything, and couldn't give that up. {LESS}. {}", said(&e)))
            .and_then(|_| {
                let declare = "declare rowcomb no scroll cursor for select * from pg_temp.rowcomb_question()";
                self.client.batch_execute(declare).map_err(|e| said(&e))?;
                let some = |p: &mut Self, many: usize| {
                    let rows = p.client.query_typed(&format!("fetch forward {many} from rowcomb"), &[]).map_err(|e| match e.code() {
                        Some(c) if c.code() == "42601" => ONLY_READING.into(),
                        _ => said(&e),
                    })?;
                    Ok(rows.iter().map(|r| r.get(0)).collect())
                };
                self.fetch(some, take)
            });
        self.end_question()?;
        done?;
        // `show` and `explain` only give text.
        Ok(if first == "explain" { shape.into_iter().take(1).map(|(n, _)| (n, "text".into())).collect() } else { shape })
    }
}

impl Driver for Postgres {
    fn bring(&mut self, t: &Table, columns: &[String], next: Next) -> Result<u64> {
        edit::check(t, &[])?;
        let full = format!("{}.{}", name(&t.schema), name(&t.name));
        let into = format!("insert into {full} ({})", columns.iter().map(|c| name(c)).collect::<Vec<_>>().join(", "));
        self.start("begin")?;
        self.client.batch_execute("savepoint rowcomb").map_err(|e| said(&e))?;
        // A number that counts up by itself can be given all the same, or rows couldn't come back with their keys.
        let done = edit::many(
            self,
            (&into, "overriding system value"),
            next,
            &|_, v| v.as_ref().map_or("null".into(), |v| text(v)),
            |p, sql| {
                let done = p.client.simple_query(&format!("{sql}; release savepoint rowcomb; savepoint rowcomb")).map_err(|e| said(&e))?;
                Ok(done.iter().map(|m| if let SimpleQueryMessage::CommandComplete(n) = m { *n } else { 0 }).sum())
            },
            |p| p.client.batch_execute("rollback to savepoint rowcomb").map_err(|e| said(&e)),
        );
        let done = done.and_then(|n| {
            // Whoever counts on has to begin after the largest.
            for c in columns {
                let ask = format!("select pg_get_serial_sequence({}, {})", text(&full), text(c));
                if let Some(s) = self.texts(&ask)?.1.first().and_then(|r| r[0].clone()) {
                    let on = format!(
                        "select setval({}, greatest((select max({}) from {full}), (select last_value from {s})))",
                        text(&s),
                        name(c)
                    );
                    self.texts(&on)?;
                }
            }
            Ok(n)
        });
        self.end(if done.is_ok() { "commit" } else { "rollback" })?;
        done
    }
    fn choices(&mut self, t: &Table) -> Result<Vec<(String, Vec<String>)>> {
        let sql = "select a.attname::text, array_agg(e.enumlabel::text order by e.enumsortorder) from pg_attribute a join pg_type t on t.oid = a.atttypid
            join pg_enum e on e.enumtypid = case t.typtype when 'd' then t.typbasetype else t.oid end
            where a.attrelid = to_regclass($1) and a.attnum > 0 and not a.attisdropped group by 1";
        let full = format!("{}.{}", name(&t.schema), name(&t.name));
        let all = self.client.query_typed(sql, &[(&full, Type::TEXT)]).map_err(|e| said(&e))?;
        Ok(all.iter().map(|r| (r.get(0), r.get(1))).collect())
    }
    fn plan(&mut self, question: &str, run: bool) -> Result<Plan> {
        let question = question.trim().trim_end_matches(';');
        let r = self.ask(&format!("explain (format json{}) {question}", if run { ", analyze" } else { "" }), MOST_LINES)?;
        plan::postgres(&r.rows.iter().filter_map(|r| r[0].clone()).collect::<Vec<_>>().join("\n"))
    }
    fn server(&mut self) -> Result<String> {
        // Others that speak this language say here who they are.
        let (_, rows) = self.looking(|p| p.texts("select version()"))?;
        let all = rows.first().and_then(|r| r[0].clone()).unwrap_or_default();
        Ok(all.split([',', '(']).next().unwrap_or("").split(" on ").next().unwrap_or("").trim().to_string())
    }
    fn rights(&mut self, _: &[Table]) -> Result<Option<Rights>> {
        let sql = "select current_user, count(*), count(*) filter (where use and has_table_privilege(oid, 'select')),
                count(*) filter (where use and has_table_privilege(oid, 'insert, update, delete, truncate'))
            from (select c.oid, has_schema_privilege(n.oid, 'usage') use from pg_class c join pg_namespace n on n.oid = c.relnamespace
                where c.relkind in ('r', 'p', 'f') and not c.relispartition and n.nspname !~ '^pg_' and n.nspname <> 'information_schema') t";
        let (_, rows) = self.looking(|p| p.texts(sql))?;
        let n = |i: usize| rows[0][i].as_ref().and_then(|v| v.parse().ok()).unwrap_or(0);
        Ok(Some(Rights { login: rows[0][0].clone(), all: self.all_rights, tables: n(1), reads: n(2), changes: n(3) }))
    }
    fn rows(&mut self, t: &Table, w: &Window) -> Result<Rows> {
        Postgres::rows(self, t, w)
    }
    fn stream(&mut self, t: &Table, w: &Window, each: Piece) -> Result<()> {
        let mut out = Pieces::new(t, each);
        let patience = std::mem::replace(&mut self.patience, HOURS.as_millis() as u32);
        let done = self.all_rows(t, w, &mut out);
        self.patience = patience;
        done.and_then(|()| out.end())
    }
    fn matching(&mut self, t: &Table, w: &Window) -> Result<u64> {
        Postgres::matching(self, t, w)
    }
    fn ask(&mut self, question: &str, limit: usize) -> Result<Rows> {
        Postgres::ask(self, question, limit)
    }
    fn change(&mut self, t: &Table, edits: &[Edit]) -> Result<()> {
        edit::check(t, edits)?;
        let kind = |c: &str| t.columns.iter().find(|x| x.name == c).map_or("text".to_string(), |x| x.kind.clone());
        let full = format!("{}.{}", name(&t.schema), name(&t.name));
        self.start("begin")?;
        for e in edits {
            // A new value has no type of its own, so the table decides whether it fits. With one, PostgreSQL would cut off what is too long.
            let mut value = |c: &str, v: &Option<String>, new: bool| match v {
                None => "null".to_string(),
                Some(v) if new => text(v),
                Some(v) => format!("{}::{}", text(v), kind(c)),
            };
            // As text, because some types can't be compared, and because the text is what the person saw.
            let same = |c: &str, v: String| format!("{}::text is not distinct from ({v})::text", name(c));
            let sql = edit::sql(t, e, &full, &|c| name(c), &mut value, &same);
            let done = self
                .client
                .execute(&sql, &[])
                .map_err(|e| said(&e))
                .and_then(|n| if n == 1 { Ok(()) } else { Err(edit::NOT_THE_SAME.into()) });
            if done.is_err() {
                self.end("rollback")?;
                return done;
            }
        }
        self.end("commit")
    }
    /// It goes to the server as one single statement, so a `commit` can't follow it and make a try final.
    fn run_one(&mut self, statement: &str, how: Run) -> Result<Option<u64>> {
        self.start("begin")?;
        let done = self.client.execute_typed(statement.trim().trim_end_matches(';'), &[]).map_err(|e| said(&e));
        let good = match (&done, how) {
            (Ok(n), Run::Write(Some(seen))) if *n != seen => Err(edit::other_number(seen, *n)),
            (Ok(_), Run::Write(_)) => Ok(true),
            _ => Ok(false),
        };
        self.end(if good == Ok(true) { "commit" } else { "rollback" })?;
        good?;
        done.map(|n| edit::is_about_rows(statement).then_some(n))
    }
    fn pulse(&mut self) -> Result<String> {
        Postgres::pulse(self)
    }
    fn is_closed(&self) -> bool {
        Postgres::is_closed(self)
    }
}
