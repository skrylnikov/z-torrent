//! BEP 35 signing and verification. Certificate identity is pinned per BEP 39 subscription.
use super::{
    CancellationToken, Layout, Version,
    storage::{self, encode},
    subscriptions, v2,
};
use crate::meta::{blob, entries, field};
use anyhow::{Context, Result, ensure};
use ring::signature::{self, UnparsedPublicKey};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
};
use x509_parser::{parse_x509_certificate, public_key::PublicKey};
use z_torrent_dht::bencode::canonical;
use zeroize::Zeroizing;

#[derive(Default)]
pub(super) struct Report {
    pub verified: Vec<String>,
    pub publisher: Option<Vec<u8>>,
    pub override_url: Option<Vec<u8>>,
    pub strong: bool,
}

pub(super) fn fingerprint(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

fn verify(der: &[u8], data: &[u8], sig: &[u8]) -> Option<bool> {
    if der.len() > 16384 {
        return None;
    }
    let (rest, cert) = parse_x509_certificate(der).ok()?;
    if !rest.is_empty()
        || !cert.validity().is_valid()
        || cert
            .key_usage()
            .ok()?
            .is_some_and(|k| !k.value.digital_signature())
        || !matches!(cert.public_key().parsed().ok()?, PublicKey::RSA(_))
    {
        return None;
    }
    let key = &cert.public_key().subject_public_key.data;
    for (algorithm, strong) in [
        (&signature::RSA_PKCS1_2048_8192_SHA256, true),
        (
            &signature::RSA_PKCS1_2048_8192_SHA1_FOR_LEGACY_USE_ONLY,
            false,
        ),
    ] {
        if UnparsedPublicKey::new(algorithm, key.as_ref())
            .verify(data, sig)
            .is_ok()
        {
            return Some(strong);
        }
    }
    None
}

pub(super) fn inspect(raw: &[u8], pin: Option<&[u8]>) -> Report {
    let (Some(sigs), Some(info)) = (field(raw, b"signatures"), field(raw, b"info")) else {
        return Report::default();
    };
    if sigs.len() > 256 << 10 || !canonical(sigs) || !canonical(info) {
        return Report::default();
    }
    let originator = blob(info, b"originator");
    if pin.is_some() && originator.is_some() && pin != originator {
        return Report::default();
    }
    let publisher = pin.or(originator);
    let mut report = Report::default();
    let mut count = 0;
    let valid = entries(sigs, |_, record| {
        count += 1;
        if count > 16 {
            return None;
        }
        let cert = match field(record, b"certificate") {
            Some(_) => blob(record, b"certificate"),
            None => publisher,
        };
        let (Some(cert), Some(sig)) = (cert, blob(record, b"signature")) else {
            return Some(());
        };
        if pin.is_some_and(|p| p != cert) {
            return Some(());
        }
        let extra = field(record, b"info");
        if extra.is_some_and(|v| !v.starts_with(b"d")) {
            return Some(());
        }
        let joined;
        let data = if let Some(extra) = extra {
            joined = [info, extra].concat();
            &joined[..]
        } else {
            info
        };
        let Some(strong) = verify(cert, data, sig) else {
            return Some(());
        };
        report.verified.push(format!(
            "{} · {}",
            if strong { "RSA/SHA-256" } else { "RSA/SHA-1" },
            fingerprint(cert)
        ));
        if Some(cert) == publisher && (report.publisher.is_none() || strong && !report.strong) {
            report.publisher = Some(cert.to_vec());
            report.strong = strong;
            report.override_url = extra.and_then(|v| blob(v, b"update-url")).map(Vec::from);
        }
        Some(())
    });
    if valid.is_some() {
        report
    } else {
        Report::default()
    }
}

/// Local credentials for publishing BEP 35 torrents.
pub struct Publisher {
    pub id: String,
    pub certificate: PathBuf,
    pub private_key: PathBuf,
    pub update_url: Option<String>,
}

fn read_credential(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let file = std::fs::File::open(path)?;
    ensure!(file.metadata()?.is_file(), "expected a regular file");
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(32769).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 32768, "credential too large");
    Ok(bytes)
}

