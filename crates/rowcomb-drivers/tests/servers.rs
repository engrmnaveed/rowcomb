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

/// Some servers let nobody in who has no certificate, and take that in the place of a password.
#[test]
#[ignore = "needs Docker"]
fn with_docker_the_user_has_a_certificate_too() {
    let c = Container::postgres("orchard", &[]);
    let files = tempfile::tempdir().unwrap();
    let ours = authority();
    let put = |name: &str, text: &str| fs::write(files.path().join(name), text).unwrap();
    let signed = |name: &str| {
        let mut p = CertificateParams::new(vec![name.to_string()]).unwrap();
        p.distinguished_name = rcgen::DistinguishedName::new();
        p.distinguished_name.push(rcgen::DnType::CommonName, name);
        let key = KeyPair::generate().unwrap();
        (p.signed_by(&key, &ours).unwrap().pem(), key.serialize_pem())
    };
    put("ca.pem", &ours.pem());
    let (server, key) = signed(FAR);
    for who in ["ann", "bo"] {
        let (certificate, key) = signed(who);
        put(&format!("{who}.crt"), &certificate);
        put(&format!("{who}.key"), &key);
    }
    put("locked.key", "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----\n");
    let rules = "local all all trust\nhost all all 127.0.0.1/32 trust\nhostssl all all all cert\n";
    let set = format!(
        "cd /var/lib/postgresql/data && printf '%s' '{server}' > server.crt && printf '%s' '{key}' > server.key && printf '%s' '{}' > root.crt && printf '%b' '{rules}' > pg_hba.conf && chown postgres server.* root.crt && chmod 600 server.key",
        ours.pem()
    );
    c.run(&["sh", "-c", &set]);
    c.psql("orchard", "create role ann login");
    c.psql("orchard", "alter system set ssl = on");
    c.psql("orchard", "alter system set ssl_ca_file = 'root.crt'");
    c.psql("orchard", "select pg_reload_conf()");
    std::thread::sleep(std::time::Duration::from_millis(400));
    let open = |more: &str| {
        let a = Address::read(&format!("postgres://ann@{FAR}/orchard?sslrootcert=ca.pem{more}")).unwrap();
        let shell = [("HOME".to_string(), files.path().to_string_lossy().into_owned())].into();
        Postgres::connect(&a, &Way { at: Some(([127, 0, 0, 1], c.port).into()), folder: files.path().into(), shell, ..Way::default() })
            .map(drop)
    };
    open("&sslcert=ann.crt&sslkey=ann.key").unwrap();
    open("&sslcert=~/ann.crt&sslkey=~/ann.key").unwrap();
    for (more, why) in [
        ("", "certificate"),
        ("&sslcert=bo.crt&sslkey=bo.key", "ann"),
        ("&sslcert=ann.crt&sslkey=bo.key", "can't be used"),
        ("&sslkey=ann.key", "no certificate"),
        ("&sslcert=ann.crt&sslkey=locked.key", "password of its own"),
        ("&sslcert=none.crt&sslkey=ann.key", "can't be read"),
    ] {
        let said = open(more).expect_err(more);
        assert!(said.contains(why), "{more}: {said}");
    }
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

/// The way to a hosting company: the DNS names the servers, each one has to prove its name, and one of them is written to.
#[test]
#[ignore = "needs Docker"]
fn with_docker_every_server_of_a_group_has_to_prove_its_name() {
    use rowcomb_drivers::{
        Driver as _, Keep as _,
        mongo::{Candidate, Mongo},
        names,
    };
    use rowcomb_testing::dns::{Dns, srv, txt};
    let (ours, key) = (authority(), KeyPair::generate().unwrap());
    // The third one shows a certificate that wasn't made for it.
    let its = ["a.orchard.example".to_string(), "b.orchard.example".to_string()];
    let cert = CertificateParams::new(its.to_vec()).unwrap().signed_by(&key, &ours).unwrap();
    let files = tempfile::tempdir().unwrap();
    fs::write(files.path().join("ca.pem"), ours.pem()).unwrap();
    let (pem, ca) = (format!("PEM={}{}", cert.pem(), key.serialize_pem()), format!("CA={}", ours.pem()));
    let (c, ports) = Container::mongo_group(
        "mongo:8.0",
        &["-e", &pem, "-e", &ca],
        "printf '%s' \"$PEM\" > /tmp/server.pem; printf '%s' \"$CA\" > /tmp/ca.pem;",
        "--tlsMode preferTLS --tlsCertificateKeyFile /tmp/server.pem --tlsCAFile /tmp/ca.pem --tlsAllowConnectionsWithoutCertificates --tlsAllowInvalidHostnames",
    );
    c.mongo_ask("admin", "db.createUser({user: 'ann', pwd: 's3cret', roles: ['root']}, {w: 3})");
    let name = "_mongodb._tcp.cluster0.orchard.example";
    let servers = ["a", "b", "c"].iter().zip(27017..).map(|(n, p)| srv(name, &format!("{n}.orchard.example"), p));
    let text = txt("cluster0.orchard.example", &["authSource=admin&replicaSet=orchard"]);
    let dns = Dns::new(servers.chain([text]).collect());
    let open = |which: &[usize], more: &str, accepted: Option<String>| {
        let address = Address::read(&format!("mongodb+srv://ann:s3cret@cluster0.orchard.example/orchard?retryWrites=true{more}")).unwrap();
        let all = names::each(&address, &[dns.at]).unwrap();
        assert_eq!(all.len(), 3);
        let candidate = |i: &usize| {
            let way = Way {
                at: Some(([127, 0, 0, 1], ports[*i]).into()),
                folder: files.path().into(),
                certificate: accepted.clone(),
                ..Way::default()
            };
            let i = *i;
            Candidate { address: all[i].clone(), open: Box::new(move || Ok((way, i))) }
        };
        Mongo::choose(which.iter().map(candidate).collect())
    };
    let taken = open(&[2, 1, 0], "&tlsCAFile=ca.pem", None).map_err(|f| f.into_iter().map(|f| f.why).collect::<Vec<_>>()).unwrap();
    let (mut m, i) = (taken.mongo, taken.kept);
    assert_eq!((i, m.tables().is_ok(), m.pulse().is_ok()), (0, true, true));
    // Nobody vouches for them, or the certificate is for somebody else. Then nobody gets the password.
    for (which, more, says) in [(&[0, 1, 2][..], "", "Nobody whom this computer trusts"), (&[2], "&tlsCAFile=ca.pem", "another name")] {
        let failures = open(which, more, None).err().unwrap();
        assert_eq!(failures.len(), which.len());
        for f in failures {
            assert!(f.why.contains(says) && matches!(f.refused, Some(Refused::Certificate { .. })), "{}", f.why);
        }
    }
    let Some(Refused::Certificate { print, .. }) = open(&[2], "&tlsCAFile=ca.pem", None).err().unwrap().remove(0).refused else { panic!() };
    assert_eq!(open(&[2], "", Some(print)).ok().map(|r| r.kept), Some(2), "after the user has accepted exactly this one");
}
