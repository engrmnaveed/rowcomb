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
    code, fields, good, list, of,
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
    /// Documents that break a rule of the collection may be in it all the same, because they were there before the rule.
    rules: bool,
}
impl Filling<'_> {
    fn new(name: &str, rules: bool) -> Filling<'_> {
        Filling { name, all: vec![], size: 0, beside: false, rules }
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
        let mut c = fields!("insert" => self.name, "documents" => std::mem::take(&mut self.all));
        self.size = 0;
        m.exactly(&mut c, self.rules);
        m.within(&mut c);
        let db = m.db.clone();
        let alone = m.step.is_none() && !self.beside;
        let said = m.send_raw(&db, c);
        // Whatever was on its way when the line broke may be there.
        m.half |= alone && m.broken;
        let said = said?;
        let n = at(&said, "n").and_then(Bson::number).unwrap_or(0);
        // Those in front of the first one that is refused are there already.
        m.half |= n > 0 && alone;
        good(said)?;
        if n == many { Ok(()) } else { Err(CHANGED.into()) }
    }
}

/// So many documents go back in one step of a replica set. More don't fit into the memory of a small server.
const AT_ONCE: usize = 10_000;
/// A server that runs alone gets more than this as a new collection, which takes the place of the old one in one step.
const ONE_BY_ONE: usize = 1000;

/// Whether the server gave up a step for reasons of its own, or because somebody else wrote to the same documents. It doesn't say which.
fn gave_up(e: &str) -> bool {
    matches!(code(e), Some(112 | 246 | 251 | 257 | 290 | 314))
}

/// How a collection was made, from the command that makes it.
fn options_in(sql: &str) -> Doc {
    call(sql).ok().and_then(|mut c| c.steps.pop()?.1.into_iter().nth(1)).and_then(|o| o.doc().cloned()).unwrap_or_default()
}

/// Whether a document has reached its end, or does within ten seconds. It could go at any moment while two states are compared.
fn is_over(ends: &[(String, i64)], clock: i64, line: &[u8]) -> bool {
    let time = |d: &Bson, path: &str| {
        let v = path.split('.').try_fold(d.clone(), |d, name| of(&d, name))?;
        match v {
            Bson::Date(ms) => Some(ms),
            Bson::List(all) => all.iter().filter_map(|v| if let Bson::Date(ms) = v { Some(*ms) } else { None }).min(),
            _ => None,
        }
    };
    !ends.is_empty()
        && made(line).is_ok_and(|d| ends.iter().any(|(p, after)| time(&d, p).is_some_and(|t| t.saturating_add(*after) < clock + 10_000)))
}

/// Something for all lines together that doesn't depend on their order.
#[derive(Default, PartialEq)]
struct Sum(u64, u64, u64);
impl Sum {
    fn add(&mut self, line: &[u8]) {
        let one = short(line);
        *self = Sum(self.0 + 1, self.1.wrapping_add(one), self.2.wrapping_add(short(&one.to_le_bytes())));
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
                let mut options = of(d, "options").and_then(|o| o.doc().cloned()).unwrap_or_default();
                // How strict a rule is means nothing without a rule, and stays behind when one is taken away.
                if at(&options, "validator").and_then(Bson::doc).is_none_or(Vec::is_empty) {
                    options.retain(|o| !["validator", "validationLevel", "validationAction"].contains(&o.0.as_str()));
                }
                // What a rule does when nobody says anything is the same as when somebody says so.
                options.retain(|o| {
                    ![("validationLevel", "strict"), ("validationAction", "error")].contains(&(o.0.as_str(), o.1.str().unwrap_or("")))
                });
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
        let with = |n: &str| all.iter().filter(|c| at(&c.2, n).is_some_and(|v| *v != Bson::Bool(false))).map(|c| c.0.clone()).collect();
        (self.capped, self.ruled, self.collated) = (with("capped"), with("validator"), with("collation"));
        Ok(all)
    }

