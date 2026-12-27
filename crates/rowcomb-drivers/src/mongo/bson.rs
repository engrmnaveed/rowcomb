//! The values of MongoDB as bytes, which is called BSON.
//!
//! What was read has to be written again without a difference, also what no program should have written: text that isn't text, or a list
//! whose places are numbered in an odd way. Such a part is kept as its bytes.

/// The names and values of a document, in their order. A name can be there twice.
pub type Doc = Vec<(String, Bson)>;

#[derive(Clone, Debug, PartialEq)]
pub enum Bson {
    Double(f64),
    Text(String),
    Doc(Doc),
    List(Vec<Bson>),
    Binary(u8, Vec<u8>),
    Undefined,
    Id([u8; 12]),
    Bool(bool),
    /// Milliseconds since 1970, in UTC.
    Date(i64),
    Null,
    Regex(String, String),
    Pointer(String, [u8; 12]),
    Code(String),
    Symbol(String),
    Scoped(String, Doc),
    Int(i32),
    /// Seconds, and a number within that second. The servers use it among themselves.
    Stamp(u32, u32),
    Long(i64),
    Decimal([u8; 16]),
    Min,
    Max,
    /// A document (3) or a list (4) that can't be told in another way, as its bytes.
    Raw(u8, Vec<u8>),
}
use Bson::*;

/// The server allows about 200 levels. What is deeper would be too much for the stack.
pub const DEEPEST: usize = 220;

/// Bytes that aren't what they should be.
#[derive(Debug, PartialEq)]
pub struct Odd;
pub type Read<T> = Result<T, Odd>;

impl Bson {
    pub fn text(t: &str) -> Bson {
        Text(t.to_string())
    }
    pub fn doc(&self) -> Option<&Doc> {
        if let Doc(d) = self { Some(d) } else { None }
    }
    pub fn str(&self) -> Option<&str> {
        if let Text(t) = self { Some(t) } else { None }
    }
    /// A number of any kind, as a whole one.
    pub fn number(&self) -> Option<i64> {
        match self {
            Int(n) => Some(i64::from(*n)),
            Long(n) => Some(*n),
            Double(n) => Some(*n as i64),
            Bool(b) => Some(i64::from(*b)),
            _ => None,
        }
    }
    /// The word that the server itself uses for this kind of value.
    pub fn kind(&self) -> &'static str {
        match self {
            Double(_) => "double",
            Text(_) => "string",
            Doc(_) | Raw(3, _) => "object",
            List(_) | Raw(..) => "array",
            Binary(..) => "binData",
            Undefined => "undefined",
            Id(_) => "objectId",
            Bool(_) => "bool",
            Date(_) => "date",
            Null => "null",
            Regex(..) => "regex",
            Pointer(..) => "dbPointer",
            Code(_) => "javascript",
            Symbol(_) => "symbol",
            Scoped(..) => "javascriptWithScope",
            Int(_) => "int",
            Stamp(..) => "timestamp",
            Long(_) => "long",
            Decimal(_) => "decimal",
            Min => "minKey",
            Max => "maxKey",
        }
    }
    fn number_of_kind(&self) -> u8 {
        match self {
            Double(_) => 0x01,
            Text(_) => 0x02,
            Doc(_) => 0x03,
            List(_) => 0x04,
            Raw(k, _) => *k,
            Binary(..) => 0x05,
            Undefined => 0x06,
            Id(_) => 0x07,
            Bool(_) => 0x08,
            Date(_) => 0x09,
            Null => 0x0a,
            Regex(..) => 0x0b,
            Pointer(..) => 0x0c,
            Code(_) => 0x0d,
            Symbol(_) => 0x0e,
            Scoped(..) => 0x0f,
            Int(_) => 0x10,
            Stamp(..) => 0x11,
            Long(_) => 0x12,
            Decimal(_) => 0x13,
            Max => 0x7f,
            Min => 0xff,
        }
    }
}

/// The value with this name.
pub fn at<'a>(d: &'a Doc, name: &str) -> Option<&'a Bson> {
    d.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

