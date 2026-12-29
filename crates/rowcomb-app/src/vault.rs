//! Passwords that were typed into Rowcomb. They are in the system's own keychain and in no file of ours.
use crate::{Places, Result};
use rowcomb_reach::address::Secret;

#[cfg(any(target_os = "macos", windows))]
const SERVICE: &str = "rowcomb";

/// Whether passwords can be kept here at all. With `ROWCOMB_HOME`, everything is only for a trial, and a person's keychain is left alone.
fn usable(places: &Places) -> bool {
    !places.trial
}
pub const NOWHERE: &str = "This computer has no keychain that Rowcomb can use, so the password is only known until this ends. Rowcomb also takes it from the settings of the database's own programs, such as PGPASSWORD, MYSQL_PWD or REDISCLI_AUTH";

pub fn get(places: &Places, account: &str) -> Option<Secret> {
    if !usable(places) { None } else { system::get(account).filter(|p| !p.is_empty()).map(Secret::new) }
}
pub fn set(places: &Places, account: &str, password: &Secret) -> Result<()> {
    if !usable(places) { Err(NOWHERE.into()) } else { system::set(account, password.reveal()) }
}
pub fn remove(places: &Places, account: &str) {
    if usable(places) {
        system::remove(account);
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::{Result, SERVICE};
    use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};

    pub fn get(account: &str) -> Option<String> {
        get_generic_password(SERVICE, account).ok().and_then(|p| String::from_utf8(p).ok())
    }
    pub fn set(account: &str, password: &str) -> Result<()> {
        set_generic_password(SERVICE, account, password.as_bytes()).map_err(|e| format!("The keychain refuses the password: {e}"))
    }
    pub fn remove(account: &str) {
        let _ = delete_generic_password(SERVICE, account);
    }
}

#[cfg(windows)]
mod system {
    use super::{Result, SERVICE};
    use keyring_core::{Entry, api::CredentialStoreApi as _};

    fn entry(account: &str) -> Result<Entry> {
        let store = windows_native_keyring_store::Store::new().map_err(|e| e.to_string())?;
        store.build(SERVICE, account, None).map_err(|e| e.to_string())
    }
    pub fn get(account: &str) -> Option<String> {
        entry(account).ok()?.get_password().ok()
    }
    pub fn set(account: &str, password: &str) -> Result<()> {
        entry(account)?.set_password(password).map_err(|e| format!("Windows refuses to keep the password: {e}"))
    }
    pub fn remove(account: &str) {
        let _ = entry(account).map(|e| e.delete_credential());
    }
}

/// On Linux, through `secret-tool`, which comes with the desktop's own keychain. The password goes through a pipe and never stands in
/// the list of running programs.
#[cfg(not(any(target_os = "macos", windows)))]
mod system {
    use super::{NOWHERE, Result};
    use std::{
        io::Write as _,
        process::{Command, Stdio},
    };

    fn tool(verb: &str, account: &str) -> Command {
        let mut c = Command::new("secret-tool");
        c.arg(verb);
        if verb == "store" {
            c.arg("--label=Rowcomb");
        }
        c.args(["service", "rowcomb", "account", account]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        c
    }
    pub fn get(account: &str) -> Option<String> {
        let out = tool("lookup", account).stdout(Stdio::piped()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string())
    }
    pub fn set(account: &str, password: &str) -> Result<()> {
        let no = |_| NOWHERE.to_string();
        let mut c = tool("store", account).stdin(Stdio::piped()).spawn().map_err(no)?;
        if let Some(mut i) = c.stdin.take() {
            i.write_all(password.as_bytes()).map_err(no)?;
        }
        if c.wait().is_ok_and(|s| s.success()) { Ok(()) } else { Err(NOWHERE.into()) }
    }
    pub fn remove(account: &str) {
        let _ = tool("clear", account).status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only on GitHub's machines, which are thrown away afterwards. A person's own keychain is never touched.
    #[test]
    #[ignore = "needs a keychain that nobody uses"]
    fn with_a_keychain_a_password_comes_back() {
        assert!(std::env::var("GITHUB_ACTIONS").is_ok(), "this would write into your own keychain");
        let places = Places { settings: "/nowhere".into(), state: "/nowhere".into(), trial: false };
        let password = Secret::new("s3cret with ' \" $ é\\");
        set(&places, "rowcomb-test", &password).unwrap();
        assert_eq!(get(&places, "rowcomb-test").unwrap().reveal(), password.reveal());
        set(&places, "rowcomb-test", &Secret::new("another")).unwrap();
        assert_eq!(get(&places, "rowcomb-test").unwrap().reveal(), "another");
        remove(&places, "rowcomb-test");
        assert!(get(&places, "rowcomb-test").is_none());
    }
}
