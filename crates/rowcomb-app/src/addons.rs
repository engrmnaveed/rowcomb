//! Add-ons: programs that others have made, and that only some people need. They are no part of Rowcomb's package, because that has to stay
//! small. One is fetched when somebody first needs it, after they have seen how large it is and have said yes.
//!
//! Its address and its checksum are written here, so nothing in a project, and nobody on the way, can bring another program in its place.
use crate::{
    Answer, App, Result, VERSION,
    connections::only_a_person,
    data::{Who, size},
    labels::Person,
};
use rowcomb_drivers::tls::fingerprint;
use rowcomb_reach::{Database, address::Kind};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

/// The version of DuckDB's own program. A new one gets new sums, and is tried with `scripts/check.sh` first.
const DUCKDB: &str = "2.0.1";
struct Package {
    file: &'static str,
    bytes: u64,
    sum: &'static str,
    /// How large it is once it is unpacked, where somebody has looked.
    unpacked: Option<u64>,
}
const fn of(file: &'static str, bytes: u64, sum: &'static str, unpacked: Option<u64>) -> Package {
    Package { file, bytes, sum, unpacked }
}
/// As DuckDB's makers have published them at GitHub.
const PACKAGES: [Package; 8] = [
    of("duckdb-cli-osx-arm64.tar.gz", 19_349_951, "7809dc1ea9215db53f76bdd539e38186c2310b6a3b5800581bf65876048556aa", Some(66_039_328)),
    of("duckdb-cli-osx-amd64.tar.gz", 21_684_907, "f63131b6e1e69ded1a55e0b96f2f1d77658e4cf5b666346487c927820a4d53c5", None),
    of("duckdb-cli-linux-amd64.tar.gz", 24_797_496, "b676268be4d39e4e41a904442c9796c9914e645cc085c7505f048f2c992b5eca", None),
    of("duckdb-cli-linux-arm64.tar.gz", 22_648_356, "84e37891fcc45c887e30220f51a4914995cd8174139e87f8efd311ac83c956a7", None),
    of("duckdb-cli-linux-amd64-musl.tar.gz", 23_279_074, "a4b71ca703c143b1ee198a1d2d4c49778fc6660157098782acb94973a3ebcea1", None),
    of("duckdb-cli-linux-arm64-musl.tar.gz", 21_126_553, "70b9c629688ba8a76e15021b4b9e2ee5687e04d835d2d2f14367ea698bcca913", None),
    of("duckdb-cli-windows-amd64.tar.gz", 19_951_699, "8e40d1e9c53dfd70dd671c1f886506211bd054272e7eed35e8aa979ad7bcc9b7", None),
    of("duckdb-cli-windows-arm64.tar.gz", 18_557_617, "7187649c2f9c17a3a555c177a65b98bfda5298bb75bd5302501899146346ea67", None),
];

/// The package for this computer, if there is one.
fn package() -> Option<&'static Package> {
    let arm = match std::env::consts::ARCH {
        "aarch64" => true,
        "x86_64" => false,
        _ => return None,
    };
    let name = match (std::env::consts::OS, arm) {
        ("macos", true) => "osx-arm64",
        ("macos", false) => "osx-amd64",
        ("windows", true) => "windows-arm64",
        ("windows", false) => "windows-amd64",
        // Rowcomb itself runs with either library of C, and DuckDB's program needs the one that is here.
        ("linux", true) if Path::new("/lib/ld-linux-aarch64.so.1").exists() => "linux-arm64",
        ("linux", true) => "linux-arm64-musl",
        ("linux", false) if Path::new("/lib64/ld-linux-x86-64.so.2").exists() => "linux-amd64",
        ("linux", false) => "linux-amd64-musl",
        _ => return None,
    };
    PACKAGES.iter().find(|p| p.file == format!("duckdb-cli-{name}.tar.gz"))
}
fn address(p: &Package) -> String {
    format!("https://github.com/duckdb/duckdb/releases/download/v{DUCKDB}/{}", p.file)
}
fn sum(file: &Path) -> Result<String> {
    let all = fs::read(file).map_err(|e| format!("{} can't be read: {e}", file.display()))?;
    Ok(fingerprint(&all).replace(':', "").to_lowercase())
}

/// What is being fetched right now.
#[derive(Default)]
pub(crate) struct Fetching {
    file: PathBuf,
    of: u64,
    busy: bool,
    child: Option<Child>,
    stopped: bool,
    why: Option<String>,
}

