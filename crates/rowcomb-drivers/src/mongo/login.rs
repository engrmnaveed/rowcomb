//! Logging in to MongoDB. The password never goes over the line, and the server has to prove that it knows it as well.
use super::{
    Mongo,
    bson::{Bson, Doc, at},
    text::hex,
};
use crate::Result;
use aws_lc_rs::{digest, hmac, pbkdf2};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use md5::{Digest as _, Md5};
use std::num::NonZeroU32;

const WRONG: &str = "The server refuses this name or password";
const FALSE: &str = "The server can't prove that it knows this password, so it may be another one than it says";

/// One of the two ways to log in that MongoDB's own users have.
struct Kind {
    name: &'static str,
    hash: &'static digest::Algorithm,
    mac: hmac::Algorithm,
    slow: pbkdf2::Algorithm,
    fewest: u32,
}
fn new() -> Kind {
    Kind { name: "SCRAM-SHA-256", hash: &digest::SHA256, mac: hmac::HMAC_SHA256, slow: pbkdf2::PBKDF2_HMAC_SHA256, fewest: 4096 }
}
/// For users that were made long ago, and at some hosting companies.
fn old() -> Kind {
    Kind {
        name: "SCRAM-SHA-1",
        hash: &digest::SHA1_FOR_LEGACY_USE_ONLY,
        mac: hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
        slow: pbkdf2::PBKDF2_HMAC_SHA1,
        fewest: 4096,
    }
}

struct Proof {
    /// Goes to the server.
    client: String,
    /// Has to come from it.
    server: Vec<u8>,
}
fn prove(k: &Kind, password: &[u8], salt: &[u8], rounds: u32, about: &str) -> Option<Proof> {
    let rounds = NonZeroU32::new(rounds).filter(|r| (k.fewest..=10_000_000).contains(&r.get()))?;
    let mut salted = vec![0; k.hash.output_len];
    pbkdf2::derive(k.slow, rounds, salt, password, &mut salted);
    let mac = |key: &[u8], text: &[u8]| hmac::sign(&hmac::Key::new(k.mac, key), text).as_ref().to_vec();
    let client = mac(&salted, b"Client Key");
    let signed = mac(digest::digest(k.hash, &client).as_ref(), about.as_bytes());
    let proof: Vec<u8> = client.iter().zip(&signed).map(|(a, b)| a ^ b).collect();
    Some(Proof { client: BASE64_STANDARD.encode(proof), server: mac(&mac(&salted, b"Server Key"), about.as_bytes()) })
}