impl Publisher {
    /// Hash a local file or directory and sign its metainfo. Runs blocking I/O.
    pub fn create(&self, path: &Path, version: Version) -> Result<Vec<u8>> {
        ensure!(
            self.id.len() <= 253
                && self.id.contains('.')
                && self
                    .id
                    .split('.')
                    .all(|label| (1..=63).contains(&label.len())
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')),
            "expected a publisher ID like org.example"
        );
        let cert = read_credential(&self.certificate)?;
        let pem = pem::parse(&*cert).ok();
        let der = pem.as_ref().map_or(cert.as_slice(), |p| p.contents());
        let key_file = same_file::Handle::from_path(&self.private_key)?;
        let key_der = Zeroizing::new(
            pem::parse(&*read_credential(&self.private_key)?)
                .context("expected a PEM private key")?
                .into_contents(),
        );
        let key = signature::RsaKeyPair::from_pkcs8(&key_der)
            .or_else(|_| signature::RsaKeyPair::from_der(&key_der))
            .map_err(|_| anyhow::anyhow!("expected an unencrypted RSA private key"))?;
        drop(key_der);
        let mut sig = vec![0; key.public().modulus_len()];
        let mut sign = |data: &[u8]| -> Result<()> {
            key.sign(
                &signature::RSA_PKCS1_SHA256,
                &ring::rand::SystemRandom::new(),
                data,
                &mut sig,
            )
            .map_err(|_| anyhow::anyhow!("RSA signing failed"))?;
            ensure!(
                verify(der, data, &sig) == Some(true),
                "invalid certificate or mismatched key"
            );
            Ok(())
        };
        sign(b"Z-Torrent certificate check")?;
        for entry in walkdir::WalkDir::new(path) {
            let entry = entry?;
            if entry.file_type().is_file() {
                ensure!(
                    same_file::Handle::from_path(entry.path())? != key_file,
                    "private key inside torrent"
                );
            }
        }
        let cancel = CancellationToken::new();
        let raw = match version {
            Version::V1 => storage::create(path, 256 << 10, &[], &cancel)?,
            _ => v2::create(path, 256 << 10, &[], &cancel, version == Version::Hybrid)?,
        };
        let mut fields = BTreeMap::new();
        entries(
            field(&raw, b"info").context("missing info")?,
            |name, value| {
                fields.insert(name, value);
                Some(())
            },
        )
        .context("invalid info")?;
        let mut originator = Vec::new();
        encode(&mut originator, der);
        fields.insert(b"originator", &originator);
        let mut update = Vec::new();
        if let Some(url) = &self.update_url {
            encode(&mut update, url.as_bytes());
            fields.insert(b"update-url", &update);
        }
        let mut info = vec![b'd'];
        for (name, value) in fields {
            encode(&mut info, name);
            info.extend_from_slice(value);
        }
        info.push(b'e');
        sign(&info)?;
        let mut out = storage::envelope(&info, &[]);
        out.pop();
        if let Some(layers) = field(&raw, b"piece layers") {
            out.extend_from_slice(b"12:piece layers");
            out.extend_from_slice(layers);
        }
        out.extend_from_slice(b"10:signaturesd");
        encode(&mut out, self.id.as_bytes());
        out.extend_from_slice(b"d11:certificate");
        encode(&mut out, der);
        out.extend_from_slice(b"9:signature");
        encode(&mut out, &sig);
        out.extend_from_slice(b"eee");
        ensure!(out.len() <= 64 << 20, "oversized metainfo");
        Layout::parse(&out, Path::new(""))?;
        let report = inspect(&out, None);
        ensure!(report.strong, "invalid signed metainfo");
        ensure!(
            self.update_url.is_none() || subscriptions::web::update_url(&out, &report).is_some(),
            "invalid update URL or unsupported torrent version"
        );
        Ok(out)
    }
}

#[test]
fn signed_bytes_and_signer_identity() {
    // OpenSSL test vector: RSA-2048, SHA-256 over info + optional info, SHA-1 over info.
    let raw = include_bytes!("bep35.bin");
    let report = inspect(raw, None);
    assert_eq!(report.verified.len(), 2);
    assert!(report.strong);
    assert_eq!(
        report.override_url.as_deref(),
        Some(b"https://example.org/signed".as_slice())
    );
    let cert = report.publisher.unwrap();
    assert!(inspect(raw, Some(&cert)).strong);
    let mut embedded = raw.to_vec();
    let marker = b"org.exampled";
    let at = embedded
        .windows(marker.len())
        .position(|w| w == marker)
        .unwrap()
        + marker.len();
    let mut field = b"11:certificate".to_vec();
    super::storage::encode(&mut field, &cert);
    let end = at + field.len();
    embedded.splice(at..at, field);
    assert!(inspect(&embedded, None).strong);
    embedded[end - 1] ^= 1;
    assert!(!inspect(&embedded, Some(&cert)).strong);
    assert!(
        inspect(raw, Some(b"different publisher"))
            .verified
            .is_empty()
    );
    let change = |needle: &[u8]| {
        let mut copy = raw.to_vec();
        let pos = copy
            .windows(needle.len())
            .position(|v| v == needle)
            .unwrap();
        copy[pos + needle.len() - 1] ^= 1;
        inspect(&copy, Some(&cert))
    };
    assert!(change(b"4:name1:x").verified.is_empty());
    let legacy = change(b"/signed");
    assert!(!legacy.strong && legacy.override_url.is_none());
    assert_eq!(legacy.verified.len(), 1);
    assert!(legacy.verified[0].starts_with("RSA/SHA-1"));
    assert!(change(b"/unsigned").strong);
}

#[test]
#[ignore = "requires openssl"]
fn signed_creation() -> Result<()> {
    use std::{fs, process::Command};
    let root = std::env::temp_dir().join(format!("publisher-{:032x}", rand::random::<u128>()));
    fs::create_dir(&root)?;
    let dir = root.join("data");
    fs::create_dir(&dir)?;
    fs::write(dir.join("sample"), vec![7; 300000])?;
    let mut publisher = Publisher {
        id: "org.example".into(),
        private_key: root.join("key.pem"),
        certificate: root.join("cert.pem"),
        update_url: Some("https://example.org/update".into()),
    };
    assert!(
        Command::new("openssl")
            .current_dir(&root)
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=org.example",
                "-keyout",
                "key.pem",
                "-out",
                "cert.pem"
            ])
            .output()?
            .status
            .success()
    );
    for version in [Version::V1, Version::Hybrid, Version::V2] {
        if version == Version::V2 {
            assert!(publisher.create(&dir, version).is_err());
            publisher.update_url = None;
        }
        let raw = publisher.create(&dir, version)?;
        assert!(inspect(&raw, None).strong);
        assert_eq!(
            field(&raw, b"piece layers").is_some(),
            version != Version::V1
        );
    }
    fs::hard_link(&publisher.private_key, dir.join("alias"))?;
    assert!(
        publisher
            .create(&dir, Version::V1)
            .unwrap_err()
            .to_string()
            .contains("private key inside")
    );
    fs::remove_dir_all(root)?;
    Ok(())
}
