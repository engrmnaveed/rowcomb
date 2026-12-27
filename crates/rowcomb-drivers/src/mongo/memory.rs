//! What the memory needs from MongoDB.
//!
//! Servers that form a group, also a group of one, can show everything as it was at one moment and write many documents in one step. A server
//! that runs alone can do neither. There each document is only written over if it is still what was compared, and [`Keep::caveat`] says that
//! a failure on the way leaves this half done.
//!
//! A whole collection is never emptied. It is built beside the old one, and then takes its place in one step.
use super::{
    MOST, Moment, Mongo,
    bson::{self, Bson, Doc, at},
    code, fields, good, is, list, of,
    text::{self, call, json, quoted, uncell},
    told,
};
use crate::{Back, Column, Counter, Feed, How, Keep, Object, Result, Run, Scope, Table, Take, lines};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

const CHANGED: &str = "Somebody changed something since you looked, so nothing was rolled back. Look at the changes again";

fn short(t: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}
fn bytes_of(d: &Doc) -> Vec<u8> {
    let mut out = vec![];
    bson::write(d, &mut out);
    out
}

/// A document from its id and everything else.
pub(super) fn joined(id: &Bson, rest: &Bson) -> Bson {
    match rest {
        Bson::Doc(d) => Bson::Doc(std::iter::once(("_id".to_string(), id.clone())).chain(d.iter().cloned()).collect()),
        Bson::Raw(3, b) => {
            let mut out = vec![];
            let from = bson::begin(&mut out);
            bson::element("_id", id, &mut out);
            out.extend_from_slice(&b[4..b.len() - 1]);
            bson::end(from, &mut out);
            Bson::Raw(3, out)
        }
        other => fields!("_id" => id.clone(), "document" => other.clone()).into(),
    }
}
/// The id of a document as a cell, and its whole line.
fn line_of(d: &[u8]) -> Result<(String, Vec<u8>)> {
    let (id, rest) = text::parted(d).ok_or("One of its documents has an _id that can't be read, so this collection can't be remembered")?;
    let mut line = Vec::with_capacity(id.len() + rest.len() + 16);
    lines::push(&mut line, id.as_bytes());
    line.push(b'\t');
    lines::push(&mut line, rest.as_bytes());
    Ok((id, line))
}
/// A document from a line of the checkpoint.
fn made(line: &[u8]) -> Result<Bson> {
    match &lines::texts(line)[..] {
        [Some(id), Some(rest)] => Ok(joined(&uncell(id)?, &text::read(rest)?)),
        _ => Err("A document in the checkpoint can't be read".into()),
    }
}
fn key_of(line: &[u8]) -> Result<(String, Bson)> {
    let id = lines::texts(line).into_iter().next().flatten().ok_or("A document in the checkpoint has no _id")?;
    let v = uncell(&id)?;
    Ok((id, v))
}

/// Collects documents and sends many of them at once.
struct Filling<'a> {
    name: &'a str,
    all: Vec<Bson>,
    size: usize,
    /// Into a collection that is still being built, which nobody misses if it fails.
    beside: bool,
}
impl Filling<'_> {
    fn new(name: &str) -> Filling<'_> {
        Filling { name, all: vec![], size: 0, beside: false }
    }
    fn add(&mut self, m: &mut Mongo, line: &[u8]) -> Result<()> {
        // What is one line as text is never much larger as bytes.
        let more = line.len() * 2;
        if self.size + more > MOST || self.all.len() >= 2000 {
            self.send(m)?;
        }
        self.size += more;
        self.all.push(made(line)?);
        Ok(())
    }
    fn send(&mut self, m: &mut Mongo) -> Result<()> {
        if self.all.is_empty() {
            return Ok(());
        }
        let many = self.all.len() as i64;
        // A document that was there before a rule for documents was made comes back all the same.
        let mut c = fields!("insert" => self.name, "documents" => std::mem::take(&mut self.all), "bypassDocumentValidation" => true);
        self.size = 0;
        m.within(&mut c);
        let db = m.db.clone();
        let said = m.send_raw(&db, c)?;
        let n = at(&said, "n").and_then(Bson::number).unwrap_or(0);
        // Those in front of the first one that is refused are there already.
        m.half |= n > 0 && m.step.is_none() && !self.beside;
        good(said)?;
        if n == many { Ok(()) } else { Err(CHANGED.into()) }
    }
}