impl Mongo {
    /// `known` are the ways that the server offers this user, if it says so.
    pub(super) fn login(&mut self, from: &str, user: &str, password: &str, known: Option<&Bson>) -> Result<()> {
        let offers = |k: &str| match known {
            Some(Bson::List(all)) => all.iter().any(|m| m.str() == Some(k)),
            _ => false,
        };
        let k = if offers("SCRAM-SHA-1") && !offers("SCRAM-SHA-256") { old() } else { new() };
        let password = if k.name == "SCRAM-SHA-1" {
            hex(&Md5::digest(format!("{user}:mongo:{password}").as_bytes()))
        } else {
            stringprep::saslprep(password).map_err(|_| "The password holds a character that isn't allowed there")?.into_owned()
        };
        let mut random = [0; 24];
        aws_lc_rs::rand::fill(&mut random).map_err(|_| "This computer gives no random numbers")?;
        let mine = BASE64_STANDARD.encode(random);
        let first = format!("n={},r={mine}", user.replace('=', "=3D").replace(',', "=2C"));
        let start: Doc = vec![
            ("saslStart".into(), Bson::Int(1)),
            ("mechanism".into(), Bson::text(k.name)),
            ("payload".into(), Bson::Binary(0, format!("n,,{first}").into_bytes())),
            ("options".into(), Bson::Doc(vec![("skipEmptyExchange".into(), Bson::Bool(true))])),
        ];
        let refused = |e: String| if e.contains("uthentication") || e.contains("auth") { WRONG.to_string() } else { e };
        let said = self.send(from, start).map_err(refused)?;
        let text = |d: &Doc| match at(d, "payload") {
            Some(Bson::Binary(_, b)) => String::from_utf8(b.clone()).ok(),
            _ => None,
        };
        let theirs = text(&said).ok_or(FALSE)?;
        let part = |t: &str, n: &str| t.split(',').find_map(|p| p.strip_prefix(n).map(String::from));
        let (all, salt, rounds) = (part(&theirs, "r=").ok_or(FALSE)?, part(&theirs, "s=").ok_or(FALSE)?, part(&theirs, "i=").ok_or(FALSE)?);
        if !all.starts_with(&mine) || all == mine {
            return Err(FALSE.into());
        }
        let end = format!("c=biws,r={all}");
        let proof = BASE64_STANDARD
            .decode(salt)
            .ok()
            .zip(rounds.parse().ok())
            .and_then(|(s, r)| prove(&k, password.as_bytes(), &s, r, &format!("{first},{theirs},{end}")))
            .ok_or(FALSE)?;
        let id = at(&said, "conversationId").cloned().unwrap_or(Bson::Int(1));
        let next = |payload: String| -> Doc {
            vec![
                ("saslContinue".into(), Bson::Int(1)),
                ("conversationId".into(), id.clone()),
                ("payload".into(), Bson::Binary(0, payload.into_bytes())),
            ]
        };
        let mut said = self.send(from, next(format!("{end},p={}", proof.client))).map_err(refused)?;
        let theirs = text(&said).and_then(|t| part(&t, "v=")).and_then(|v| BASE64_STANDARD.decode(v).ok()).ok_or(FALSE)?;
        if aws_lc_rs::constant_time::verify_slices_are_equal(&theirs, &proof.server).is_err() {
            return Err(FALSE.into());
        }
        // Older servers want to hear from us once more.
        for _ in 0..2 {
            if at(&said, "done") == Some(&Bson::Bool(true)) {
                return Ok(());
            }
            said = self.send(from, next(String::new())).map_err(refused)?;
        }
        if at(&said, "done") == Some(&Bson::Bool(true)) { Ok(()) } else { Err(FALSE.into()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples of the two specifications, RFC 7677 and MongoDB's own.
    #[test]
    fn proofs_are_those_of_the_specifications() {
        let about = "n=user,r=rOprNGfwEbeRWgbNEkqO,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096,c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0";
        let p = prove(&new(), b"pencil", &BASE64_STANDARD.decode("W22ZaJ0SNY7soEsUEjb6gQ==").unwrap(), 4096, about).unwrap();
        assert_eq!(p.client, "dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ=");
        assert_eq!(BASE64_STANDARD.encode(p.server), "6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=");
        let about = "n=user,r=fyko+d2lbbFgONRv9qkxdawL,r=fyko+d2lbbFgONRv9qkxdawLHo+Vgk7qvUOKUwuWLIWg4l/9SraGMHEE,s=rQ9ZY3MntBeuP3E1TDVC4w==,i=10000,c=biws,r=fyko+d2lbbFgONRv9qkxdawLHo+Vgk7qvUOKUwuWLIWg4l/9SraGMHEE";
        let password = hex(&Md5::digest(b"user:mongo:pencil"));
        let p = prove(&old(), password.as_bytes(), &BASE64_STANDARD.decode("rQ9ZY3MntBeuP3E1TDVC4w==").unwrap(), 10_000, about).unwrap();
        assert_eq!(p.client, "MC2T8BvbmWRckDw8oWl5IVghwCY=");
        assert_eq!(BASE64_STANDARD.encode(p.server), "UMWeI25JD1yNYZRMpZ4VHvhZ9e0=");
        assert!(prove(&new(), b"pencil", b"x", 1, "").is_none(), "a server that asks for too little work gets nothing");
    }
}