impl App {
    fn addons_folder(&self) -> PathBuf {
        self.places.state.join("addons")
    }
    fn duckdb_at(&self) -> PathBuf {
        self.addons_folder().join(format!("duckdb-{DUCKDB}")).join(if cfg!(windows) { "duckdb.exe" } else { "duckdb" })
    }
    /// DuckDB's own program, if it is here.
    pub fn duckdb(&self) -> Option<PathBuf> {
        Some(self.duckdb_at()).filter(|p| p.is_file())
    }
    /// The add-on that this database needs and that isn't here.
    pub fn missing_addon(&self, d: &Database) -> Option<&'static str> {
        (d.address.kind == Kind::DuckDb && self.duckdb().is_none()).then_some("duckdb")
    }
    /// The same, or how to get it.
    pub(crate) fn needs_duckdb(&self, name: &str) -> Result<PathBuf> {
        let how = "rowcomb addon add duckdb";
        self.duckdb().ok_or_else(|| {
            format!("{name} is a file of DuckDB, and Rowcomb opens those with an add-on that isn't here yet. The user can get it in their own terminal: {how}")
        })
    }

    /// Every add-on there is, whether it is here, and how far it is if it is being fetched.
    pub fn addons(&self) -> Value {
        let p = package();
        let now = self.fetching.lock().unwrap_or_else(|e| e.into_inner());
        let going = now.busy.then(|| json!({"bytes": fs::metadata(&now.file).map_or(0, |m| m.len()), "of": now.of}));
        let here = self.duckdb();
        let duckdb = json!({
            "name": "duckdb",
            "title": "DuckDB",
            "version": DUCKDB,
            "for": "files of DuckDB",
            "here": here.is_some(),
            "takes": here.and_then(|p| fs::metadata(p).ok()).map(|m| m.len()).or(p.and_then(|p| p.unpacked)),
            "package": p.map(|p| p.bytes),
            "from": p.map(address),
            "going": going,
            "why": if p.is_none() { Some("DuckDB's makers have no program for this kind of computer".to_string()) } else { now.why.clone() },
        });
        json!({"version": VERSION, "addons": [duckdb]})
    }

    /// `rowcomb addon`
    pub fn list_addons(&self) -> Answer {
        let json = self.addons();
        let a = &json["addons"][0];
        let bytes = |n: &str| size(a[n].as_i64().unwrap_or(0));
        let text = if a["here"] == true {
            format!(
                "DuckDB {DUCKDB}, for files of DuckDB. It is here, and takes {}. To remove it: rowcomb addon remove duckdb",
                bytes("takes")
            )
        } else {
            format!("DuckDB {DUCKDB}, for files of DuckDB. It isn't here. To get it, {}: rowcomb addon add duckdb", bytes("package"))
        };
        Answer { json, text }
    }

    /// Fetches it after a yes, or takes the package from a file that somebody has downloaded in another way.
    pub fn add_addon(&self, name: &str, file: Option<&Path>, person: &mut dyn Person, told: &mut dyn FnMut(u64, u64)) -> Result<Answer> {
        known(name)?;
        let p = package().ok_or("DuckDB's makers have no program for this kind of computer")?;
        if self.duckdb().is_some() {
            return Ok(Answer { text: format!("DuckDB {DUCKDB} is here already"), ..self.list_addons() });
        }
        if !person.is_there() {
            return Err(only_a_person("rowcomb addon add duckdb"));
        }
        if file.is_none() {
            let more = p.unpacked.map_or(String::new(), |n| format!(", and {} once it is unpacked", size(n as i64)));
            let question = format!(
                "DuckDB's own program, version {DUCKDB}, opens files of DuckDB for Rowcomb.\nIt comes from its makers at GitHub: {}\nIt is {}{more}, and goes into {}.\nRowcomb checks that it is exactly the one it was tested with. Nothing else is sent or fetched.\nFetch it? (yes or no) ",
                address(p),
                size(p.bytes as i64),
                self.addons_folder().display()
            );
            match person.ask(&question) {
                Some(a) if ["y", "yes"].contains(&a.trim().to_lowercase().as_str()) => {}
                _ => return Err("Nothing was fetched".into()),
            }
        }
        self.fetch(p, file, told)?;
        let at = self.duckdb_at();
        Ok(Answer { text: format!("DuckDB {DUCKDB} is here, in {}", at.parent().unwrap_or(&at).display()), json: self.addons() })
    }

    /// The same from the page, and only from one that a person has opened. It ends when all is done, and meanwhile `addons` says how far it is.
    pub fn addon_on_page(&self, name: &str, what: &str, who: Who) -> Result<Value> {
        known(name)?;
        if who != Who::Person {
            return Err(only_a_person(&format!("rowcomb addon {} {name}", if what == "remove" { what } else { "add" })));
        }
        match what {
            "add" if self.duckdb().is_none() => {
                let p = package().ok_or("DuckDB's makers have no program for this kind of computer")?;
                if !self.begin(p) {
                    self.fetch_begun(p, None, &mut |_, _| {})?;
                }
            }
            "add" => {}
            "stop" => {
                if let Ok(mut now) = self.fetching.lock() {
                    now.stopped = true;
                    now.child.iter_mut().for_each(|c| drop(c.kill()));
                }
            }
            "remove" => self.remove()?,
            _ => return Err("Rowcomb doesn't know this".into()),
        }
        Ok(self.addons())
    }

    pub fn remove_addon(&self, name: &str, person: &mut dyn Person) -> Result<Answer> {
        known(name)?;
        if !person.is_there() {
            return Err(only_a_person("rowcomb addon remove duckdb"));
        }
        if self.duckdb().is_none() {
            return Err("DuckDB isn't here, so there is nothing to remove".into());
        }
        self.remove()?;
        Ok(Answer { text: "Removed DuckDB. Your databases and their checkpoints stay".into(), json: self.addons() })
    }
    fn remove(&self) -> Result<()> {
        if self.fetching.lock().is_ok_and(|n| n.busy) {
            return Err("It is being fetched right now. Stop that first".into());
        }
        match fs::remove_dir_all(self.addons_folder()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("It can't be removed: {e}")),
            _ => Ok(()),
        }
    }

    /// Whether somebody else is fetching it already. If not, it begins now.
    fn begin(&self, p: &Package) -> bool {
        let mut now = self.fetching.lock().unwrap_or_else(|e| e.into_inner());
        let busy = now.busy;
        if !busy {
            *now = Fetching { of: p.bytes, busy: true, ..Fetching::default() };
        }
        busy
    }
    fn fetch(&self, p: &'static Package, file: Option<&Path>, told: &mut dyn FnMut(u64, u64)) -> Result<()> {
        if self.begin(p) {
            return Err("It is being fetched already".into());
        }
        self.fetch_begun(p, file, told)
    }
    fn fetch_begun(&self, p: &'static Package, file: Option<&Path>, told: &mut dyn FnMut(u64, u64)) -> Result<()> {
        let done = self.get(p, file, told);
        if let Ok(mut now) = self.fetching.lock() {
            let why = done.as_ref().err().filter(|_| !now.stopped).cloned();
            *now = Fetching { why, ..Fetching::default() };
        }
        done
    }

    fn get(&self, p: &Package, file: Option<&Path>, told: &mut dyn FnMut(u64, u64)) -> Result<()> {
        let all = self.addons_folder();
        fs::create_dir_all(&all).map_err(|e| format!("{} can't be made: {e}", all.display()))?;
        // What another try has left behind. Nobody uses a folder with this name.
        for old in fs::read_dir(&all).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".new-")) {
            if old.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t.as_secs() > 3_600) {
                let _ = fs::remove_dir_all(old.path());
            }
        }
        let new = all.join(format!(".new-{}", std::process::id()));
        let _ = fs::remove_dir_all(&new);
        fs::create_dir(&new).map_err(|e| format!("{} can't be made: {e}", new.display()))?;
        let done = self.unpacked(p, file, &new, told).and_then(|()| {
            // Checking and unpacking can't be stopped halfway, but nothing comes of it then.
            if self.fetching.lock().is_ok_and(|n| n.stopped) {
                return Err(STOPPED.into());
            }
            let to = self.duckdb_at();
            let to = to.parent().unwrap_or(&to);
            let _ = fs::remove_dir_all(to);
            fs::rename(&new, to).map_err(|e| format!("It can't be put in its place: {e}"))
        });
        let _ = fs::remove_dir_all(&new);
        if done.is_ok() {
            // Those of earlier versions of Rowcomb aren't used any more.
            let own = format!("duckdb-{DUCKDB}");
            for old in fs::read_dir(&all).into_iter().flatten().flatten().filter(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.starts_with("duckdb-") && n != own
            }) {
                let _ = fs::remove_dir_all(old.path());
            }
        }
        done
    }

    /// Fetches the package into this folder, checks it, and leaves nothing in there but the program.
    fn unpacked(&self, p: &Package, given: Option<&Path>, new: &Path, told: &mut dyn FnMut(u64, u64)) -> Result<()> {
        let packed = new.join(p.file);
        match given {
            Some(file) => drop(fs::copy(file, &packed).map_err(|e| format!("{} can't be read: {e}", file.display()))?),
            None => self.download(p, &packed, told)?,
        }
        if fs::metadata(&packed).map_or(0, |m| m.len()) != p.bytes || sum(&packed)? != p.sum {
            return Err(format!("This isn't the package that Rowcomb was tested with, so it wasn't unpacked. It should be {}", address(p)));
        }
        // Whatever is in it is what its makers have put there, because the sum says so.
        // By its name alone, because some take a path that begins with a drive for another computer.
        let mut tar = Command::new("tar");
        tar.arg("-xzf").arg(p.file).current_dir(new).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let out = quiet(&mut tar).output().map_err(|e| format!("tar is needed to unpack it, and can't be started: {e}"))?;
        if !out.status.success() {
            return Err(format!("It can't be unpacked: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        let _ = fs::remove_file(&packed);
        let program = new.join(self.duckdb_at().file_name().unwrap_or_default());
        // Whether it runs on this computer at all is better known now than with the first question.
        let out = quiet(Command::new(&program).arg("--version").env_clear().stdin(Stdio::null())).output();
        match out {
            Ok(o) if String::from_utf8_lossy(&o.stdout).starts_with(&format!("v{DUCKDB} ")) => Ok(()),
            Ok(o) => Err(format!("DuckDB's own program doesn't run on this computer: {}", String::from_utf8_lossy(&o.stderr).trim())),
            Err(e) => Err(format!("DuckDB's own program doesn't run on this computer: {e}")),
        }
    }

    /// With `curl` or `wget`, because they know the way out of this network, also where that leads through a proxy.
    fn download(&self, p: &Package, to: &Path, told: &mut dyn FnMut(u64, u64)) -> Result<()> {
        let from = address(p);
        let mut curl = Command::new("curl");
        curl.args(["-fsSL", "--proto", "=https", "--max-redirs", "5", "--connect-timeout", "20", "-o"]).arg(to).arg(&from);
        let mut wget = Command::new("wget");
        wget.args(["-q", "--https-only", "-O"]).arg(to).arg(&from);
        for (name, mut c) in [("curl", curl), ("wget", wget)] {
            let mut child = match quiet(c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped())).spawn() {
                Ok(child) => child,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("{name} can't be started: {e}")),
            };
            let words = child.stderr.take();
            {
                let mut now = self.fetching.lock().map_err(|_| "It can't be fetched")?;
                if now.stopped {
                    let _ = child.kill();
                }
                (now.file, now.child) = (to.to_path_buf(), Some(child));
            }
            let ended = loop {
                std::thread::sleep(Duration::from_millis(100));
                told(fs::metadata(to).map_or(0, |m| m.len()), p.bytes);
                let mut now = self.fetching.lock().map_err(|_| "It can't be fetched")?;
                match now.child.as_mut().map(Child::try_wait) {
                    Some(Ok(None)) => {}
                    Some(Ok(Some(s))) => break s.success(),
                    _ => break false,
                }
            };
            let stopped = self.fetching.lock().is_ok_and(|n| n.stopped);
            if ended && !stopped {
                return Ok(());
            }
            let mut why = String::new();
            if let Some(mut w) = words {
                let _ = std::io::Read::read_to_string(&mut w, &mut why);
            }
            return Err(match why.trim() {
                _ if stopped => STOPPED.into(),
                "" => format!("It can't be fetched from {from}"),
                why => {
                    format!("It can't be fetched: {why}. You can also download {from} yourself, and then: rowcomb addon add duckdb <file>")
                }
            });
        }
        Err(format!("Neither curl nor wget is here. Download {from} yourself, and then: rowcomb addon add duckdb <file>"))
    }
}

const STOPPED: &str = "It was stopped, and nothing is left of it";
fn known(name: &str) -> Result<()> {
    if name == "duckdb" { Ok(()) } else { Err(format!("There is no add-on \"{name}\". There is: duckdb")) }
}
/// Without a window of its own.
fn quiet(c: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        c.creation_flags(0x0800_0000);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_package_has_a_sum_of_its_own() {
        for (i, p) in PACKAGES.iter().enumerate() {
            assert!(p.sum.len() == 64 && p.sum.bytes().all(|b| b.is_ascii_hexdigit()) && p.bytes > 1 << 20, "{}", p.file);
            assert!(!PACKAGES[..i].iter().any(|o| o.sum == p.sum || o.file == p.file), "{}", p.file);
        }
        assert!(package().is_some(), "Rowcomb's own packages are for these computers, and each of them has one");
    }
}
