//! Databases that are added by hand, on servers that are reached through a real `ssh`.
#![cfg(unix)]
use rowcomb_app::{
    App, Window,
    data::Who,
    labels::{Nobody, Person},
};
use rowcomb_testing::{
    Container, Network,
    dns::{Dns, srv, txt},
    wait_for,
};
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

/// A real `ssh` server in front of a network, and settings of its own that stand for the user's, which a test must not touch.
struct Gate {
    dir: tempfile::TempDir,
    _server: Container,
}
impl Gate {
    fn new(net: &Network) -> Gate {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        assert!(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(at("key")).status().unwrap().success());
        let public = format!("KEY={}", fs::read_to_string(at("key.pub")).unwrap().trim());
        let setup = "apk add -q openssh-server && ssh-keygen -A && mkdir -p /root/.ssh && echo \"$KEY\" > /root/.ssh/authorized_keys && chmod -R go= /root/.ssh \
        && sed -i 's/^AllowTcpForwarding.*/AllowTcpForwarding yes/' /etc/ssh/sshd_config && sed -i 's/^root:!/root:*/' /etc/shadow && echo Welcome to the orchard > /etc/greeting && echo Banner /etc/greeting >> /etc/ssh/sshd_config && exec /usr/sbin/sshd -D -e";
        let server = Container::start("ssh", "alpine:3", 22, &["--network", &net.0, "-e", &public], &["sh", "-c", setup]);

        // This stands for the user's own settings, which a test must not touch.
        let own = format!(
            "Host gate.orchard.example nokey.orchard.example\n HostName 127.0.0.1\n Port {}\n User root\n UserKnownHostsFile {}\n StrictHostKeyChecking accept-new\n\
         Host gate.orchard.example\n IdentityFile {}\n IdentitiesOnly yes\nHost nokey.orchard.example\n IdentityFile /dev/null\n IdentitiesOnly yes\n",
            server.port,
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

        Gate { dir, _server: server }
    }
    fn at(&self, n: &str) -> std::path::PathBuf {
        self.dir.path().join(n)
    }
    fn app(&self, password: Option<&str>) -> App {
        let project = self.at("orchard");
        fs::create_dir_all(project.join(".git")).unwrap();
        let path = format!("{}:{}", self.at("bin").display(), std::env::var("PATH").unwrap());
        let mut shell = vec![("ROWCOMB_HOME", self.at("home").to_string_lossy().into_owned()), ("PATH", path)];
        shell.extend(password.map(|p| ("PGPASSWORD", p.to_string())));
        App::new(project, shell.into_iter().map(|(k, v)| (k.to_string(), v)).collect()).unwrap()
    }
    /// Whether an `ssh` of ours is still there.
    fn is_quiet(&self) -> bool {
        let left = Command::new("pgrep").args(["-f", &self.at("config").to_string_lossy()]).output().unwrap();
        left.stdout.is_empty()
    }
}
const GATE: Option<&str> = Some("gate.orchard.example");

#[test]
#[ignore = "needs Docker and ssh"]
fn with_docker_a_server_behind_ssh() {
    let net = Network::new();
    let far = Container::postgres("orchard", &["--network", &net.0, "--network-alias", "db.orchard.example"]);
    far.psql("orchard", "create table people (id int primary key, name text); insert into people values (1, 'Somebody real')");
    far.psql("orchard", "create role ann login superuser password 's3cret'");
    // Whoever comes over the network has to give a password.
    far.run(&["sh", "-c", "sed -i 's/^host all all all .*/host all all all scram-sha-256/' /var/lib/postgresql/data/pg_hba.conf"]);
    far.psql("orchard", "select pg_reload_conf()");
    let gate = Gate::new(&net);
    let (locked, open) = (gate.app(None), gate.app(Some("s3cret")));
    const URL: &str = "postgres://ann@db.orchard.example/orchard";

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
    // Without a keychain, only the program in which the password was typed knows it, and no other one afterwards.
    assert_eq!(locked.structure("far", None).unwrap().json["tables"][0]["name"], "people");
    let why = gate.app(None).structure("far", None).unwrap_err();
    assert!(why.contains("password") && !why.contains("Welcome"), "a greeting is no reason: {why}");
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
    // Whoever is the trouble is named: the server of the database as the gate sees it, or the gate itself.
    open.connect("nowhere", "postgres://ann@nowhere.orchard.example/orchard", GATE, &mut Types::new(&["x"])).unwrap();
    let why = open.structure("nowhere", None).unwrap_err();
    assert!(why.contains("no server called nowhere.orchard.example:5432, as gate.orchard.example sees it"), "{why}");
    open.connect("closed", "postgres://ann@db.orchard.example:5999/orchard", GATE, &mut Types::new(&["x"])).unwrap();
    let why = open.structure("closed", None).unwrap_err();
    assert!(why.contains("Nothing answers at db.orchard.example:5999, as gate.orchard.example sees it"), "{why}");
    open.connect("nogate", URL, Some("gate.invalid"), &mut Types::new(&["x"])).unwrap();
    let why = open.structure("nogate", None).unwrap_err();
    assert!(why.contains("There is no server called gate.invalid for ssh") && !why.contains("db.orchard.example"), "{why}");

    // No password is kept in a file, and no ssh stays behind.
    assert!(!everything_in(&gate.at("home")).contains("s3cret"));
    drop((locked, open));
    assert!(gate.is_quiet());

    let app = gate.app(None);
    assert!(app.disconnect("far", &mut Nobody).is_err());
    app.disconnect("far", &mut Types::new(&["far"])).unwrap();
    assert!(app.structure("far", None).unwrap_err().contains("far"));
}

/// As hosting companies give it: a name, and the DNS says which servers there are. All of it goes through `ssh` here, because only behind it
/// these names mean something.
#[test]
#[ignore = "needs Docker and ssh"]
fn with_docker_servers_that_the_dns_names() {
    let net = Network::new();
    let aliases = ["a", "b", "c"].map(|n| format!("{n}.orchard.example"));
    let options: Vec<&str> = ["--network", &net.0].into_iter().chain(aliases.iter().flat_map(|a| ["--network-alias", a])).collect();
    let (far, _) = Container::mongo_group("mongo:8.0", &options, "", "");
    let gate = Gate::new(&net);
    far.mongo_ask("orchard", "db.trees.insertMany([{_id: 1, kind: 'Apple'}, {_id: 2, kind: 'Pear'}], {writeConcern: {w: 3}})");

    const NAME: &str = "_mongodb._tcp.cluster0.orchard.example";
    let servers = [("c", 27019), ("b", 27018), ("a", 27017)].map(|(n, p)| srv(NAME, &format!("{n}.orchard.example"), p));
    let dns = Dns::new([&servers[..], &[txt("cluster0.orchard.example", &["replicaSet=orchard"])]].concat());
    let mut app = gate.app(None);
    app.names = vec![dns.at];
    const URL: &str = "mongodb+srv://cluster0.orchard.example/orchard?tls=false";
    let said = app.connect("far", URL, GATE, &mut Types::new(&[""])).unwrap().text;
    assert!(said.contains("treated as production") && said.contains("It can be opened"), "{said}");
    let shown = &app.list().unwrap().json["databases"][0]["address"];
    assert_eq!(shown, "mongodb://cluster0.orchard.example:27017/orchard through gate.orchard.example");

    // It works like any other: looking, a checkpoint, what changed, and the way back.
    app.label("far", "development", &mut Types::new(&["far"])).unwrap();
    app.checkpoint("far", false, &mut Types::new(&["far"]), &mut |_, _, _| {}).unwrap();
    let kinds = || far.mongo_ask("orchard", "db.trees.find().sort({_id: 1}).toArray().map((t) => t.kind).join()");
    let main = |on: u16, script: &str| far.mongo_at(on, "orchard", script);
    main(27017, "db.trees.updateOne({_id: 1}, {$set: {kind: 'Plum'}}, {writeConcern: {w: 3}})").unwrap();
    assert!(app.changes(Some("far"), None, None).unwrap().json.to_string().contains("Plum"));
    app.rollback("far", None, None, &mut Types::new(&["far"])).unwrap();
    assert_eq!(kinds(), "Apple,Pear");

    // Without the one that is written to, the others can be looked at, and nothing else.
    let two = "mongodb://b.orchard.example:27018,c.orchard.example:27019,a.orchard.example:9/orchard?replicaSet=orchard";
    let said = app.connect("two", two, GATE, &mut Types::new(&[""])).unwrap().text;
    assert!(said.contains("can only be looked at") && said.contains("a.orchard.example:9: Nothing answers"), "{said}");
    assert!(app.rows("two", "trees", &Window { limit: 5, ..Window::default() }, Who::Person).unwrap().text.contains("Pear"));
    app.label("two", "development", &mut Types::new(&["two"])).unwrap();
    let why = app.checkpoint("two", false, &mut Types::new(&["two"]), &mut |_, _, _| {}).err().unwrap();
    assert!(why.contains("can only be looked at"), "{why}");

    // The group chooses another server while Rowcomb has a connection to the old one. Nobody has to do anything about it.
    let _ = far.mongo_at(27017, "admin", "rs.stepDown(120, 10)");
    let mut now = 0;
    wait_for("another server", || {
        now = [27018, 27019]
            .into_iter()
            .find(|p| far.mongo_at(*p, "admin", "db.hello().isWritablePrimary").is_ok_and(|t| t == "true"))
            .unwrap_or(0);
        now > 0
    });
    main(now, "db.trees.deleteOne({_id: 2}, {writeConcern: {w: 3}})").unwrap();
    app.rollback("far", None, None, &mut Types::new(&["far"])).unwrap();
    assert_eq!(main(now, "db.trees.find().sort({_id: 1}).toArray().map((t) => t.kind).join()").unwrap(), "Apple,Pear");

    // What is wrong is said for each server, or once if it is the same for all.
    app.connect("other", &URL.replace("orchard?tls=false", "other?tls=false&replicaSet=meadow"), GATE, &mut Types::new(&[""])).unwrap();
    let why = app.structure("other", None).unwrap_err();
    assert!(why.contains("the group orchard, and the address names meadow") && why.matches("meadow").count() == 1, "{why}");
    let three = "mongodb://a.orchard.example:1,nowhere.orchard.example,c.orchard.example:2/orchard";
    app.connect("dead", three, GATE, &mut Types::new(&[""])).unwrap();
    let why = app.structure("dead", None).unwrap_err();
    assert!(
        why.contains("None of its 3 servers")
            && why.contains("a.orchard.example:1: Nothing answers")
            && why.contains("no server called nowhere"),
        "{why}"
    );
    drop(app);
    assert!(gate.is_quiet());
}

/// The same group on this computer, as a project names it for its developers.
#[test]
#[ignore = "needs Docker"]
fn with_docker_three_servers_on_this_computer() {
    let (c, ports) = Container::mongo_group("mongo:8.0", &[], "", "");
    c.mongo_ask("orchard", "db.trees.insertOne({_id: 1, kind: 'Apple'}, {writeConcern: {w: 3}})");
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let hosts = [ports[2], ports[0], ports[1]].map(|p| format!("localhost:{p}")).join(",");
    fs::write(dir.path().join(".env"), format!("MONGODB_URI=mongodb://{hosts}/orchard?replicaSet=orchard\n")).unwrap();
    let home = dir.path().join("home").to_string_lossy().into_owned();
    let shell = [("ROWCOMB_HOME".to_string(), home), ("PATH".to_string(), std::env::var("PATH").unwrap())];
    let app = App::new(dir.path().into(), shell.into_iter().collect()).unwrap();
    let list = app.list().unwrap();
    let one = &list.json["databases"][0];
    assert_eq!((one["name"].as_str(), one["label"].as_str()), (Some("orchard"), Some("local")), "{one}");
    assert_eq!(one["address"], format!("mongodb://{hosts}/orchard"));
    app.checkpoint("orchard", false, &mut Nobody, &mut |_, _, _| {}).unwrap();
    c.mongo_ask("orchard", "db.trees.drop()");
    app.rollback("orchard", None, None, &mut Types::new(&["orchard"])).unwrap();
    assert_eq!(c.mongo_ask("orchard", "db.trees.findOne().kind"), "Apple");
}
