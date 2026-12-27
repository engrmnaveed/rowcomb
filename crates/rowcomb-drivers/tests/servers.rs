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

/// MongoDB speaks with encryption or without, and never says which. So there is nothing to ask for first.
#[test]
#[ignore = "needs Docker"]
fn with_docker_a_mongodb_far_away_has_to_prove_its_name_as_well() {
    use rowcomb_drivers::{Keep as _, mongo::Mongo};
    let (ours, key) = (authority(), KeyPair::generate().unwrap());
    let cert = CertificateParams::new(vec![FAR.to_string()]).unwrap().signed_by(&key, &ours).unwrap();
    let files = tempfile::tempdir().unwrap();
    fs::write(files.path().join("ca.pem"), ours.pem()).unwrap();
    let (pem, ca) = (format!("PEM={}{}", cert.pem(), key.serialize_pem()), format!("CA={}", ours.pem()));
    let run = "printf '%s' \"$PEM\" > /tmp/server.pem && printf '%s' \"$CA\" > /tmp/ca.pem && exec mongod --bind_ip_all --wiredTigerCacheSizeGB 0.25 --tlsMode requireTLS --tlsCertificateKeyFile /tmp/server.pem --tlsCAFile /tmp/ca.pem --tlsAllowConnectionsWithoutCertificates";
    let c = Container::start(
        "mongo",
        "mongo:8.0",
        27017,
        &["--memory", "1g", "--tmpfs", "/data/db", "-e", &pem, "-e", &ca],
        &["bash", "-c", run],
    );
    let open = |host: &str, more: &str, certificate: Option<&str>, unencrypted: bool| {
        let way = Way {
            at: Some(([127, 0, 0, 1], c.port).into()),
            folder: files.path().into(),
            certificate: certificate.map(String::from),
            unencrypted,
            ..Way::default()
        };
        let done = Mongo::connect(&Address::read(&format!("mongodb://{host}/orchard{more}")).unwrap(), &way)
            .map(|mut m| m.tables().unwrap().len());
        (done, way.refused.lock().unwrap().clone())
    };
    rowcomb_testing::wait_for("MongoDB", || open(FAR, "?tls=true&tlsCAFile=ca.pem", None, false).0.is_ok());
    assert_eq!(open(FAR, "?tlsCAFile=ca.pem", None, false).0, Ok(0), "to another computer it is encrypted without being asked");
    for more in ["", "?tls=true", "?ssl=true", "?tls=true&tlsInsecure=true", "?tls=true&tlsAllowInvalidCertificates=true"] {
        let (done, refused) = open(FAR, more, None, false);
        assert!(done.is_err_and(|e| e.contains("Nobody whom this computer trusts")), "{more}");
        let Some(Refused::Certificate { print, .. }) = refused else { panic!("{more}: {refused:?}") };
        assert_eq!(open(FAR, more, Some(&print), false).0, Ok(0), "{more}, after the user has accepted exactly this one");
    }
    assert!(open("db.meadow.example", "?tls=true&tlsCAFile=ca.pem", None, false).0.is_err_and(|e| e.contains("another name")));
    // On this computer any certificate will do, but the address has to ask for it.
    assert_eq!(open("localhost", "?tls=true", None, false).0, Ok(0));
    assert!(open("localhost", "", None, false).0.is_err_and(|e| e.contains("?tls=true")));
}
