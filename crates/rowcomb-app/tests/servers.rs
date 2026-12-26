//! Databases that are added by hand, on servers that are reached through a real `ssh`.
#![cfg(unix)]
use rowcomb_app::{
    App, Window,
    data::Who,
    labels::{Nobody, Person},
};
use rowcomb_testing::{Container, Network, wait_for};
use std::{collections::VecDeque, fs, os::unix::fs::PermissionsExt as _, path::Path, process::Command};

/// A person who types one answer after the other.
struct Types(VecDeque<&'static str>, String);
impl Types {
    fn new(all: &[&'static str]) -> Types {
        Types(all.iter().copied().collect(), String::new())
    }
}
impl Person for Types {
    fn ask(&mut self, question: &str) -> Option<String> {
        self.1 += question;
        self.0.pop_front().map(String::from)
    }
}

fn everything_in(dir: &Path) -> String {
    let all = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    all.map(|p| if p.is_dir() { everything_in(&p) } else { String::from_utf8_lossy(&fs::read(p).unwrap()).into_owned() }).collect()
}

#[test]
#[ignore = "needs Docker and ssh"]
fn with_docker_a_server_behind_ssh() {
    let dir = tempfile::tempdir().unwrap();
    let at = |n: &str| dir.path().join(n);
    assert!(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(at("key")).status().unwrap().success());
    let public = format!("KEY={}", fs::read_to_string(at("key.pub")).unwrap().trim());
    let net = Network::new();
    let far = Container::postgres("orchard", &["--network", &net.0, "--network-alias", "db.orchard.example"]);
    far.psql("orchard", "create table people (id int primary key, name text); insert into people values (1, 'Somebody real')");
    far.psql("orchard", "create role ann login superuser password 's3cret'");
    // Whoever comes over the network has to give a password.
    far.run(&["sh", "-c", "sed -i 's/^host all all all .*/host all all all scram-sha-256/' /var/lib/postgresql/data/pg_hba.conf"]);
    far.psql("orchard", "select pg_reload_conf()");
    let setup = "apk add -q openssh-server && ssh-keygen -A && mkdir -p /root/.ssh && echo \"$KEY\" > /root/.ssh/authorized_keys && chmod -R go= /root/.ssh \
        && sed -i 's/^AllowTcpForwarding.*/AllowTcpForwarding yes/' /etc/ssh/sshd_config && sed -i 's/^root:!/root:*/' /etc/shadow && exec /usr/sbin/sshd -D -e";
    let gate = Container::start("ssh", "alpine:3", 22, &["--network", &net.0, "-e", &public], &["sh", "-c", setup]);

    // This stands for the user's own settings, which a test must not touch.
    let own = format!(
        "Host gate.orchard.example nokey.orchard.example\n HostName 127.0.0.1\n Port {}\n User root\n UserKnownHostsFile {}\n StrictHostKeyChecking accept-new\n\
         Host gate.orchard.example\n IdentityFile {}\n IdentitiesOnly yes\nHost nokey.orchard.example\n IdentityFile /dev/null\n IdentitiesOnly yes\n",
        gate.port,
        at("known").display(),
        at("key").display()
    );
    fs::write(at("config"), own).unwrap();
    let ssh = Command::new("sh").args(["-c", "command -v ssh"]).output().unwrap();
    fs::create_dir(at("bin")).unwrap();
    fs::write(
        at("bin/ssh"),
        format!("#!/bin/sh\nexec {} -F '{}' \"$@\"\n", String::from_utf8_lossy(&ssh.stdout).trim(), at("config").display()),
    )
    .unwrap();
    fs::set_permissions(at("bin/ssh"), fs::Permissions::from_mode(0o755)).unwrap();
    wait_for("the SSH server", || {
        Command::new(at("bin/ssh")).args(["-o", "BatchMode=yes", "gate.orchard.example", "true"]).output().unwrap().status.success()
    });

    let project = at("orchard");
    fs::create_dir_all(project.join(".git")).unwrap();
    let app = |password: Option<&str>| {
        let path = format!("{}:{}", at("bin").display(), std::env::var("PATH").unwrap());
        let mut shell = vec![("ROWCOMB_HOME", at("home").to_string_lossy().into_owned()), ("PATH", path)];
        shell.extend(password.map(|p| ("PGPASSWORD", p.to_string())));
        App::new(project.clone(), shell.into_iter().map(|(k, v)| (k.to_string(), v)).collect()).unwrap()
    };
    let (locked, open) = (app(None), app(Some("s3cret")));
    const URL: &str = "postgres://ann@db.orchard.example/orchard";
    const GATE: Option<&str> = Some("gate.orchard.example");

    // An agent can't add one, and nothing that ssh would take as an option gets through.
    assert!(locked.connect("far", URL, GATE, &mut Nobody).unwrap_err().contains("Only a person"));
    for bad in ["-oProxyCommand=touch /tmp/x", "a b", "", "x;y", "$(x)"] {
        assert!(locked.connect("far", URL, Some(bad), &mut Types::new(&["s3cret"])).unwrap_err().contains("no name of a server"), "{bad}");
    }
    let mut ann = Types::new(&["s3cret"]);
    let said = locked.connect("far", URL, GATE, &mut ann).unwrap().text;
    assert!(
        ann.1.contains("Password of ann") && said.contains("treated as production") && said.contains("no keychain"),
        "{} {said}",
        ann.1
    );
    assert!(locked.connect("far", URL, GATE, &mut Types::new(&["s3cret"])).unwrap_err().contains("another database"));
    let list = locked.list().unwrap();
    assert_eq!((list.json["databases"][0]["name"].as_str(), list.json["databases"][0]["added"].as_bool()), (Some("far"), Some(true)));
    assert!(list.text.contains("through gate.orchard.example"), "{}", list.text);

    // Through the gate, and as production, until somebody says what it is.
    let window = Window { limit: 5, ..Window::default() };
    assert!(locked.structure("far", None).unwrap_err().contains("password"));
    assert_eq!(open.structure("far", None).unwrap().json["tables"][0]["name"], "people");
    assert!(open.rows("far", "people", &window, Who::Somebody).unwrap_err().contains("treated as production"));
    assert!(open.rows("far", "people", &window, Who::Person).unwrap().text.contains("Somebody real"));
    // A connection that is used again needs no second tunnel, and takes a tenth of the time.
    let start = std::time::Instant::now();
    open.structure("far", None).unwrap();
    assert!(start.elapsed().as_millis() < 200, "{:?}", start.elapsed());

    // Checkpoints copy rows to this computer, so the user is asked once.
    open.label("far", "development", &mut Types::new(&["far"])).unwrap();
    assert!(open.checkpoint("far", false, &mut Nobody, &mut |_, _, _| {}).err().unwrap().contains("copies its rows"));
    assert!(open.checkpoint("far", false, &mut Types::new(&["no"]), &mut |_, _, _| {}).is_err());
    let mut ann = Types::new(&["far"]);
    open.checkpoint("far", false, &mut ann, &mut |_, _, _| {}).unwrap();
    assert!(ann.1.contains("on another computer") && ann.1.contains("KB"), "{}", ann.1);
    open.checkpoint("far", false, &mut Nobody, &mut |_, _, _| {}).unwrap();
    far.psql("orchard", "delete from people");
    open.rollback("far", None, None, &mut Types::new(&["far"])).unwrap();
    assert_eq!(far.psql("orchard", "select name from people"), "Somebody real");

    // What ssh has to say reaches the user.
    open.connect("nokey", URL, Some("nokey.orchard.example"), &mut Types::new(&["x"])).unwrap();
    let why = open.structure("nokey", None).unwrap_err();
    assert!(why.contains("ssh says:") && why.contains("Permission denied") && why.contains("ssh nokey.orchard.example"), "{why}");
    open.connect("nowhere", "postgres://ann@nowhere.orchard.example/orchard", GATE, &mut Types::new(&["x"])).unwrap();
    assert!(open.structure("nowhere", None).unwrap_err().contains("ssh says:"));

    // No password is kept in a file, and no ssh stays behind.
    assert!(!everything_in(&at("home")).contains("s3cret"));
    drop((locked, open));
    let left = Command::new("pgrep").args(["-f", &at("config").to_string_lossy()]).output().unwrap();
    assert!(left.stdout.is_empty(), "{}", String::from_utf8_lossy(&left.stdout));

    let app = app(None);
    assert!(app.disconnect("far", &mut Nobody).is_err());
    app.disconnect("far", &mut Types::new(&["far"])).unwrap();
    assert!(app.structure("far", None).unwrap_err().contains("far"));
}