impl Mongo {
    /// What there is besides the server's own: its name, what it is, and how it was made.
    fn listed(&mut self) -> Result<Vec<(String, String, Doc)>> {
        let mut all = vec![];
        let mut said =
            self.run(fields!("listCollections" => 1, "authorizedCollections" => true, "cursor" => fields!("batchSize" => 10_000)))?;
        loop {
            let Some(Bson::Doc(c)) = at(&said, "cursor").cloned() else { return Err("The server lists no collections".into()) };
            for d in ["firstBatch", "nextBatch"]
                .iter()
                .filter_map(|b| at(&c, b))
                .filter_map(|b| if let Bson::List(l) = b { Some(l) } else { None })
                .flatten()
            {
                let text = |n: &str| of(d, n).and_then(|v| v.str().map(String::from)).unwrap_or_default();
                let options = of(d, "options").and_then(|o| o.doc().cloned()).unwrap_or_default();
                if !text("name").starts_with("system.") {
                    all.push((text("name"), text("type"), options));
                }
            }
            match at(&c, "id").and_then(Bson::number) {
                Some(id) if id != 0 => said = self.run(fields!("getMore" => Bson::Long(id), "collection" => "$cmd.listCollections"))?,
                _ => break,
            }
        }
        all.sort_by(|a, b| a.0.cmp(&b.0));
        let capped = |c: &&(String, String, Doc)| at(&c.2, "capped") == Some(&Bson::Bool(true));
        self.capped = all.iter().filter(capped).map(|c| c.0.clone()).collect();
        Ok(all)
    }

    fn make(&mut self, o: &Object) -> Result<()> {
        self.writing(&call(&o.sql)?, Run::Write(None)).map(|_| ())
    }

    /// Builds a collection as it was, under another name.
    fn build(&mut self, t: &Table, was: &[Object], feed: Feed) -> Result<String> {
        let name = format!("rowcomb_back_{}", &text::hex(&text::new_id())[8..]);
        let done = (|| {
            let own = was
                .iter()
                .find(|o| o.kind == "table" && o.name == t.name)
                .ok_or("The checkpoint doesn't say how this collection was made")?;
            let mut how = call(&own.sql)?;
            how.steps[0].1[0] = name.as_str().into();
            self.writing(&how, Run::Write(None))?;
            let mut to = Filling { beside: true, ..Filling::new(&name) };
            feed(t, &mut |line| to.add(self, line))?;
            to.send(self)?;
            for o in was.iter().filter(|o| o.of.as_ref() == Some(&t.name)) {
                let mut how = call(&o.sql)?;
                how.of = Some(name.clone());
                self.writing(&how, Run::Write(None))?;
            }
            Ok(())
        })();
        match done {
            Ok(()) => Ok(name),
            Err(why) => {
                let _ = self.run(fields!("drop" => name.as_str()));
                Err(why)
            }
        }
    }

    /// Whether every document of a collection is still what was compared.
    fn is_as_seen(&mut self, name: &str) -> Result<bool> {
        // One that wasn't compared wasn't there, so somebody has made it since.
        let Some(mut left) = self.seen.as_ref().and_then(|s| s.get(name)).cloned() else { return Ok(false) };
        let mut same = true;
        self.raw_documents(fields!("find" => name), &mut |d| {
            let (id, line) = line_of(d)?;
            same = left.remove(&short(id.as_bytes())) == Some(short(&line));
            Ok(!same)
        })?;
        Ok(same && left.is_empty())
    }