/// Writes a document at the end of `out`.
pub fn write(d: &Doc, out: &mut Vec<u8>) {
    let from = begin(out);
    d.iter().for_each(|(n, v)| element(n, v, out));
    end(from, out);
}
pub fn begin(out: &mut Vec<u8>) -> usize {
    out.extend_from_slice(&[0; 4]);
    out.len() - 4
}
pub fn end(from: usize, out: &mut Vec<u8>) {
    out.push(0);
    let long = (out.len() - from) as i32;
    out[from..from + 4].copy_from_slice(&long.to_le_bytes());
}
pub fn element(name: &str, v: &Bson, out: &mut Vec<u8>) {
    out.push(v.number_of_kind());
    // A name can't hold a zero. The reader and whoever types one are told so before.
    out.extend(name.bytes().filter(|b| *b != 0));
    out.push(0);
    value(v, out);
}
fn string(t: &str, out: &mut Vec<u8>) {
    out.extend_from_slice(&(t.len() as i32 + 1).to_le_bytes());
    out.extend_from_slice(t.as_bytes());
    out.push(0);
}
fn value(v: &Bson, out: &mut Vec<u8>) {
    match v {
        Double(n) => out.extend_from_slice(&n.to_le_bytes()),
        Text(t) | Code(t) | Symbol(t) => string(t, out),
        Doc(d) => write(d, out),
        List(all) => {
            let from = begin(out);
            all.iter().enumerate().for_each(|(i, v)| element(&i.to_string(), v, out));
            end(from, out);
        }
        Raw(_, bytes) => out.extend_from_slice(bytes),
        Binary(kind, b) => {
            // One old kind says its length twice.
            let more = if *kind == 2 { 4 } else { 0 };
            out.extend_from_slice(&(b.len() as i32 + more).to_le_bytes());
            out.push(*kind);
            if *kind == 2 {
                out.extend_from_slice(&(b.len() as i32).to_le_bytes());
            }
            out.extend_from_slice(b);
        }
        Undefined | Null | Min | Max => {}
        Id(b) => out.extend_from_slice(b),
        Bool(b) => out.push(u8::from(*b)),
        Date(n) | Long(n) => out.extend_from_slice(&n.to_le_bytes()),
        Regex(p, o) => [p, o].iter().for_each(|t| {
            out.extend_from_slice(t.as_bytes());
            out.push(0);
        }),
        Pointer(t, id) => {
            string(t, out);
            out.extend_from_slice(id);
        }
        Scoped(code, d) => {
            let from = begin(out);
            string(code, out);
            write(d, out);
            let long = (out.len() - from) as i32;
            out[from..from + 4].copy_from_slice(&long.to_le_bytes());
        }
        Int(n) => out.extend_from_slice(&n.to_le_bytes()),
        Stamp(t, i) => {
            out.extend_from_slice(&i.to_le_bytes());
            out.extend_from_slice(&t.to_le_bytes());
        }
        Decimal(b) => out.extend_from_slice(b),
    }
}

struct From<'a>(&'a [u8]);
impl<'a> From<'a> {
    fn take(&mut self, n: usize) -> Read<&'a [u8]> {
        if n > self.0.len() {
            return Err(Odd);
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn fixed<const N: usize>(&mut self) -> Read<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| Odd)
    }
    fn int(&mut self) -> Read<i32> {
        self.fixed().map(i32::from_le_bytes)
    }
    fn long(&mut self) -> Read<usize> {
        usize::try_from(self.int()?).map_err(|_| Odd)
    }
    fn until_zero(&mut self) -> Read<&'a [u8]> {
        let n = self.0.iter().position(|b| *b == 0).ok_or(Odd)?;
        let found = self.take(n)?;
        self.take(1)?;
        Ok(found)
    }
    fn string(&mut self) -> Read<&'a [u8]> {
        let n = self.long()?;
        let (last, t) = self.take(n)?.split_last().ok_or(Odd)?;
        if *last == 0 { Ok(t) } else { Err(Odd) }
    }
    /// A document with its length in front and a zero at its end, as it stands there.
    fn whole(&mut self) -> Read<&'a [u8]> {
        let n = i32::from_le_bytes(self.0.get(..4).ok_or(Odd)?.try_into().map_err(|_| Odd)?);
        let all = self.take(usize::try_from(n).map_err(|_| Odd)?)?;
        if all.len() >= 5 && all.last() == Some(&0) { Ok(all) } else { Err(Odd) }
    }
    /// Goes past a value, whatever is in it.
    fn skip(&mut self, kind: u8) -> Read<()> {
        let n = match kind {
            0x01 | 0x09 | 0x11 | 0x12 => 8,
            0x02 | 0x0d | 0x0e => return self.string().map(|_| ()),
            0x03 | 0x04 => return self.whole().map(|_| ()),
            0x05 => self.long()? + 1,
            0x06 | 0x0a | 0x7f | 0xff => 0,
            0x07 => 12,
            0x08 => 1,
            0x0b => return self.until_zero().and_then(|_| self.until_zero()).map(|_| ()),
            0x0c => self.string().map(|_| 12)?,
            0x0f => self.long()?.checked_sub(4).ok_or(Odd)?,
            0x10 => 4,
            0x13 => 16,
            _ => return Err(Odd),
        };
        self.take(n).map(|_| ())
    }
}
fn plain(b: &[u8]) -> Read<String> {
    std::str::from_utf8(b).map(String::from).map_err(|_| Odd)
}

