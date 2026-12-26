//! A real tunnel to a real database. From this computer, both look the same as a local one.
use rowcomb_testing::{Container, Network, wait_for};
use serde_json::Value;
use std::{
    fs,
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
};

struct Tunnel(Child);
impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn rowcomb(dir: &Path, args: &[&str]) -> Value {
    let out =
        Command::new(env!("CARGO_BIN_EXE_rowcomb")).args(args).current_dir(dir).env("ROWCOMB_HOME", dir.join("home")).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
#[ignore = "needs Docker and ssh"]
fn with_docker_a_tunnel_is_told_from_a_local_database() {
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("key");
    let made = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(&key).status().unwrap();
    assert!(made.success());
    let public = format!("KEY={}", fs::read_to_string(dir.path().join("key.pub")).unwrap().trim());

    let net = Network::new();
    let on = ["--network", &net.0];
    let far = Container::postgres("orchard", &on);
    let near = Container::postgres("orchard_dev", &[]);
    let setup = "apk add -q openssh-server && ssh-keygen -A && mkdir -p /root/.ssh && echo \"$KEY\" > /root/.ssh/authorized_keys && chmod -R go= /root/.ssh \
        && sed -i 's/^AllowTcpForwarding.*/AllowTcpForwarding yes/' /etc/ssh/sshd_config && sed -i 's/^root:!/root:*/' /etc/shadow && exec /usr/sbin/sshd -D -e";
    let server = Container::start("ssh", "alpine:3", 22, &[&on[..], &["-e", &public]].concat(), &["sh", "-c", setup]);
    let to = format!("tcp-connect:{}:5432", far.name);
    let passes_on = Container::start("socat", "alpine/socat", 5432, &on, &["tcp-listen:5432,fork,reuseaddr", &to]);

    // A free port, for the tunnel's end on this computer.
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let ssh = || {
        let mut c = Command::new("ssh");
        c.args([
            "-F",
            "none",
            "-o",
            "UserKnownHostsFile=/dev/null",
            "-o",
            "StrictHostKeyChecking=no",
            "-o",
            "BatchMode=yes",
            "-o",
            "LogLevel=ERROR",
        ]);
        c.arg("-i")
            .arg(&key)
            .args(["-p", &server.port.to_string(), "root@127.0.0.1"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::null());
        c
    };
    wait_for("the SSH server", || ssh().arg("true").status().unwrap().success());
    let _tunnel = Tunnel(ssh().args(["-N", "-L", &format!("127.0.0.1:{port}:{}:5432", far.name)]).spawn().unwrap());
    wait_for("the tunnel", || TcpStream::connect(("127.0.0.1", port)).is_ok());

    let project = dir.path().join("orchard");
    fs::create_dir_all(project.join(".git")).unwrap();
    let url = |port: u16, name: &str| format!("postgres://postgres@localhost:{port}/{name}");
    fs::write(
        project.join(".env"),
        format!("A_URL={}\nB_URL={}\nC_URL={}\n", url(port, "far"), url(near.port, "near"), url(passes_on.port, "passed_on")),
    )
    .unwrap();

    let all = rowcomb(&project, &["list"]);
    let label = |name: &str| all["databases"].as_array().unwrap().iter().find(|d| d["name"] == name).unwrap()["label"].clone();
    assert_eq!(label("near"), "local", "{all:#}");
    assert_eq!((label("far"), label("passed_on")), (Value::Null, Value::Null), "{all:#}");

    let answer = |port: u16| rowcomb(&project, &["guard", &format!("psql {} -c 'drop table trees'", url(port, "orchard"))]);
    assert_eq!(
        (answer(near.port)["answer"].clone(), answer(port)["answer"].clone()),
        ("allow".into(), "refuse".into()),
        "{:#}",
        answer(port)
    );
}
