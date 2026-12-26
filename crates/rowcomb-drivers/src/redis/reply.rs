//! What a Redis server says, in both ways that it knows.
use serde_json::Value;
use std::io::{self, BufRead, Read as _};

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Null,
    Text(Vec<u8>),
    Number(i64),
    List(Vec<Reply>),
    Map(Vec<(Reply, Reply)>),
    Error(String),
}

/// Longer values and lists aren't believed. A server that is broken shouldn't take all of our memory.
const MOST: i64 = 512 << 20;

impl Reply {
    pub fn read(from: &mut impl BufRead, deep: usize) -> io::Result<Reply> {
        let odd = |why: &str| io::Error::new(io::ErrorKind::InvalidData, why.to_string());
        if deep > 32 {
            return Err(odd("the answer is too deep"));
        }
        let mut line = vec![];
        from.take(64 << 10).read_until(b'\n', &mut line)?;
        let Some(text) = line.strip_suffix(b"\r\n") else {
            return Err(if line.is_empty() { io::ErrorKind::UnexpectedEof.into() } else { odd("this is no Redis server") });
        };
        let (Some(sign), rest) = (text.first(), text.get(1..).unwrap_or_default()) else { return Err(odd("an empty answer")) };
        let number = || {
            std::str::from_utf8(rest)
                .ok()
                .and_then(|t| t.parse::<i64>().ok())
                .filter(|n| *n <= MOST)
                .ok_or_else(|| odd("a length that can't be"))
        };
        let body = |from: &mut dyn BufRead, n: i64| -> io::Result<Vec<u8>> {
            let mut b = vec![];
            from.take(n as u64 + 2).read_to_end(&mut b)?;
            if b.len() as i64 != n + 2 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            b.truncate(n as usize);
            Ok(b)
        };
        let many = |from: &mut dyn BufRead, n: i64| (0..n).map(|_| Reply::read(&mut &mut *from, deep + 1)).collect::<io::Result<Vec<_>>>();
        Ok(match sign {
            b'+' | b',' | b'(' => Reply::Text(rest.to_vec()),
            b'-' => Reply::Error(String::from_utf8_lossy(rest).into_owned()),
            b':' => {
                Reply::Number(std::str::from_utf8(rest).ok().and_then(|t| t.parse().ok()).ok_or_else(|| odd("a number that can't be"))?)
            }
            b'#' => Reply::Text(if rest == b"t" { b"true".to_vec() } else { b"false".to_vec() }),
            b'_' => Reply::Null,
            b'$' | b'*' if number()? < 0 => Reply::Null,
            b'$' => Reply::Text(body(from, number()?)?),
            // Text that says first which kind it is.
            b'=' => Reply::Text(body(from, number()?)?.split_off(4)),
            b'!' => Reply::Error(String::from_utf8_lossy(&body(from, number()?)?).into_owned()),
            b'*' | b'~' | b'>' => Reply::List(many(from, number()?)?),
            b'%' => {
                let mut all = many(from, number()? * 2)?.into_iter();
                let mut pairs = vec![];
                while let (Some(k), Some(v)) = (all.next(), all.next()) {
                    pairs.push((k, v));
                }
                Reply::Map(pairs)
            }
            _ => return Err(odd("this is no Redis server")),
        })
    }

    pub fn good(self) -> Result<Reply, String> {
        match self {
            Reply::Error(e) => Err(format!("The server says: {}", e.trim_end_matches('.'))),
            r => Ok(r),
        }
    }
    pub fn bytes(&self) -> Vec<u8> {
        match self {
            Reply::Text(b) => b.clone(),
            Reply::Number(n) => n.to_string().into_bytes(),
            _ => vec![],
        }
    }
    pub fn list(self) -> Vec<Reply> {
        match self {
            Reply::List(l) => l,
            Reply::Map(m) => m.into_iter().flat_map(|(k, v)| [k, v]).collect(),
            _ => vec![],
        }
    }
    /// A map as pairs. Older servers send one flat list, and newer ones may send a list of pairs.
    pub fn pairs(self) -> Vec<(Reply, Reply)> {
        match self {
            Reply::Map(m) => m,
            Reply::List(l) if l.iter().all(|r| matches!(r, Reply::List(p) if p.len() == 2)) => {
                l.into_iter().filter_map(|r| <[Reply; 2]>::try_from(r.list()).ok()).map(|[k, v]| (k, v)).collect()
            }
            Reply::List(l) => l.chunks(2).filter(|p| p.len() == 2).map(|p| (p[0].clone(), p[1].clone())).collect(),
            _ => vec![],
        }
    }
    pub fn json(&self) -> Value {
        match self {
            Reply::Null => Value::Null,
            Reply::Text(b) => Value::String(super::plain(b)),
            Reply::Number(n) => Value::from(*n),
            Reply::List(l) => Value::Array(l.iter().map(Reply::json).collect()),
            Reply::Map(m) => Value::Object(m.iter().map(|(k, v)| (super::plain(&k.bytes()), v.json())).collect()),
            Reply::Error(e) => Value::String(e.clone()),
        }
    }
}

/// The words of a command as somebody types it, with quotes as in `redis-cli`.
pub fn words(text: &str) -> Result<Vec<Vec<u8>>, String> {
    let (mut all, mut from) = (vec![], text.trim().trim_end_matches(';').chars().peekable());
    loop {
        while from.next_if(|c| c.is_whitespace()).is_some() {}
        let Some(first) = from.peek().copied() else { return Ok(all) };
        let mut word = String::new();
        if first == '"' || first == '\'' {
            from.next();
            loop {
                match from.next() {
                    None => return Err("A quote isn't closed".into()),
                    Some(c) if c == first => break,
                    Some('\\') if first == '"' => match from.next() {
                        Some('n') => word.push('\n'),
                        Some('t') => word.push('\t'),
                        Some('r') => word.push('\r'),
                        Some(c) => word.push(c),
                        None => return Err("A quote isn't closed".into()),
                    },
                    Some(c) => word.push(c),
                }
            }
        } else {
            while let Some(c) = from.next_if(|c| !c.is_whitespace()) {
                word.push(c);
            }
        }
        all.push(word.into_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_and_words_are_read() {
        let read = |t: &str| Reply::read(&mut t.as_bytes(), 0);
        let text = |t: &str| Reply::Text(t.as_bytes().to_vec());
        assert_eq!(read("*3\r\n$3\r\na\r\n\r\n:5\r\n$-1\r\n").unwrap(), Reply::List(vec![text("a\r\n"), Reply::Number(5), Reply::Null]));
        assert_eq!(read("%1\r\n+a\r\n,1.5\r\n").unwrap().pairs(), [(text("a"), text("1.5"))]);
        assert_eq!(read("*4\r\n+a\r\n+1\r\n+b\r\n+2\r\n").unwrap().pairs().len(), 2);
        for broken in ["", "HTTP/1.1 400\r\n", "$5\r\nab", "$99999999999\r\n", "*2\r\n+a\r\n", ":x\r\n", "\r\n", &"*1\r\n".repeat(100)] {
            assert!(read(broken).is_err(), "{broken:?}");
        }
        assert_eq!(
            words(r#" HGET "tree 1" 'a"b' "c\"d\n" ;"#).unwrap(),
            [b"HGET".to_vec(), b"tree 1".to_vec(), b"a\"b".to_vec(), b"c\"d\n".to_vec()]
        );
        assert!(words("get 'x").is_err());
    }
}