    /// The indexes of some collections, each as the command that makes it again, which also works in `mongosh`.
    fn indexes(&mut self, held: &[String]) -> Result<Vec<Object>> {
        let (db, mut all) = (self.db.clone(), vec![]);
        for some in held.chunks(100) {
            let ask = some
                .iter()
                .map(|n| (db.as_str(), fields!("listIndexes" => n.as_str(), "cursor" => fields!("batchSize" => 1000))))
                .collect();
            for (name, said) in some.iter().zip(self.send_all(ask)?) {
                let said = said.map_err(told)?;
                let Some(Bson::List(found)) = at(&said, "cursor").and_then(|c| of(c, "firstBatch")) else { continue };
                let mut ends = vec![];
                for i in found.iter().filter_map(Bson::doc) {
                    let own = at(i, "name").and_then(Bson::str).unwrap_or("");
                    if let (Some(after), Some(Bson::Doc(key)), None) =
                        (at(i, "expireAfterSeconds").and_then(Bson::number), at(i, "key"), at(i, "partialFilterExpression"))
                        && let [(path, _)] = &key[..]
                    {
                        ends.push((path.clone(), after.saturating_mul(1000)));
                    }
                    if own == "_id_" || at(i, "clustered").is_some() {
                        continue;
                    }
                    let key = at(i, "key").map_or("{}".into(), json);
                    let mut more: Doc =
                        i.iter().filter(|p| p.0 != "key" && p.0 != "ns" && !(p.0 == "v" && p.1 == Bson::Int(2))).cloned().collect();
                    // An index that compares plainly doesn't say so, and would get the ways of its collection when it is made again.
                    if self.collated.contains(name) && at(&more, "collation").is_none() {
                        more.push(("collation".into(), fields!("locale" => "simple").into()));
                    }
                    let sql = format!("db.getCollection({}).createIndex({key}, {})", quoted(name), json(&more.into()));
                    all.push(Object { kind: "index".into(), name: format!("{name} {own}"), of: Some(name.clone()), sql });
                }
                self.ends.insert(name.clone(), ends);
            }
        }
        Ok(all)
    }

    /// Asks for exactly what is written, where the server would otherwise change or refuse it.
    pub(super) fn exactly(&self, command: &mut Doc, rules: bool) {
        // This needs a right of its own, so it is only asked for where there are rules.
        if rules {
            command.push(("bypassDocumentValidation".into(), true.into()));
        }
        // An empty timestamp would become the time of now. Before version 8 nothing helps against that.
        if self.level >= 25 {
            command.push(("bypassEmptyTsReplacement".into(), true.into()));
        }
    }

    fn make(&mut self, o: &Object) -> Result<()> {
        self.writing(&call(&o.sql)?, Run::Write(None)).map(|_| ())
    }

    /// Builds a collection as it was, under another name, and compares it with the checkpoint. The old one is still there meanwhile.
    fn build(&mut self, t: &Table, was: &[Object], name: &str, feed: Feed) -> Result<()> {
        let own = was.iter().find(|o| o.kind == "table" && o.name == t.name);
        let own = own.ok_or("The checkpoint doesn't say how this collection was made")?;
        let options = options_in(&own.sql);
        let mut how = call(&own.sql)?;
        how.steps[0].1[0] = name.into();
        self.writing(&how, Run::Write(None))?;
        let mut to = Filling { beside: true, ..Filling::new(name, at(&options, "validator").is_some()) };
        let mut wanted = Sum::default();
        feed(t, &mut |line| {
            wanted.add(line);
            to.add(self, line)
        })?;
        to.send(self)?;
        let indexes: Vec<&Object> = was.iter().filter(|o| o.of.as_ref() == Some(&t.name)).collect();
        for o in &indexes {
            // One that removes documents after some time must not begin before they were compared.
            let mut how = call(&o.sql)?;
            how.of = Some(name.to_string());
            if options_of_index(&how).is_some_and(|d| at(d, "expireAfterSeconds").is_some()) {
                continue;
            }
            self.writing(&how, Run::Write(None))?;
        }
        let mut there = Sum::default();
        self.raw_documents(fields!("find" => name), &mut |d| {
            there.add(&line_of(d)?.1);
            Ok(false)
        })?;
        if there != wanted {
            let capped = if at(&options, "capped").is_some() {
                " It has a fixed size, and documents that have grown don't fit any more."
            } else {
                ""
            };
            return Err(format!("The server doesn't take {} back as it was, so nothing was rolled back.{capped}", t.name));
        }
        for o in &indexes {
            let mut how = call(&o.sql)?;
            how.of = Some(name.to_string());
            if options_of_index(&how).is_some_and(|d| at(d, "expireAfterSeconds").is_some()) {
                self.writing(&how, Run::Write(None))?;
            }
        }
        let is = self.indexes(&[name.to_string()])?;
        self.ends.remove(name);
        for o in indexes {
            let same = |i: &&Object| i.name[name.len()..] == o.name[t.name.len()..] && index_text(&i.sql) == index_text(&o.sql);
            if !is.iter().any(|i| same(&i)) {
                return Err(format!("The server doesn't make the index {} as it was, so nothing was rolled back", o.name));
            }
        }
        Ok(())
    }