    /// Several writes at once, each only if its document is still the same. Says which of them have to go first and come back as new ones.
    fn swap_all(&mut self, name: &str, all: &[(Bson, Option<Bson>)]) -> Result<Vec<usize>> {
        let mut twice = vec![];
        let mut from = 0;
        while from < all.len() {
            let (mut some, mut size, mut to) = (vec![], 0, from);
            while to < all.len() && to - from < 500 {
                let (was, now) = &all[to];
                let one = |d: &Bson| bytes_of(&fields!("" => d.clone())).len();
                let (a, b) = (one(was), now.as_ref().map_or(0, one));
                if to > from && size + a + b > MOST {
                    break;
                }
                size += a + b;
                let mut which = fields!("_id" => fields!("$eq" => of(was, "_id").unwrap_or(Bson::Null)));
                if a + b < MOST {
                    which.push(("$expr".into(), is(was)));
                }
                some.push(Bson::Doc(match now {
                    Some(now) => fields!("q" => which, "u" => list([fields!("$replaceWith" => fields!("$literal" => now.clone()))])),
                    None => fields!("q" => which, "limit" => 1),
                }));
                to += 1;
            }
            // Those that change and those that go are never in one list.
            let command = if all[from].1.is_some() {
                fields!("update" => name, "updates" => some, "ordered" => false, "bypassDocumentValidation" => true)
            } else {
                fields!("delete" => name, "deletes" => some, "ordered" => false)
            };
            let db = self.db.clone();
            let said = self.send_raw(&db, command)?;
            let mut done = at(&said, "n").and_then(Bson::number).unwrap_or(0) as usize;
            if let Some(Bson::List(errors)) = at(&said, "writeErrors") {
                for e in errors {
                    // The value is there already, or the document has a field with a $, which old servers only take in a new one.
                    if !matches!(of(e, "code").and_then(|c| c.number()), Some(11000 | 52)) {
                        let why = of(e, "errmsg").and_then(|m| m.str().map(|m| m.trim_end_matches('.').to_string()));
                        return Err(why.unwrap_or("The server refused to write".into()));
                    }
                    twice.push(from + of(e, "index").and_then(|i| i.number()).unwrap_or(0) as usize);
                    done += 1;
                }
            }
            self.half = true;
            if done != to - from {
                return Err(CHANGED.into());
            }
            from = to;
        }
        Ok(twice)
    }

    /// The documents behind some keys as they are now. If one is gone or isn't what was compared, somebody was quicker.
    fn as_seen(&mut self, name: &str, keys: &[(String, Bson)]) -> Result<HashMap<String, Bson>> {
        let mut found = HashMap::new();
        for some in keys.chunks(500) {
            let ids: Vec<Bson> = some.iter().map(|k| k.1.clone()).collect();
            let seen = self.seen.take();
            let done = self.raw_documents(fields!("find" => name, "filter" => fields!("_id" => fields!("$in" => ids))), &mut |d| {
                let (id, line) = line_of(d)?;
                if let Some(seen) = seen.as_ref().and_then(|s| s.get(name))
                    && seen.get(&short(id.as_bytes())) != Some(&short(&line))
                {
                    return Err(CHANGED.into());
                }
                found.insert(id, bson::read(d).map_err(|_| "A document can't be read")?);
                Ok(false)
            });
            self.seen = seen;
            done?;
        }
        if found.len() == keys.len() { Ok(found) } else { Err(CHANGED.into()) }
    }

    /// Puts single documents back on a server that can't do it in one step.
    fn one_by_one(&mut self, b: &Back) -> Result<()> {
        let How::Rows { remove, change, add } = &b.how else { return Ok(()) };
        let name = b.table.name.as_str();
        let keys = |all: &[Vec<u8>]| all.iter().map(|l| key_of(l)).collect::<Result<Vec<_>>>();
        let gone: Vec<(Bson, Option<Bson>)> = self.as_seen(name, &keys(remove)?)?.into_values().map(|d| (d, None)).collect();
        let ids = keys(change)?;
        let mut there = self.as_seen(name, &ids)?;
        let mut pairs = vec![];
        for (l, (id, _)) in change.iter().zip(&ids) {
            pairs.push((there.remove(id).ok_or(CHANGED)?, Some(made(l)?)));
        }
        drop(there);
        self.swap_all(name, &gone)?;
        // Two documents that have changed places can't pass each other where a value may be there once. Those go first, and come back.
        let twice = self.swap_all(name, &pairs)?;
        let stuck: Vec<(Bson, Option<Bson>)> = twice.iter().map(|i| (pairs[*i].0.clone(), None)).collect();
        self.swap_all(name, &stuck)?;
        let mut to = Filling::new(name);
        for l in twice.iter().map(|i| &change[*i]).chain(add) {
            to.add(self, l)?;
        }
        to.send(self)
    }

