//! Which servers on other computers are talked to, and which are refused.
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair, date_time_ymd};
use rowcomb_drivers::{Refused, Way, postgres::Postgres};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;
use std::fs;

const FAR: &str = "db.orchard.example";

fn authority() -> CertifiedIssuer<'static, KeyPair> {
    let mut p = CertificateParams::new(vec![]).unwrap();
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.distinguished_name.push(rcgen::DnType::CommonName, "Orchard Authority");
    CertifiedIssuer::self_signed(p, KeyPair::generate().unwrap()).unwrap()
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_only_a_server_that_proves_its_name_is_talked_to() {
    let c = Container::postgres("orchard", &[]);
    let files = tempfile::tempdir().unwrap();
    let ours = authority();
    fs::write(files.path().join("ca.pem"), ours.pem()).unwrap();
    // Gives the server another certificate, without starting it again.
    let show = |cert: &str, key: &KeyPair| {
        let put = format!(
            "cd /var/lib/postgresql/data && printf '%s' '{cert}' > server.crt && printf '%s' '{}' > server.key && chown postgres server.* && chmod 600 server.key",
            key.serialize_pem()
        );
        c.run(&["sh", "-c", &put]);
        c.psql("orchard", "alter system set ssl = on");
        c.psql("orchard", "select pg_reload_conf()");
        std::thread::sleep(std::time::Duration::from_millis(300));
    };
    let signed = |name: &str, years: (i32, i32)| {
        let mut p = CertificateParams::new(vec![name.to_string()]).unwrap();
        (p.not_before, p.not_after) = (date_time_ymd(years.0, 1, 1), date_time_ymd(years.1, 1, 1));
        let key = KeyPair::generate().unwrap();
        (p.signed_by(&key, &ours).unwrap().pem(), key)
    };
    let open = |more: &str, certificate: Option<&str>, unencrypted: bool| {
        let a = Address::read(&format!("postgres://postgres@{FAR}/orchard{more}")).unwrap();
        let way = Way {
            at: Some(([127, 0, 0, 1], c.port).into()),
            folder: files.path().into(),
            certificate: certificate.map(String::from),
            unencrypted,
            ..Way::default()
        };
        let done = Postgres::connect(&a, &way);
        let refused = way.refused.lock().unwrap().clone();
        (done, refused)
    };
    // The server says so, while the connection is open.
    let is_encrypted = |_: &mut Postgres| {
        let ask = "select ssl from pg_stat_ssl join pg_stat_activity using (pid) where application_name = 'rowcomb'";
        match c.psql("orchard", ask).as_str() {
            "t" => true,
            "f" => false,
            other => panic!("one connection was expected: {other}"),
        }
    };
    let refuses = |what: &str, more: &str, why: &str| {
        let (done, refused) = open(more, None, false);
        let said = done.err().unwrap_or_else(|| panic!("{what} was accepted"));
        assert!(said.contains(why), "{what}: {said}");
        let Some(Refused::Certificate { print, .. }) = refused else { panic!("{what}: {refused:?}") };
        print
    };
    const CA: &str = "?sslrootcert=ca.pem";

    // Without encryption, whatever the address asks for.
    for more in ["", "?sslmode=disable", "?sslmode=prefer", "?sslmode=require"] {
        let (done, refused) = open(more, None, false);
        assert!(done.is_err_and(|e| e.contains("no encryption")) && refused == Some(Refused::Unencrypted), "{more}");
    }
    assert!(!is_encrypted(&mut open("", None, true).0.unwrap()));

    let (good, key) = signed(FAR, (2020, 2090));
    show(&good, &key);
    assert!(is_encrypted(&mut open(CA, None, false).0.unwrap()));
    for more in ["", "?sslmode=disable", "?sslmode=require", "?sslmode=verify-ca"] {
        refuses("one that only the server's owner has signed", more, "Nobody whom this computer trusts");
    }
    // Whoever has accepted a server without encryption gets it as soon as there is some.
    assert!(is_encrypted(&mut open("", None, true).0.unwrap()));

    let (old, key) = signed(FAR, (2020, 2021));
    show(&old, &key);
    refuses("an expired one", CA, "expired");
    let (early, key) = signed(FAR, (2080, 2090));
    show(&early, &key);
    refuses("one for later", CA, "isn't valid yet");
    let (other, key) = signed("db.meadow.example", (2020, 2090));
    show(&other, &key);
    refuses("one for another name", CA, "another name");
    // An authority of the same name, but not ours.
    let theirs = authority();
    let key = KeyPair::generate().unwrap();
    show(&CertificateParams::new(vec![FAR.to_string()]).unwrap().signed_by(&key, &theirs).unwrap().pem(), &key);
    refuses("one from somebody who only has the same name", CA, "refused");

    // One that the server has made for itself, as most do. After a look at it, the user can accept exactly this one.
    let key = KeyPair::generate().unwrap();
    show(&CertificateParams::new(vec![FAR.to_string()]).unwrap().self_signed(&key).unwrap().pem(), &key);
    let print = refuses("one that nobody signed", "", "refused");
    assert_eq!(print.len(), 95, "{print}");
    let shown = c.run(&["sh", "-c", "sed '1d;$d' /var/lib/postgresql/data/server.crt | base64 -d | sha256sum | cut -c1-64"]);
    assert_eq!(print.replace(':', "").to_lowercase(), shown, "the fingerprint is the one that others see");
    assert!(is_encrypted(&mut open("", Some(&print), false).0.unwrap()));
    // The next one isn't accepted because the last one was.
    let key = KeyPair::generate().unwrap();
    show(&CertificateParams::new(vec![FAR.to_string()]).unwrap().self_signed(&key).unwrap().pem(), &key);
    let (done, _) = open("", Some(&print), false);
    assert!(done.is_err_and(|e| e.contains("isn't the one that you accepted")));
}
