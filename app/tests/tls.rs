//! The pinned-CA verifier accepts exactly a chain that validates under the pinned CA.

use purser_desktop::tls::{PinnedCaVerifier, fingerprint};
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};

struct Ca {
    der: CertificateDer<'static>,
    issuer: Issuer<'static, KeyPair>,
}

fn ca(name: &str) -> Ca {
    let mut p = CertificateParams::new(Vec::<String>::new()).unwrap();
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.distinguished_name.push(DnType::CommonName, name);
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let key = KeyPair::generate().unwrap();
    let der = p.self_signed(&key).unwrap().der().clone();
    Ca {
        der,
        issuer: Issuer::new(p, key),
    }
}

fn leaf(host: &str, by: &Ca) -> CertificateDer<'static> {
    let p = CertificateParams::new(vec![host.to_string()]).unwrap();
    let key = KeyPair::generate().unwrap();
    p.signed_by(&key, &by.issuer).unwrap().der().clone()
}

fn verify(
    pin: &CertificateDer<'_>,
    leaf: &CertificateDer<'_>,
    chain: &[CertificateDer<'_>],
    host: &str,
) -> bool {
    let v = PinnedCaVerifier::new(fingerprint(pin.as_ref()));
    let name = ServerName::try_from(host.to_string()).unwrap();
    v.verify_server_cert(leaf, chain, &name, &[], UnixTime::now())
        .is_ok()
}

#[test]
fn accepts_a_chain_under_the_pinned_ca() {
    let purser = ca("Purser CA");
    let l = leaf("purser.example.com", &purser);
    assert!(verify(
        &purser.der,
        &l,
        std::slice::from_ref(&purser.der),
        "purser.example.com"
    ));
}

#[test]
fn refuses_another_ca() {
    let purser = ca("Purser CA");
    let other = ca("Someone else");
    let l = leaf("purser.example.com", &other);
    assert!(!verify(
        &purser.der,
        &l,
        std::slice::from_ref(&other.der),
        "purser.example.com"
    ));
}

#[test]
fn refuses_a_leaf_not_signed_by_the_pinned_ca_even_if_it_is_presented() {
    let purser = ca("Purser CA");
    let other = ca("Someone else");
    let l = leaf("purser.example.com", &other);
    assert!(!verify(
        &purser.der,
        &l,
        &[purser.der.clone(), other.der.clone()],
        "purser.example.com"
    ));
}

#[test]
fn refuses_the_wrong_name() {
    let purser = ca("Purser CA");
    let l = leaf("purser.example.com", &purser);
    assert!(!verify(
        &purser.der,
        &l,
        std::slice::from_ref(&purser.der),
        "elsewhere.example.com"
    ));
}

#[test]
fn refuses_a_chain_without_the_ca() {
    let purser = ca("Purser CA");
    let l = leaf("purser.example.com", &purser);
    assert!(!verify(&purser.der, &l, &[], "purser.example.com"));
}