/// One part of a document: its name, its kind, and all of its bytes.
pub struct Part<'a> {
    pub name: &'a [u8],
    pub kind: u8,
    pub value: &'a [u8],
    pub all: &'a [u8],
}
impl Part<'_> {
    pub fn read(&self) -> Read<Bson> {
        read_value(self.kind, self.value, 0)
    }
}
/// The parts of a document, without a look into them.
pub fn parts(whole: &[u8]) -> Read<Vec<Part<'_>>> {
    let mut from = From(From(whole).whole()?);
    from.0 = &from.0[4..from.0.len() - 1];
    let mut all = vec![];
    while !from.0.is_empty() {
        let start = from.0;
        let kind = from.take(1)?[0];
        let name = from.until_zero()?;
        let before = from.0;
        from.skip(kind)?;
        all.push(Part { name, kind, value: &before[..before.len() - from.0.len()], all: &start[..start.len() - from.0.len()] });
    }
    Ok(all)
}

/// Reads a document. If something in it can't be told in another way, it stays as it is.
pub fn read(whole: &[u8]) -> Read<Bson> {
    read_value(3, whole, 0)
}
pub fn read_value(kind: u8, bytes: &[u8], deep: usize) -> Read<Bson> {
    let mut b = From(bytes);
    Ok(match kind {
        0x01 => Double(f64::from_le_bytes(b.fixed()?)),
        0x02 => Text(plain(b.string()?)?),
        0x03 | 0x04 => {
            let whole = b.whole()?;
            let inner = if deep > DEEPEST { Err(Odd) } else { read_parts(kind, whole, deep) };
            inner.unwrap_or_else(|_| Raw(kind, whole.to_vec()))
        }
        0x05 => {
            let n = b.long()?;
            let kind = b.take(1)?[0];
            let mut inner = From(b.take(n)?);
            if kind == 2 && inner.long()? != inner.0.len() {
                return Err(Odd);
            }
            Binary(kind, inner.0.to_vec())
        }
        0x06 => Undefined,
        0x07 => Id(b.fixed()?),
        0x08 => match b.take(1)?[0] {
            0 => Bool(false),
            1 => Bool(true),
            _ => return Err(Odd),
        },
        0x09 => Date(i64::from_le_bytes(b.fixed()?)),
        0x0a => Null,
        0x0b => Regex(plain(b.until_zero()?)?, plain(b.until_zero()?)?),
        0x0c => Pointer(plain(b.string()?)?, b.fixed()?),
        0x0d => Code(plain(b.string()?)?),
        0x0e => Symbol(plain(b.string()?)?),
        0x0f => {
            b.long()?;
            let code = plain(b.string()?)?;
            match read_value(3, b.0, deep + 1)? {
                Doc(d) => Scoped(code, d),
                _ => return Err(Odd),
            }
        }
        0x10 => Int(b.int()?),
        0x11 => {
            let i = u32::from_le_bytes(b.fixed()?);
            Stamp(u32::from_le_bytes(b.fixed()?), i)
        }
        0x12 => Long(i64::from_le_bytes(b.fixed()?)),
        0x13 => Decimal(b.fixed()?),
        0x7f => Max,
        0xff => Min,
        _ => return Err(Odd),
    })
}
fn read_parts(kind: u8, whole: &[u8], deep: usize) -> Read<Bson> {
    let all = parts(whole)?;
    if kind == 3 {
        return all.iter().map(|p| Ok((plain(p.name)?, read_value(p.kind, p.value, deep + 1)?))).collect::<Read<_>>().map(Doc);
    }
    let one = |(i, p): (usize, &Part)| {
        if p.name == i.to_string().as_bytes() { read_value(p.kind, p.value, deep + 1) } else { Err(Odd) }
    };
    all.iter().enumerate().map(one).collect::<Read<_>>().map(List)
}

/// Decimal numbers with 34 digits, as text. The same number can be written in several ways, such as 1.0 and 1.00, and each stays itself.
pub mod decimal {
    const MOST: u128 = 9_999_999_999_999_999_999_999_999_999_999_999;

    pub fn text(b: &[u8; 16]) -> String {
        let all = u128::from_le_bytes(*b);
        let sign = if all >> 127 == 1 { "-" } else { "" };
        match (all >> 122) & 0x1f {
            0x1f => return "NaN".into(),
            0x1e => return format!("{sign}Infinity"),
            _ => {}
        }
        // Two bits more in front mean a number that is larger than allowed, and then it counts as zero.
        let (power, digits) = match (all >> 125) & 3 {
            3 => ((all >> 111) & 0x3fff, 0),
            _ => ((all >> 113) & 0x3fff, all & ((1 << 113) - 1)),
        };
        let digits = if digits > MOST { 0 } else { digits }.to_string();
        let power = power as i32 - 6176;
        let first = power + digits.len() as i32 - 1;
        if power > 0 || first < -6 {
            let (a, b) = digits.split_at(1);
            let b = if b.is_empty() { String::new() } else { format!(".{b}") };
            return format!("{sign}{a}{b}E{first:+}");
        }
        let after = (-power) as usize;
        if after == 0 {
            format!("{sign}{digits}")
        } else if digits.len() > after {
            let (a, b) = digits.split_at(digits.len() - after);
            format!("{sign}{a}.{b}")
        } else {
            format!("{sign}0.{digits:0>after$}")
        }
    }

