//! HTTPS that trusts exactly the pinned Purser CA, or the system's trusted authorities
//! (DESIGN.md §3, L12). There is no way to skip the check.
//!
//! **Pinned CA.** The connection link carries the SHA-256 fingerprint of the server's CA
//! certificate. The verifier takes the CA certificate the server presents in its chain, accepts
//! it only if its fingerprint is the pinned one, and then runs full WebPKI path validation
//! (signatures, expiry, name) with that CA as the only trust anchor. When the server presents
//! other authorities, the verifier records what it saw in a [`PinProbe`], so the app can say
//! "this server's identity changed: re-pair it" instead of a bare TLS error.
//!
//! **System trust.** WebPKI validation against the system's roots (`rustls-native-certs`: the
//! distribution's CA bundle, also inside the Flatpak runtime).
//!
//! The crypto provider is aws-lc-rs, rustls's default (DESIGN.md §2).

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, Error, RootCertStore, SignatureScheme};
use sha2::{Digest as _, Sha256};
use std::sync::{Arc, Mutex};

pub fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

pub fn fingerprint(der: &[u8]) -> [u8; 32] {
    Sha256::digest(der).into()
}

pub fn fingerprint_hex(fp: &[u8; 32]) -> String {
    fp.iter().map(|b| format!("{b:02x}")).collect()
}

/// What the pinned verifier saw when it refused a server: the fingerprints of the certificates
/// the server presented above its own (the CA candidates), top of the chain first. Empty when
/// the last handshake passed.
#[derive(Clone, Debug, Default)]
pub struct PinProbe(Arc<Mutex<Option<Vec<[u8; 32]>>>>);

impl PinProbe {
    /// The authorities the server presented the last time the pin refused it, if it did.
    pub fn refused(&self) -> Option<Vec<[u8; 32]>> {
        self.0.lock().ok().and_then(|g| g.clone())
    }

    fn set(&self, v: Option<Vec<[u8; 32]>>) {
        if let Ok(mut g) = self.0.lock() {
            *g = v;
        }
    }
}

#[derive(Debug)]
pub struct PinnedCaVerifier {
    pin: [u8; 32],
    provider: Arc<CryptoProvider>,
    probe: PinProbe,
}

impl PinnedCaVerifier {
    pub fn new(pin: [u8; 32]) -> Self {
        Self::with_probe(pin, PinProbe::default())
    }

    pub fn with_probe(pin: [u8; 32], probe: PinProbe) -> Self {
        PinnedCaVerifier {
            pin,
            provider: provider(),
            probe,
        }
    }

    fn algorithms(&self) -> &WebPkiSupportedAlgorithms {
        &self.provider.signature_verification_algorithms
    }
}

impl ServerCertVerifier for PinnedCaVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let Some(ca) = intermediates
            .iter()
            .find(|c| fingerprint(c.as_ref()) == self.pin)
        else {
            // Top of the chain first: that is the authority a Purser server presents.
            self.probe.set(Some(
                intermediates
                    .iter()
                    .rev()
                    .map(|c| fingerprint(c.as_ref()))
                    .collect(),
            ));
            return Err(Error::General(
                "the server did not present the pinned Purser CA".into(),
            ));
        };
        let mut roots = RootCertStore::empty();
        roots.add(ca.clone().into_owned())?;
        let rest: Vec<CertificateDer<'_>> = intermediates
            .iter()
            .filter(|c| c.as_ref() != ca.as_ref())
            .cloned()
            .collect();
        let inner =
            WebPkiServerVerifier::builder_with_provider(Arc::new(roots), self.provider.clone())
                .build()
                .map_err(|e| Error::General(e.to_string()))?;
        let result = inner.verify_server_cert(end_entity, &rest, server_name, ocsp_response, now);
        if result.is_ok() {
            self.probe.set(None);
        }
        result
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, self.algorithms())
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, self.algorithms())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms().supported_schemes()
    }
}

/// A rustls client config that trusts exactly the CA with this fingerprint.
pub fn pinned_config(pin: [u8; 32]) -> Result<ClientConfig, Error> {
    pinned_config_with_probe(pin, PinProbe::default())
}

pub fn pinned_config_with_probe(pin: [u8; 32], probe: PinProbe) -> Result<ClientConfig, Error> {
    Ok(ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()?
        // rustls calls any custom verifier "dangerous"; this one verifies fully (see above).
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedCaVerifier::with_probe(pin, probe)))
        .with_no_client_auth())
}

/// The system's trusted authorities, loaded once.
pub fn system_roots() -> Result<RootCertStore, String> {
    let found = rustls_native_certs::load_native_certs();
    let mut roots = RootCertStore::empty();
    let (added, _ignored) = roots.add_parsable_certificates(found.certs);
    if added == 0 {
        let why = found
            .errors
            .first()
            .map(|e| e.to_string())
            .unwrap_or_else(|| "no certificates found".into());
        return Err(format!(
            "this computer's trusted certificate authorities could not be read ({why})"
        ));
    }
    Ok(roots)
}

/// A rustls client config that checks certificates against `roots` (normally
/// [`system_roots`]; the tests pass their own).
pub fn system_config(roots: RootCertStore) -> Result<ClientConfig, Error> {
    Ok(ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth())
}