    /// Puts single documents back inside of the step that has begun.
    fn at_once(&mut self, b: &Back) -> Result<()> {
        let How::Rows { remove, change, add } = &b.how else { return Ok(()) };
        // All of them go before the first one comes back. So it doesn't matter if two have changed places.
        let ids = remove.iter().chain(change).map(|l| key_of(l).map(|k| k.1)).collect::<Result<Vec<_>>>()?;
        for some in ids.chunks(1000) {
            let which = fields!("_id" => fields!("$in" => some.to_vec()));
            let n = self.write(fields!("delete" => b.table.name.as_str(), "deletes" => list([fields!("q" => which, "limit" => 0)])))?;
            if n != some.len() as u64 {
                return Err(CHANGED.into());
            }
        }
        let mut to = Filling::new(&b.table.name);
        change.iter().chain(add).try_for_each(|l| to.add(self, l))?;
        to.send(self)
    }

    fn back(&mut self, plan: &[Back], tables: &[Table], was: &[Object], scope: Scope, feed: Feed) -> Result<Vec<Table>> {
        let now = self.objects()?;
        let planned: Vec<&str> = plan.iter().map(|b| b.table.name.as_str()).collect();
        let mine = |o: &Object| match scope {
            Scope::Everything => true,
            Scope::Table => o.of.as_ref().or((o.kind == "table").then_some(&o.name)).is_some_and(|n| planned.contains(&n.as_str())),
            Scope::Rows => false,
        };
        let mut again: Vec<Table> = plan.iter().filter(|b| matches!(b.how, How::Whole { .. })).map(|b| b.table.clone()).collect();
        let mut extra = vec![];
        // Collections of a fixed size keep their documents in the order in which they came, and nobody may write to them inside of a step.
        let sizes = self.capped.clone();
        let capped = |t: &Table| sizes.contains(&t.name);
        let any_capped = plan.iter().any(|b| capped(&b.table));
        if scope != Scope::Rows {
            again.extend(plan.iter().map(|b| &b.table).filter(|t| capped(t) && !again.contains(t)).cloned().collect::<Vec<_>>());
            for t in tables.iter().filter(|t| scope == Scope::Everything || planned.contains(&t.name.as_str())) {
                let own = |all: &[Object]| all.iter().find(|o| o.kind == "table" && o.name == t.name).map(|o| o.sql.clone());
                if !again.contains(t) && own(&now) != own(was) {
                    extra.push(t.clone());
                    again.push(t.clone());
                }
            }
        }
        let made = |o: &Object| again.iter().any(|t| o.of.as_ref() == Some(&t.name) || o.kind == "table" && o.name == t.name);
        let later: Vec<&Object> = now.iter().filter(|o| mine(o) && !was.contains(o) && !made(o)).collect();
        let missing: Vec<&Object> = was.iter().filter(|o| mine(o) && !now.contains(o) && !made(o)).collect();
        if self.step.is_some() && again.is_empty() && later.is_empty() && missing.is_empty() && !any_capped {
            plan.iter().try_for_each(|b| self.at_once(b))?;
            return Ok(extra);
        }

        let there = |name: &str| now.iter().any(|o| o.kind == "table" && o.name == name);
        // From here on, every step is final. The new collections are built first, and until they take their places nothing is different.
        self.end_step(false)?;
        let mut built = vec![];
        let ready = again.iter().try_for_each(|t| {
            built.push(self.build(t, was, feed)?);
            Ok(())
        });
        let ready: Result<()> = ready.and_then(|()| {
            for t in &again {
                if there(&t.name) && !self.is_as_seen(&t.name)? {
                    return Err(CHANGED.into());
                }
            }
            Ok(())
        });
        let done = ready.and_then(|()| {
            // What stands in the way goes first: views, then indexes, then collections.
            for kind in ["view", "index", "table"] {
                for o in later.iter().filter(|o| o.kind == kind) {
                    self.half = true;
                    match (&o.of, o.name.split_once(' ')) {
                        (Some(t), _) => {
                            let index = o.name[t.len() + 1..].to_string();
                            self.run(fields!("dropIndexes" => t.as_str(), "index" => index.as_str()))?;
                        }
                        _ => drop(self.run(fields!("drop" => o.name.as_str()))?),
                    }
                }
            }
            // If there is one by now that wasn't there, this fails, and nothing of it is lost.
            for (t, from) in again.iter().zip(&built) {
                self.half = true;
                let full = |n: &str| format!("{}.{n}", self.db);
                let (from, to) = (full(from), full(&t.name));
                self.send("admin", fields!("renameCollection" => from.as_str(), "to" => to.as_str(), "dropTarget" => there(&t.name)))?;
            }
            plan.iter().filter(|b| !again.contains(&b.table)).try_for_each(|b| self.one_by_one(b))?;
            for kind in ["table", "index", "view"] {
                for o in missing.iter().filter(|o| o.kind == kind) {
                    self.half = true;
                    self.make(o)?;
                }
            }
            Ok(extra)
        });
        if done.is_err() {
            for n in &built {
                // Those that have taken their place already aren't there under this name any more.
                let _ = self.run(fields!("drop" => n.as_str()));
            }
        }
        done
    }
}