    pub fn read(t: &str) -> Option<[u8; 16]> {
        let (minus, plain) = match t.strip_prefix('-') {
            Some(p) => (1u128 << 127, p),
            None => (0, t.strip_prefix('+').unwrap_or(t)),
        };
        match plain.to_ascii_lowercase().as_str() {
            "nan" => return Some((0x1f_u128 << 122).to_le_bytes()),
            "inf" | "infinity" => return Some((minus | 0x1e << 122).to_le_bytes()),
            _ => {}
        }
        let (number, power) = match plain.split_once(['e', 'E']) {
            Some((n, p)) => (n, p.parse::<i32>().ok()?),
            None => (plain, 0),
        };
        let (a, b) = number.split_once('.').unwrap_or((number, ""));
        let mut digits: String = [a, b].concat();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut power = power.checked_sub(b.len() as i32)?;
        digits = digits.trim_start_matches('0').to_string();
        // What doesn't fit may only be left out where it is nothing.
        while digits.len() > 34 || power < -6176 && !digits.is_empty() {
            digits = digits.strip_suffix('0')?.to_string();
            power += 1;
        }
        while power > 6111 && !digits.is_empty() && digits.len() < 34 {
            digits.push('0');
            power -= 1;
        }
        if digits.is_empty() {
            power = power.clamp(-6176, 6111);
        }
        if !(-6176..=6111).contains(&power) {
            return None;
        }
        let digits: u128 = if digits.is_empty() { 0 } else { digits.parse().ok()? };
        Some((minus | ((power + 6176) as u128) << 113 | digits).to_le_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_come_back() {
        for t in [
            "0",
            "-0",
            "1",
            "1.0",
            "1.00",
            "-8.6",
            "0.001",
            "1E+3",
            "1.5E+10",
            "0.000001",
            "1E-7",
            "NaN",
            "Infinity",
            "-Infinity",
            "9999999999999999999999999999999999",
            "1.234567890123456789012345678901234",
            "9.999999999999999999999999999999999E+6144",
            "1E-6176",
            "0E+6111",
            "0.00",
            "0E-6176",
            "-1.1E-100",
        ] {
            assert_eq!(decimal::text(&decimal::read(t).unwrap()), t);
        }
        for (t, same) in [("1e3", "1E+3"), ("+5", "5"), (".5", "0.5"), ("5.", "5"), ("0010", "10"), ("1E+6112", "1.0E+6112")] {
            assert_eq!(decimal::text(&decimal::read(t).unwrap()), same);
        }
        for bad in ["", "x", "1.2.3", "1e", "--1", "12345678901234567890123456789012345", "1E+6145", "1E-6177", "1,5"] {
            assert_eq!(decimal::read(bad), None, "{bad}");
        }
        // The specification's own example: 1 is 0x3040…01.
        assert_eq!(u128::from_le_bytes(decimal::read("1").unwrap()), 0x3040_0000_0000_0000_0000_0000_0000_0001);
    }

    #[test]
    fn odd_bytes_stay_as_they_are_and_never_break_the_reader() {
        // {a: "\xff"}: text that isn't text.
        let odd = [&[15, 0, 0, 0, 2, b'a', 0, 2, 0, 0, 0, 0xff, 0, 0][..]].concat();
        let odd = [&(odd.len() as i32).to_le_bytes()[..], &odd[4..]].concat();
        assert_eq!(read(&odd).unwrap(), Raw(3, odd.clone()));
        // Inside of a good document, only that part stays raw.
        let mut out = vec![];
        write(&vec![("b".into(), Raw(3, odd.clone())), ("c".into(), Int(5))], &mut out);
        assert_eq!(read(&out).unwrap(), Doc(vec![("b".into(), Raw(3, odd)), ("c".into(), Int(5))]));
        // Whatever comes, the reader ends.
        let mut dice = 7u64;
        for n in 0..20_000usize {
            let mut b = out.clone();
            for _ in 0..1 + n % 4 {
                dice = dice.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let at = (dice >> 33) as usize % b.len();
                b[at] = (dice >> 24) as u8;
            }
            b.truncate(b.len() - n % 3);
            if let Ok(v) = read(&b) {
                let mut again = vec![];
                value(&v, &mut again);
                assert_eq!(again, b[..again.len()], "what was read is written the same");
            }
        }
    }
}