    /// Takes a note of every document of a collection, to see later whether somebody has changed one.
    fn note(&mut self, name: &str) -> Result<HashMap<u64, u64>> {
        let mut all = HashMap::new();
        self.raw_documents(fields!("find" => name), &mut |d| {
            let (id, line) = line_of(d)?;
            all.insert(short(id.as_bytes()), short(&line));
            Ok(false)
        })?;
        Ok(all)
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

    /// Lets a collection refuse whatever others want to write, for as long as it takes to compare it and to put another one in its place.
    /// MongoDB has no lock for that, but a rule that no document can keep does the same. Without the right to make rules, this isn't possible.
    fn hold_off(&mut self, name: &str) -> Result<bool> {
        let never = fields!("_id" => fields!("$exists" => false));
        let c = fields!("collMod" => name, "validator" => never, "validationLevel" => "strict", "validationAction" => "error");
        match self.run(c) {
            Ok(_) => Ok(true),
            Err(why) if self.broken => Err(why),
            Err(_) => Ok(false),
        }
    }
    fn let_others(&mut self, name: &str, options: &Doc) {
        let old = |n: &str, otherwise: Bson| at(options, n).cloned().unwrap_or(otherwise);
        let _ = self.run(fields!(
            "collMod" => name,
            "validator" => old("validator", Bson::Doc(vec![])),
            "validationLevel" => old("validationLevel", "strict".into()),
            "validationAction" => old("validationAction", "error".into()),
        ));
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
                some.push(Bson::Doc(self.exchange(name, was, now.as_ref(), a + b < MOST)));
                to += 1;
            }
            // Those that change and those that go are never in one list.
            let command = if all[from].1.is_some() {
                let mut c = fields!("update" => name, "updates" => some, "ordered" => false);
                self.exactly(&mut c, self.ruled.contains(name));
                c
            } else {
                fields!("delete" => name, "deletes" => some, "ordered" => false)
            };
            let db = self.db.clone();
            let said = self.send_raw(&db, command);
            // Whatever was on its way when the line broke may be done.
            self.half |= self.broken;
            let said = said?;
            let mut done = at(&said, "n").and_then(Bson::number).unwrap_or(0) as usize;
            self.half |= done > 0;
            let mut refused = None;
            if let Some(Bson::List(errors)) = at(&said, "writeErrors") {
                for e in errors {
                    // The value is there already, or the document has a field with a $, which old servers only take in a new one.
                    if matches!(of(e, "code").and_then(|c| c.number()), Some(11000 | 52)) {
                        twice.push(from + of(e, "index").and_then(|i| i.number()).unwrap_or(0) as usize);
                        done += 1;
                    } else {
                        let why = of(e, "errmsg").and_then(|m| m.str().map(|m| m.trim_end_matches('.').to_string()));
                        refused = refused.or(Some(why.unwrap_or("The server refused to write".into())));
                    }
                }
            }
            if let Some(why) = refused {
                return Err(why);
            }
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

    /// Whether single documents can be written as they were, and by this user. Asked before the first one is touched.
    fn can_take(&mut self, b: &Back) -> Result<()> {
        let How::Rows { change, add, .. } = &b.how else { return Ok(()) };
        let empty = b"\"$timestamp\":{\"t\":0,\"i\":0}";
        if self.level < 25 && change.iter().chain(add).any(|l| l.windows(empty.len()).any(|w| w == empty)) {
            return Err(format!(
                "A document of {} holds an empty timestamp, which this server would replace with the time of now",
                b.table.name
            ));
        }
        let name = b.table.name.as_str();
        let nobody = || fields!("_id" => fields!("$in" => Bson::List(vec![])));
        let mut c =
            fields!("update" => name, "updates" => list([fields!("q" => nobody(), "u" => list([fields!("$set" => fields!("a" => 1))]))]));
        self.exactly(&mut c, self.ruled.contains(name));
        self.run(c)?;
        self.run(fields!("delete" => name, "deletes" => list([fields!("q" => nobody(), "limit" => 0)]))).map(|_| ())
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
        let mut to = Filling::new(name, self.ruled.contains(name));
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
        let mut to = Filling::new(&b.table.name, self.ruled.contains(&b.table.name));
        change.iter().chain(add).try_for_each(|l| to.add(self, l))?;
        to.send(self)
    }

    /// Puts single documents of one collection back in a step of its own, if they are still what was compared.
    fn in_a_step(&mut self, b: &Back) -> Result<()> {
        let How::Rows { remove, change, .. } = &b.how else { return Ok(()) };
        let keys = remove.iter().chain(change).map(|l| key_of(l)).collect::<Result<Vec<_>>>()?;
        self.begin_step()?;
        let done = self.as_seen(&b.table.name, &keys).and_then(|_| self.at_once(b));
        let end = self.end_step(done.is_ok());
        self.half |= done.is_ok();
        done.and(end)
    }

    /// The server gave up a step and doesn't say why. If all documents are still what was compared, it wasn't because of somebody else.
    fn why_not(&mut self, plan: &[Back], why: String) -> String {
        if !gave_up(&why) || self.broken || self.end_step(false).is_err() {
            return why;
        }
        for b in plan {
            let How::Rows { remove, change, .. } = &b.how else { continue };
            let keys = remove.iter().chain(change).map(|l| key_of(l)).collect::<Result<Vec<_>>>();
            if !keys.and_then(|k| self.as_seen(&b.table.name, &k)).is_ok() {
                return CHANGED.into();
            }
        }
        format!("The server can't do this in one step, so nothing was rolled back. {}", told(why))
    }

    fn back(&mut self, plan: &[Back], tables: &[Table], was: &[Object], scope: Scope, feed: Feed) -> Result<Vec<Table>> {
        let now = self.objects()?;
        if scope == Scope::Everything
            && let Some(lost) = was.iter().find(|o| o.kind == "time series" && !now.contains(o))
        {
            return Err(format!(
                "The time series {} is gone or was made anew, and Rowcomb doesn't keep what was in it. So everything can't be rolled back, but the collections one by one",
                lost.name
            ));
        }
        let planned: Vec<&str> = plan.iter().map(|b| b.table.name.as_str()).collect();
        let mine = |o: &Object| match scope {
            _ if o.kind == "time series" => false,
            Scope::Everything => true,
            Scope::Table => o.of.as_ref().or((o.kind == "table").then_some(&o.name)).is_some_and(|n| planned.contains(&n.as_str())),
            Scope::Rows => false,
        };
        let mut again: Vec<Table> = plan.iter().filter(|b| matches!(b.how, How::Whole { .. })).map(|b| b.table.clone()).collect();
        let mut extra = vec![];
        let capped = self.capped.clone();
        let any_capped = plan.iter().any(|b| capped.contains(&b.table.name));
        if scope != Scope::Rows {
            // Collections of a fixed size keep their documents in the order in which they came, so they only come back as a whole.
            again.extend(
                plan.iter().map(|b| &b.table).filter(|t| capped.contains(&t.name) && !again.contains(t)).cloned().collect::<Vec<_>>(),
            );
            for t in tables.iter().filter(|t| scope == Scope::Everything || planned.contains(&t.name.as_str())) {
                let own = |all: &[Object]| all.iter().find(|o| o.kind == "table" && o.name == t.name).map(|o| o.sql.clone());
                if !again.contains(t) && own(&now) != own(was) {
                    extra.push(t.clone());
                    again.push(t.clone());
                }
            }
        }
        let new =
            |o: &Object, again: &[Table]| again.iter().any(|t| o.of.as_ref() == Some(&t.name) || o.kind == "table" && o.name == t.name);
        let differs = now.iter().any(|o| mine(o) && !was.contains(o) && !new(o, &again))
            || was.iter().any(|o| mine(o) && !now.contains(o) && !new(o, &again));
        let count = |b: &Back| {
            if let How::Rows { remove, change, add } = &b.how {
                (remove.len() + change.len() + add.len(), change.iter().chain(add).map(Vec::len).sum())
            } else {
                (0, 0)
            }
        };
        let (rows, bytes) = plan.iter().map(count).fold((0, 0usize), |a, b| (a.0 + b.0, a.1 + b.1));
        for b in plan.iter().filter(|b| !again.contains(&b.table)) {
            self.can_take(b)?;
        }
        let one_step = self.step.is_some() && again.is_empty() && !differs && !any_capped;
        // So many documents of one collection are written one by one, and above that it is built anew.
        let mut most = if self.set { AT_ONCE } else { ONE_BY_ONE };
        if one_step && (scope == Scope::Rows || rows <= AT_ONCE && bytes <= MOST) {
            match plan.iter().try_for_each(|b| self.at_once(b)) {
                Ok(()) => return Ok(extra),
                Err(why) if scope == Scope::Rows || !gave_up(&why) => return Err(self.why_not(plan, why)),
                // Too much for this server. Whether somebody has written meanwhile is seen below.
                Err(_) => most = 0,
            }
        }
        self.end_step(false)?;
        let many = |b: &&Back| scope != Scope::Rows && (count(b).0 > most || count(b).1 > MOST);
        let beside: Vec<Table> = plan.iter().filter(many).map(|b| &b.table).filter(|t| !again.contains(t)).cloned().collect();
        again.extend(beside);
        let later: Vec<&Object> = now.iter().filter(|o| mine(o) && !was.contains(o) && !new(o, &again)).collect();
        let missing: Vec<&Object> = was.iter().filter(|o| mine(o) && !now.contains(o) && !new(o, &again)).collect();

        // What came later goes only if it is what the comparison has counted and read. A collection that was made since then isn't touched.
        let going: Vec<String> = later.iter().filter(|o| o.kind == "table").map(|o| o.name.clone()).collect();
        for name in &going {
            let all = self.note(name)?;
            let other = self.seen.as_ref().and_then(|s| s.get(name)).is_some_and(|read| *read != all);
            if other || self.counted.get(name) != Some(&(all.len() as u64)) {
                return Err(CHANGED.into());
            }
            self.seen.get_or_insert_default().insert(name.clone(), all);
        }
        let names: Vec<String> = again.iter().map(|_| format!("rowcomb_back_{}", &text::hex(&text::new_id())[8..])).collect();
        let there = |name: &str| now.iter().find(|o| o.kind == "table" && o.name == name);
        let mut held: Vec<String> = vec![];
        let done = (|| {
            for (t, name) in again.iter().zip(&names) {
                self.build(t, was, name, feed)?;
            }
            // From here on nobody else can write to what is replaced or goes, and it is compared for the last time.
            let old: Vec<String> =
                again.iter().filter(|t| there(&t.name).is_some()).map(|t| t.name.clone()).chain(going.iter().cloned()).collect();
            for name in &old {
                if self.hold_off(name)? {
                    held.push(name.clone());
                }
            }
            for name in &old {
                if !self.is_as_seen(name)? {
                    return Err(CHANGED.to_string());
                }
            }
            // From here on, every step is final. What stands in the way goes first: views, then indexes, then collections.
            for kind in ["view", "index", "table"] {
                for o in later.iter().filter(|o| o.kind == kind) {
                    let c = match &o.of {
                        Some(t) => fields!("dropIndexes" => t.as_str(), "index" => &o.name[t.len() + 1..]),
                        None => fields!("drop" => o.name.as_str()),
                    };
                    self.last(c, None)?;
                    held.retain(|h| *h != o.name || o.kind != "table");
                }
            }
            // If there is one by now that wasn't there, this fails, and nothing of it is lost.
            for (t, from) in again.iter().zip(&names) {
                let full = |n: &str| format!("{}.{n}", self.db);
                let (from, to) = (full(from), full(&t.name));
                let c = fields!("renameCollection" => from.as_str(), "to" => to.as_str(), "dropTarget" => there(&t.name).is_some());
                self.last(c, Some("admin")).map_err(|e| if code(&e) == Some(48) { CHANGED.into() } else { e })?;
                held.retain(|h| *h != t.name);
            }
            for b in plan.iter().filter(|b| !again.contains(&b.table)) {
                if self.set && !capped.contains(&b.table.name) { self.in_a_step(b)? } else { self.one_by_one(b)? }
            }
            for kind in ["table", "index", "view"] {
                for o in missing.iter().filter(|o| o.kind == kind) {
                    self.half = true;
                    self.make(o)?;
                }
            }
            Ok(())
        })();
        let Err(why) = done else { return Ok(extra) };
        if !self.broken {
            for n in &held {
                self.let_others(n, &there(n).map_or(vec![], |o| options_in(&o.sql)));
            }
            for n in &names {
                // Those that have taken their place already aren't there under this name any more.
                let _ = self.run(fields!("drop" => n.as_str()));
            }
            return Err(why);
        }
        // Nobody can tidy up any more, so at least it is said what may lie around.
        let mut why = told(why);
        if !names.is_empty() {
            why += &format!(". Something half built may be left over, which can be dropped: {}", names.join(", "));
        }
        if !held.is_empty() {
            why += &format!(". New documents may be refused until this is rolled back: {}", held.join(", "));
        }
        Err(why)
    }

    /// One of the last steps, which are final at once.
    fn last(&mut self, c: Doc, on: Option<&str>) -> Result<()> {
        let db = on.map_or(self.db.clone(), String::from);
        let done = self.send(&db, c).map(|_| ());
        self.half |= done.is_ok() || self.broken;
        done
    }
}

fn options_of_index(how: &super::Call) -> Option<&Doc> {
    how.steps.first()?.1.get(1)?.doc()
}
/// What an index is, without the collection that it belongs to.
fn index_text(sql: &str) -> Option<String> {
    let how = call(sql).ok()?;
    // The order in which its options stand says nothing.
    let mut options: Vec<String> = options_of_index(&how)?.iter().map(|(k, v)| format!("{k}: {}", json(v))).collect();
    options.sort_unstable();
    Some(format!("{} {}", json(how.steps.first()?.1.first()?), options.join(", ")))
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
            // Only in a collection each document has an id of its own.
            let key = if kind == "collection" { vec!["_id".into()] } else { vec![] };
            Table {
                schema: String::new(),
                name,
                columns: vec![column("_id", "id"), column("document", "object")],
                key,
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
                // What is in it isn't kept, but that it is there has to be known.
                "timeseries" => {
                    let sql = format!("db.createCollection({}{})", quoted(&name), end(but(&[])));
                    all.push(Object { kind: "time series".into(), name, of: None, sql });
                }
                _ => {}
            }
        }
        all.extend(self.indexes(&held)?);
        Ok(all)
    }
    fn counters(&mut self) -> Result<Vec<Counter>> {
        Ok(vec![])
    }
    fn hold_still(&mut self) -> Result<()> {
        self.look_at_the_clock()?;
        // Without a time, the server would show what most of its group already knows, which can be a tenth of a second old.
        let moment = self.after.take().map_or(Moment::Open, Moment::At);
        self.moment = (self.set && self.level >= 13).then_some(moment);
        Ok(())
    }
    fn rest(&mut self) -> Result<()> {
        (self.half, self.moment, self.seen, self.after) = (false, None, None, None);
        self.counted.clear();
        // Over a line that is broken nothing can be taken back. The server does that by itself.
        if self.broken { Ok(()) } else { self.end_step(false).map_err(told) }
    }
    fn mark(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
    fn sign(&mut self, _: &Table) -> Result<String> {
        Ok(String::new())
    }
    fn count(&mut self, t: &Table, _: Option<&str>) -> Result<(u64, u64)> {
        if self.seen.is_none() {
            let said = self.run(fields!("count" => t.name.as_str())).map_err(told)?;
            return Ok((at(&said, "n").and_then(Bson::number).unwrap_or(0) as u64, 0));
        }
        // After a crash, the server's own number can be wrong. Before something is written it has to be right.
        let c = fields!("aggregate" => t.name.as_str(), "pipeline" => list([fields!("$count" => "n")]), "cursor" => fields!());
        let step = self.step.take();
        let said = self.all_documents(c);
        self.step = step;
        let n = said.map_err(told)?.first().and_then(|d| of(d, "n")?.number()).unwrap_or(0) as u64;
        self.counted.insert(t.name.clone(), n);
        Ok((n, 0))
    }
    fn lines(&mut self, t: &Table, columns: &[&str], _: Option<&str>, take: Take) -> Result<()> {
        let both = columns.contains(&"document");
        let mut c = fields!("find" => t.name.as_str());
        if !both {
            c.push(("projection".into(), fields!("_id" => 1).into()));
        }
        self.reading = self.ends.get(&t.name).cloned().unwrap_or_default();
        let (reading, clock) = (self.reading.clone(), self.clock);
        let mut seen = self.seen.take();
        let mut own = (both && seen.is_some()).then(HashMap::new);
        let done = self.raw_documents(c, &mut |d| {
            let (id, line) = line_of(d)?;
            if let Some(own) = &mut own {
                own.insert(short(id.as_bytes()), short(&line));
            }
            if both && is_over(&reading, clock, &line) {
                return Ok(false);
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
        let long = self.step.is_some();
        done.map_err(|e| match long && gave_up(&e) {
            true => "It took longer than the server allows for one step, so nothing was rolled back".into(),
            false => told(e),
        })
    }

    fn caveat(&mut self, structure: bool, tables: &[String], rows: u64) -> Result<Option<String>> {
        let why = match () {
            _ if structure => "MongoDB makes a change of structure final at once",
            _ if !self.set => "This MongoDB runs alone and not as a replica set, so it can't write several documents in one step",
            _ if tables.iter().any(|t| self.capped.contains(t)) => {
                "MongoDB can't write to a collection of a fixed size together with others"
            }
            _ if tables.len() > 1 && rows > AT_ONCE as u64 => "So many documents are more than MongoDB takes in one step",
            _ => return Ok(None),
        };
        Ok(Some(format!("{why}. So if something fails on the way, this is left half done, and the checkpoint of now is the way back")))
    }
    /// Documents that the server removes by itself after some time aren't missing.
    fn is_over(&self, line: &[u8]) -> bool {
        is_over(&self.reading, self.clock, line)
    }
    fn is_half_done(&self) -> bool {
        self.half
    }

    fn begin(&mut self, _: &[Table]) -> Result<()> {
        self.look_at_the_clock()?;
        (self.half, self.moment, self.seen) = (false, None, Some(HashMap::new()));
        self.counted.clear();
        if self.set { self.begin_step() } else { Ok(()) }
    }
    fn put_back(&mut self, plan: &[Back], tables: &[Table], was: &[Object], scope: Scope, feed: Feed) -> Result<Vec<Table>> {
        self.back(plan, tables, was, scope, feed).map_err(told)
    }
    fn set_counters(&mut self, _: &[Counter]) -> Result<()> {
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        let done = self.end_step(true);
        (self.half, self.seen, self.after) = (false, None, None);
        done.map_err(|e| match gave_up(&e) {
            true => format!("The server gave this up before it was final, so nothing was rolled back. {}", told(e)),
            false => told(e),
        })
    }
}