impl Keep for Mongo {
    fn identity(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
    fn tables(&mut self) -> Result<Vec<Table>> {
        let all = self.listed().map_err(told)?;
        let holds = |k: &str| k == "collection" || k == "timeseries";
        let db = self.db.clone();
        let ask: Vec<(&str, Doc)> = all
            .iter()
            .filter(|c| holds(&c.1))
            .map(|c| {
                let stats = fields!("$collStats" => fields!("storageStats" => fields!()));
                (db.as_str(), fields!("aggregate" => c.0.as_str(), "pipeline" => list([stats]), "cursor" => fields!()))
            })
            .collect();
        let mut stats = vec![];
        for some in ask.chunks(100) {
            stats.extend(self.send_all(some.to_vec())?);
        }
        let mut stats = stats.into_iter();
        let column =
            |name: &str, kind: &str| Column { name: name.into(), kind: kind.into(), nullable: false, default: None, generated: false };
        let one = |(name, kind, _): (String, String, Doc)| {
            // On several servers together, each one has a part.
            let parts = match holds(&kind).then(|| stats.next()).flatten() {
                Some(Ok(d)) => {
                    at(&d, "cursor").and_then(|c| of(c, "firstBatch")).and_then(|b| if let Bson::List(l) = b { Some(l) } else { None })
                }
                _ => None,
            };
            let sum = |n: &str| parts.as_ref().map(|p| p.iter().filter_map(|s| of(&of(s, "storageStats")?, n)?.number()).sum::<i64>());
            let kind = if kind == "timeseries" { "time series".to_string() } else { kind };
            Table {
                schema: String::new(),
                name,
                columns: vec![column("_id", "id"), column("document", "object")],
                key: vec!["_id".into()],
                links: vec![],
                // A time series is stored in another form, and that one is what the server counts.
                rows: if kind == "time series" { None } else { sum("count") },
                kind,
                bytes: sum("size").unwrap_or(0),
            }
        };
        Ok(all.into_iter().map(one).collect())
    }

    /// Every one of them is written as the command that makes it again, which also works in `mongosh`.
    fn objects(&mut self) -> Result<Vec<Object>> {
        let (mut all, mut held) = (vec![], vec![]);
        for (name, kind, options) in self.listed().map_err(told)? {
            let but = |leave: &[&str]| -> Doc { options.iter().filter(|o| !leave.contains(&o.0.as_str())).cloned().collect() };
            let end = |d: Doc| if d.is_empty() { String::new() } else { format!(", {}", json(&d.into())) };
            match kind.as_str() {
                "collection" => {
                    let sql = format!("db.createCollection({}{})", quoted(&name), end(but(&[])));
                    all.push(Object { kind: "table".into(), name: name.clone(), of: None, sql });
                    held.push(name);
                }
                "view" => {
                    let on = at(&options, "viewOn").map_or(String::new(), json);
                    let stages = at(&options, "pipeline").map_or("[]".into(), json);
                    let sql = format!("db.createView({}, {on}, {stages}{})", quoted(&name), end(but(&["viewOn", "pipeline"])));
                    all.push(Object { kind: "view".into(), name, of: None, sql });
                }
                _ => {}
            }
        }
        let db = self.db.clone();
        for some in held.chunks(100) {
            let ask = some
                .iter()
                .map(|n| (db.as_str(), fields!("listIndexes" => n.as_str(), "cursor" => fields!("batchSize" => 1000))))
                .collect();
            for (name, said) in some.iter().zip(self.send_all(ask)?) {
                let said = said.map_err(told)?;
                let Some(Bson::List(found)) = at(&said, "cursor").and_then(|c| of(c, "firstBatch")) else { continue };
                for i in found.iter().filter_map(Bson::doc) {
                    let own = at(i, "name").and_then(Bson::str).unwrap_or("");
                    if own == "_id_" || at(i, "clustered").is_some() {
                        continue;
                    }
                    let key = at(i, "key").map_or("{}".into(), json);
                    let more: Doc =
                        i.iter().filter(|p| p.0 != "key" && p.0 != "ns" && !(p.0 == "v" && p.1 == Bson::Int(2))).cloned().collect();
                    let sql = format!("db.getCollection({}).createIndex({key}, {})", quoted(name), json(&more.into()));
                    all.push(Object { kind: "index".into(), name: format!("{name} {own}"), of: Some(name.clone()), sql });
                }
            }
        }
        Ok(all)
    }
    fn counters(&mut self) -> Result<Vec<Counter>> {
        Ok(vec![])
    }
    fn hold_still(&mut self) -> Result<()> {
        self.moment = (self.set && self.level >= 13).then_some(Moment::Open);
        Ok(())
    }
    fn rest(&mut self) -> Result<()> {
        (self.half, self.moment, self.seen) = (false, None, None);
        self.end_step(false).map_err(told)
    }
    fn mark(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
    fn sign(&mut self, _: &Table) -> Result<String> {
        Ok(String::new())
    }
    fn count(&mut self, t: &Table, _: Option<&str>) -> Result<(u64, u64)> {
        let said = self.run(fields!("count" => t.name.as_str())).map_err(told)?;
        Ok((at(&said, "n").and_then(Bson::number).unwrap_or(0) as u64, 0))
    }
    fn lines(&mut self, t: &Table, columns: &[&str], _: Option<&str>, take: Take) -> Result<()> {
        let both = columns.contains(&"document");
        let mut c = fields!("find" => t.name.as_str());
        if !both {
            c.push(("projection".into(), fields!("_id" => 1).into()));
        }
        let mut seen = self.seen.take();
        let mut own = (both && seen.is_some()).then(HashMap::new);
        let done = self.raw_documents(c, &mut |d| {
            let (id, line) = line_of(d)?;
            if let Some(own) = &mut own {
                own.insert(short(id.as_bytes()), short(&line));
            }
            match both {
                true => take(&line)?,
                false => take(&lines::join([Some(id.as_bytes())]))?,
            }
            Ok(false)
        });
        // Only what was compared counts, and not what is read again after it was put back.
        if let (Some(seen), Some(own)) = (&mut seen, own) {
            seen.entry(t.name.clone()).or_insert(own);
        }
        self.seen = seen;
        done.map_err(told)
    }

    fn caveat(&mut self, structure: bool, _: &[String]) -> Result<Option<String>> {
        let why = match () {
            _ if structure => "MongoDB makes a change of structure final at once",
            _ if !self.set => "This MongoDB runs alone and not as a replica set, so it can't write several documents in one step",
            _ => return Ok(None),
        };
        Ok(Some(format!("{why}. So if something fails on the way, this is left half done, and the checkpoint of now is the way back")))
    }
    fn is_half_done(&self) -> bool {
        self.half
    }

    fn begin(&mut self, _: &[Table]) -> Result<()> {
        (self.half, self.moment, self.seen) = (false, None, Some(HashMap::new()));
        if self.set { self.begin_step() } else { Ok(()) }
    }
    fn put_back(&mut self, plan: &[Back], tables: &[Table], was: &[Object], scope: Scope, feed: Feed) -> Result<Vec<Table>> {
        self.back(plan, tables, was, scope, feed).map_err(|e| match code(&e) {
            // Somebody else has written to the same document, or our step has lasted too long.
            Some(112 | 246 | 251) => CHANGED.into(),
            _ => told(e),
        })
    }
    fn set_counters(&mut self, _: &[Counter]) -> Result<()> {
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        let done = self.end_step(true);
        (self.half, self.seen) = (false, None);
        done.map_err(|e| if matches!(code(&e), Some(112 | 246 | 251)) { CHANGED.into() } else { told(e) })
    }
}
