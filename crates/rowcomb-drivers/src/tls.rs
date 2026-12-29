//! Encryption for servers on other computers.
//!
//! A certificate must be valid, made for this name, and signed by somebody this computer trusts. The only other one that is taken is the
//! one certificate that the user has accepted for this server, in their own terminal. Everything else is refused, whatever the address says.
use crate::{Refused, Result, Way};
use rowcomb_reach::address::Address;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error, RootCertStore, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject as _},
};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(Debug)]
struct Check {
    /// None if this computer trusts nobody at all.
    usual: Option<Arc<WebPkiServerVerifier>>,
    accepted: Option<String>,
    /// The way there is safe already, or the user has said that it may be unsafe. Then any encryption is better than none.
    any: bool,
    refused: Arc<Mutex<Option<Refused>>>,
    provider: Arc<CryptoProvider>,
}

/// The certificate's fingerprint, as browsers and `openssl` show it.
pub fn fingerprint(certificate: &[u8]) -> String {
    aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, certificate)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

impl ServerCertVerifier for Check {
    fn verify_server_cert(
        &self,
        own: &CertificateDer<'_>,
        between: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, Error> {
        let print = fingerprint(own);
        if self.any || self.accepted.as_ref() == Some(&print) {
            return Ok(ServerCertVerified::assertion());
        }
        let done = match &self.usual {
            Some(v) => v.verify_server_cert(own, between, name, ocsp, now),
            None => Err(CertificateError::UnknownIssuer.into()),
        };
        done.inspect_err(|e| {
            let changed = if self.accepted.is_some() { "It isn't the one that you accepted before. " } else { "" };
            let why = match e {
                Error::InvalidCertificate(c) => match c {
                    CertificateError::Expired | CertificateError::ExpiredContext { .. } => "It has expired".to_string(),
                    CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => "It isn't valid yet".into(),
                    CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                        format!("It was made for another name than {}", name.to_str())
                    }
                    CertificateError::UnknownIssuer => "Nobody whom this computer trusts has signed it".into(),
                    CertificateError::Revoked => "It was taken back".into(),
                    // A certificate that signs others, used by the server itself. That is how people make one for themselves.
                    CertificateError::Other(o) if o.to_string().contains("CaUsedAsEndEntity") => {
                        "It was signed by nobody but itself".into()
                    }
                    c => format!("{c:?}"),
                },
                e => e.to_string(),
            };
            *self.refused.lock().unwrap() = Some(Refused::Certificate { why: format!("{changed}{why}"), print });
        })
    }
    // Whoever shows a certificate must also have its key. That holds for accepted ones as well.
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// The certificate with which the user proves who they are, if the address names one. Every family has its own words for that, and MongoDB
/// keeps both in one file.
fn own_certificate(address: &Address, way: &Way) -> Result<Option<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)>> {
    let of = |names: &[&str]| names.iter().find_map(|n| address.setting(n));
    let Some(key) = of(&["sslkey", "ssl-key", "ssl_key", "ssl_keyfile", "tlsCertificateKeyFile"]) else { return Ok(None) };
    let certificate = of(&["sslcert", "ssl-cert", "ssl_cert", "ssl_certfile", "tlsCertificateKeyFile"])
        .ok_or("The address names a key for a certificate of your own, and no certificate")?;
    let at = |f: &str| match (f.strip_prefix("~/"), way.shell.get("HOME")) {
        (Some(rest), Some(home)) => Path::new(home).join(rest),
        _ => way.folder.join(f),
    };
    let odd = |f: &Path, e: String| format!("{} can't be read: {e}", f.display());
    let (certificate, key) = (at(&certificate), at(&key));
    let all = CertificateDer::pem_file_iter(&certificate)
        .and_then(Iterator::collect::<std::result::Result<Vec<_>, _>>)
        .map_err(|e| odd(&certificate, e.to_string()))?;
    let text = std::fs::read_to_string(&key).map_err(|e| odd(&key, e.to_string()))?;
    if text.contains("ENCRYPTED") {
        return Err(format!("{} has a password of its own, and Rowcomb can't ask for that yet", key.display()));
    }
    let own = PrivateKeyDer::from_pem_slice(text.as_bytes()).map_err(|e| odd(&key, e.to_string()))?;
    Ok(Some((all, own)))
}

/// `own_roots` is a file with certificates that the address names, as `sslrootcert` does.
pub fn config(address: &Address, way: &Way, own_roots: Option<&Path>) -> Result<ClientConfig> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = RootCertStore::empty();
    if let Some(file) = own_roots {
        let odd = |e: String| format!("{} can't be read: {e}", file.display());
        for one in CertificateDer::pem_file_iter(file).map_err(|e| odd(e.to_string()))? {
            roots.add(one.map_err(|e| odd(e.to_string()))?).map_err(|e| odd(e.to_string()))?;
        }
    } else if !way.any_certificate() {
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    }
    let usual = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone()).build().ok();
    let check = Check {
        usual,
        accepted: way.certificate.clone(),
        any: way.any_certificate(),
        refused: way.refused.clone(),
        provider: provider.clone(),
    };
    let builder = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(check));
    match own_certificate(address, way)? {
        Some((all, key)) => builder.with_client_auth_cert(all, key).map_err(|e| format!("Your own certificate can't be used: {e}")),
        None => Ok(builder.with_no_client_auth()),
    }
}
