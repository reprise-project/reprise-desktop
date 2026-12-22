//! The server's self-signed TLS certificate with a P-384 key, kept as `cert.pem` and `key.pem` in
//! its directory, and the TLS configurations that serve it.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::crypto::SupportedKxGroup;
use tokio_rustls::rustls::crypto::aws_lc_rs::{self, kx_group};
use tokio_rustls::rustls::pki_types::pem::{self, PemObject};
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::rustls::{KeyLog, ServerConfig};

const CERT: &str = "cert.pem";
const KEY: &str = "key.pem";
/// Key types a stored identity keeps; any other is replaced by a P-384 one.
const STRONG: [&rcgen::SignatureAlgorithm; 2] = [
    &rcgen::PKCS_ECDSA_P384_SHA384,
    &rcgen::PKCS_ECDSA_P521_SHA512,
];

pub struct Identity {
    /// SHA-256 of the certificate's DER, as uppercase hex pairs joined by `:`.
    pub fingerprint: String,
    /// SHA-1 of the certificate's DER, 40 lowercase hex digits: the thumbprint certificate
    /// viewers show.
    pub thumbprint: String,
    strong: Arc<ServerConfig>,
    with_256_bit: Arc<ServerConfig>,
    public_key: Vec<u8>,
}

impl Identity {
    /// The acceptor for a connection; `allow_256_bit` also offers X25519 and P-256 key exchange.
    pub fn acceptor(&self, allow_256_bit: bool) -> TlsAcceptor {
        TlsAcceptor::from(self.config(allow_256_bit).clone())
    }

    /// A copy of the TLS configuration for one connection, with secret extraction on when
    /// `extract` and the connection's secrets going to `key_log`.
    pub fn server_config(
        &self,
        allow_256_bit: bool,
        extract: bool,
        key_log: Option<Arc<dyn KeyLog>>,
    ) -> Arc<ServerConfig> {
        let mut config = (**self.config(allow_256_bit)).clone();
        config.enable_secret_extraction = extract;
        if let Some(key_log) = key_log {
            config.key_log = key_log;
        }
        Arc::new(config)
    }

    fn config(&self, allow_256_bit: bool) -> &Arc<ServerConfig> {
        match allow_256_bit {
            true => &self.with_256_bit,
            false => &self.strong,
        }
    }

    /// The subjectPublicKey bits of the certificate's SubjectPublicKeyInfo, which CredSSP binds to.
    pub fn public_key(&self) -> Vec<u8> {
        self.public_key.clone()
    }
}

/// The key exchange groups a server offers, in order of preference: the post-quantum hybrid and
/// P-384, then X25519 and P-256 when `allow_256_bit`.
fn kx_groups(allow_256_bit: bool) -> Vec<&'static dyn SupportedKxGroup> {
    let mut groups = vec![kx_group::X25519MLKEM768, kx_group::SECP384R1];
    if allow_256_bit {
        groups.extend([kx_group::X25519, kx_group::SECP256R1]);
    }
    groups
}

/// The certificate in `dir`, or a new one when it is missing, invalid or its key is weaker than
/// P-384; any other error (a read that may pass next time) is returned, so clients never see the
/// fingerprint change for it.
pub fn load_or_create(dir: &Path) -> io::Result<Identity> {
    load_or_create_with(dir, regenerate)
}

fn load_or_create_with(
    dir: &Path,
    regenerate: fn(&Path) -> io::Result<Identity>,
) -> io::Result<Identity> {
    if let Err(e) = owner_only(dir) {
        log::warn!("{}: {e}", dir.display());
    }
    match load(dir) {
        Ok((identity, None)) => Ok(identity),
        Ok((stored, Some(alg))) => {
            log::warn!(
                "{}: the certificate's key is {alg:?}; making a P-384 one",
                dir.display()
            );
            match regenerate(dir) {
                Ok(identity) => Ok(identity),
                Err(e) => {
                    log::warn!(
                        "{}: {e}; serving the {alg:?} certificate until the next start",
                        dir.display()
                    );
                    Ok(stored)
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => regenerate(dir),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            log::warn!("{}: {e}; making a new certificate", dir.display());
            regenerate(dir)
        }
        Err(e) => Err(e),
    }
}

/// Replace the certificate in `dir` with a new one.
pub fn regenerate(dir: &Path) -> io::Result<Identity> {
    regenerate_for(dir, hostname())
}

/// [`regenerate`] for the computer `host`. A DNS name in a certificate is ASCII, so any other
/// `host` is only its subject name.
fn regenerate_for(dir: &Path, host: String) -> io::Result<Identity> {
    let key =
        rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).map_err(io::Error::other)?;
    let names: Vec<String> = host.is_ascii().then(|| host.clone()).into_iter().collect();
    let mut params = rcgen::CertificateParams::new(names).map_err(io::Error::other)?;
    // A client shows the subject name when it asks to trust the certificate.
    params.distinguished_name = rcgen::DistinguishedName::new();
    (params.distinguished_name).push(rcgen::DnType::CommonName, host);
    let cert = params.self_signed(&key).map_err(io::Error::other)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    owner_only(dir)?;
    replace_all(
        &[
            (&dir.join(KEY), key.serialize_pem().as_bytes()),
            (&dir.join(CERT), cert.pem().as_bytes()),
        ],
        0o600,
    )?;
    identity(cert.der().clone(), &key)
}

/// `dir` 0700 and the files in it 0600, whatever made them; nothing to do when it is missing.
fn owner_only(dir: &Path) -> io::Result<()> {
    chmod(dir, 0o700)?;
    chmod(&dir.join(KEY), 0o600)?;
    chmod(&dir.join(CERT), 0o600)
}

fn chmod(path: &Path, mode: u32) -> io::Result<()> {
    match fs::set_permissions(path, fs::Permissions::from_mode(mode)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        set => set,
    }
}

/// The identity in `dir`, and its key's type when that is weaker than P-384.
fn load(dir: &Path) -> io::Result<(Identity, Option<&'static rcgen::SignatureAlgorithm>)> {
    let cert = CertificateDer::from_pem_file(dir.join(CERT)).map_err(pem_error)?;
    let key = PrivateKeyDer::from_pem_file(dir.join(KEY)).map_err(pem_error)?;
    let pair = rcgen::KeyPair::try_from(&key)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let weak = (!STRONG.contains(&pair.algorithm())).then_some(pair.algorithm());
    Ok((identity(cert, &pair)?, weak))
}

fn pem_error(e: pem::Error) -> io::Error {
    match e {
        pem::Error::Io(e) => e,
        e => io::Error::new(io::ErrorKind::InvalidData, e),
    }
}

fn identity(cert: CertificateDer<'static>, pair: &rcgen::KeyPair) -> io::Result<Identity> {
    let key = PrivateKeyDer::try_from(pair.serialize_der()).map_err(io::Error::other)?;
    let config = |allow_256_bit| {
        let mut provider = aws_lc_rs::default_provider();
        provider.kx_groups = kx_groups(allow_256_bit);
        ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .map_err(io::Error::other)?
            .with_no_client_auth()
            .with_single_cert(vec![cert.clone()], key.clone_key())
            .map(Arc::new)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    };
    Ok(Identity {
        fingerprint: fingerprint(&cert),
        thumbprint: thumbprint(&cert),
        strong: config(false)?,
        with_256_bit: config(true)?,
        public_key: pair.public_key_raw().to_vec(),
    })
}

fn thumbprint(der: &[u8]) -> String {
    let sha1 = ::aws_lc_rs::digest::digest(&::aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY, der);
    sha1.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Replaces `path` with `contents` through a temporary file of `mode`, whatever the umask, so it
/// never holds half of them.
pub fn replace(path: &Path, contents: &[u8], mode: u32) -> io::Result<()> {
    replace_all(&[(path, contents)], mode)
}

/// [`replace`] for several files: every temporary file is written before any is renamed into
/// place, so a failed write leaves all of them as they were, and no temporary file is left.
fn replace_all(files: &[(&Path, &[u8])], mode: u32) -> io::Result<()> {
    let mut staged = Vec::new();
    let replaced = (files.iter())
        .try_for_each(|&(path, contents)| {
            let tmp = temporary(path);
            staged.push(tmp.clone());
            stage(&tmp, contents, mode)
        })
        .and_then(|()| {
            (files.iter().zip(&staged)).try_for_each(|(&(path, _), tmp)| fs::rename(tmp, path))
        });
    if replaced.is_err() {
        for tmp in &staged {
            let _ = fs::remove_file(tmp);
        }
    }
    replaced
}

fn stage(tmp: &Path, contents: &[u8], mode: u32) -> io::Result<()> {
    match fs::remove_file(tmp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(tmp)?;
    f.set_permissions(fs::Permissions::from_mode(mode))?;
    f.write_all(contents)?;
    f.sync_all()
}

/// A temporary name beside `path` that no other writer, in this process or another, uses at
/// the same time.
fn temporary(path: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    PathBuf::from(tmp)
}

/// The kernel's host name from uname(2), which a unit with `ProcSubset=pid` can still read, or
/// `localhost` when it has none.
pub fn hostname() -> String {
    let mut uts = std::mem::MaybeUninit::<libc::utsname>::uninit();
    // SAFETY: uname fills the whole struct when it returns 0, and the kernel NUL-terminates
    // `nodename`.
    let name = unsafe {
        if libc::uname(uts.as_mut_ptr()) != 0 {
            return "localhost".into();
        }
        std::ffi::CStr::from_ptr(uts.assume_init_ref().nodename.as_ptr())
    };
    let name = name.to_string_lossy();
    match name.trim() {
        "" => "localhost".into(),
        name => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;
    use tokio_rustls::rustls::{
        ClientConnection, DEFAULT_VERSIONS, Error, NamedGroup, ServerConnection,
    };

    #[test]
    fn loose_modes_are_made_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("rdp");
        let first = load_or_create(&dir).unwrap();
        let loosen = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap()
        };
        loosen(&dir, 0o755);
        loosen(&dir.join(KEY), 0o644);
        loosen(&dir.join(CERT), 0o644);
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let loaded = load_or_create(&dir).unwrap();
        assert_eq!(loaded.fingerprint, first.fingerprint);
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(KEY)), 0o600);
        assert_eq!(mode(&dir.join(CERT)), 0o600);
    }

    #[test]
    fn each_write_has_its_own_temporary_name_and_leaves_none_behind() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join(KEY);
        let (a, b) = (temporary(&key), temporary(&key));
        assert_ne!(a, b);
        let name = |p: &Path| p.file_name().unwrap().to_str().unwrap().to_owned();
        assert!(
            name(&a).starts_with(&format!("key.pem.{}-", std::process::id())),
            "{a:?}"
        );
        regenerate(dir.path()).unwrap();
        let mut left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["cert.pem", "key.pem"]);
    }

    #[test]
    fn the_certificate_is_created_once_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("rdp");
        let first = load_or_create(&dir).unwrap();
        let second = load_or_create(&dir).unwrap();
        assert_eq!(first.fingerprint, second.fingerprint);
        let mode = |name| fs::metadata(dir.join(name)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(KEY), 0o600);
        assert_eq!(mode(CERT), 0o600);
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    fn stored_algorithm(dir: &Path) -> &'static rcgen::SignatureAlgorithm {
        rcgen::KeyPair::from_pem(&fs::read_to_string(dir.join(KEY)).unwrap())
            .unwrap()
            .algorithm()
    }

    /// Writes a self-signed identity with a key of `alg` into `dir`, returning its fingerprint.
    fn store(dir: &Path, alg: &'static rcgen::SignatureAlgorithm) -> String {
        let key = rcgen::KeyPair::generate_for(alg).unwrap();
        let cert = rcgen::CertificateParams::new(vec!["reprise".into()])
            .unwrap()
            .self_signed(&key)
            .unwrap();
        fs::write(dir.join(KEY), key.serialize_pem()).unwrap();
        fs::write(dir.join(CERT), cert.pem()).unwrap();
        fingerprint(cert.der())
    }

    #[test]
    fn regenerate_makes_a_p384_key() {
        let dir = tempfile::tempdir().unwrap();
        regenerate(dir.path()).unwrap();
        assert_eq!(stored_algorithm(dir.path()), &rcgen::PKCS_ECDSA_P384_SHA384);
    }

    #[test]
    fn a_new_certificate_is_named_after_the_computer() {
        for host in ["studio", "stúdió"] {
            let dir = tempfile::tempdir().unwrap();
            regenerate_for(dir.path(), host.into()).unwrap();
            let cert = CertificateDer::from_pem_file(dir.path().join(CERT)).unwrap();
            // DER of the commonName attribute: its OID, then a UTF8String of the name.
            let mut name = vec![0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, host.len() as u8];
            name.extend(host.as_bytes());
            let found = cert.windows(name.len()).filter(|w| *w == name).count();
            assert_eq!(found, 2, "{host} as issuer and subject");
        }
    }

    #[test]
    fn a_stored_p384_identity_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let stored = store(dir.path(), &rcgen::PKCS_ECDSA_P384_SHA384);
        assert_eq!(load_or_create(dir.path()).unwrap().fingerprint, stored);
    }

    #[test]
    fn a_stored_p256_identity_is_replaced_by_a_p384_one() {
        let dir = tempfile::tempdir().unwrap();
        let stored = store(dir.path(), &rcgen::PKCS_ECDSA_P256_SHA256);
        let replaced = load_or_create(dir.path()).unwrap().fingerprint;
        assert_ne!(replaced, stored);
        assert_eq!(stored_algorithm(dir.path()), &rcgen::PKCS_ECDSA_P384_SHA384);
        assert_eq!(load_or_create(dir.path()).unwrap().fingerprint, replaced);
    }

    #[test]
    fn a_failed_write_keeps_every_file_and_leaves_no_temporary_one() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join(KEY);
        fs::write(&key, "old").unwrap();
        let unreachable = dir.path().join("missing").join(CERT);
        let e = replace_all(&[(&key, b"new"), (&unreachable, b"new")], 0o600)
            .expect_err("a file in a missing folder cannot be written");
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert_eq!(fs::read_to_string(&key).unwrap(), "old");
        let left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["key.pem"]);
    }

    #[test]
    fn a_failed_replacement_serves_the_stored_p256_identity() {
        let dir = tempfile::tempdir().unwrap();
        let stored = store(dir.path(), &rcgen::PKCS_ECDSA_P256_SHA256);
        let unwritable = |_: &Path| Err(io::Error::from(io::ErrorKind::ReadOnlyFilesystem));
        let served = load_or_create_with(dir.path(), unwritable).unwrap();
        assert_eq!(served.fingerprint, stored);
        assert_eq!(stored_algorithm(dir.path()), &rcgen::PKCS_ECDSA_P256_SHA256);
    }

    #[test]
    fn a_key_that_does_not_match_the_certificate_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let stored = store(dir.path(), &rcgen::PKCS_ECDSA_P256_SHA256);
        let other = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).unwrap();
        fs::write(dir.path().join(KEY), other.serialize_pem()).unwrap();
        let replaced = load_or_create(dir.path()).unwrap().fingerprint;
        assert_ne!(replaced, stored);
        assert_ne!(
            fs::read_to_string(dir.path().join(KEY)).unwrap(),
            other.serialize_pem()
        );
        assert_eq!(load_or_create(dir.path()).unwrap().fingerprint, replaced);
    }

    fn group_names(config: &ServerConfig) -> Vec<NamedGroup> {
        (config.crypto_provider().kx_groups.iter())
            .map(|g| g.name())
            .collect()
    }

    #[test]
    fn key_exchange_is_384_bit_or_post_quantum_unless_256_bit_is_allowed() {
        let identity = load_or_create(tempfile::tempdir().unwrap().path()).unwrap();
        assert_eq!(
            group_names(&identity.server_config(false, false, None)),
            [NamedGroup::X25519MLKEM768, NamedGroup::secp384r1]
        );
        assert_eq!(
            group_names(&identity.server_config(true, false, None)),
            [
                NamedGroup::X25519MLKEM768,
                NamedGroup::secp384r1,
                NamedGroup::X25519,
                NamedGroup::secp256r1
            ]
        );
    }

    /// Runs a handshake in memory between `server` and a client offering only `group`.
    fn handshake(
        server: Arc<ServerConfig>,
        group: &'static dyn SupportedKxGroup,
    ) -> Result<(), Error> {
        let mut provider = aws_lc_rs::default_provider();
        provider.kx_groups = vec![group];
        let mut client = ClientConnection::new(
            fixture::any_cert_client(provider, DEFAULT_VERSIONS),
            "reprise".try_into().unwrap(),
        )?;
        let mut server = ServerConnection::new(server)?;
        while client.is_handshaking() || server.is_handshaking() {
            let mut wire = Vec::new();
            while client.wants_write() {
                client.write_tls(&mut wire).unwrap();
            }
            server.read_tls(&mut &wire[..]).unwrap();
            let processed = server.process_new_packets().map(drop);
            wire.clear();
            while server.wants_write() {
                server.write_tls(&mut wire).unwrap();
            }
            processed?;
            if !wire.is_empty() {
                client.read_tls(&mut &wire[..]).unwrap();
                client.process_new_packets()?;
            }
        }
        Ok(())
    }

    #[test]
    fn a_p256_only_client_is_refused_unless_256_bit_key_exchange_is_allowed() {
        let identity = load_or_create(tempfile::tempdir().unwrap().path()).unwrap();
        let strong = identity.server_config(false, false, None);
        assert!(handshake(strong.clone(), kx_group::SECP256R1).is_err());
        assert!(handshake(strong, kx_group::SECP384R1).is_ok());
        let allowed = identity.server_config(true, false, None);
        assert!(handshake(allowed, kx_group::SECP256R1).is_ok());
    }

    #[test]
    fn regenerate_changes_the_fingerprint() {
        let dir = tempfile::tempdir().unwrap();
        let first = load_or_create(dir.path()).unwrap();
        let second = regenerate(dir.path()).unwrap();
        assert_ne!(first.fingerprint, second.fingerprint);
        assert_eq!(
            load_or_create(dir.path()).unwrap().fingerprint,
            second.fingerprint
        );
    }

    #[test]
    fn the_thumbprint_is_the_sha1_of_the_certificate_in_lowercase_hex() {
        assert_eq!(
            thumbprint(b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        let t = load_or_create(tempfile::tempdir().unwrap().path())
            .unwrap()
            .thumbprint;
        assert_eq!(t.len(), 40);
    }

    #[test]
    fn the_fingerprint_is_uppercase_hex_pairs() {
        let f = load_or_create(tempfile::tempdir().unwrap().path())
            .unwrap()
            .fingerprint;
        assert_eq!(f.len(), 32 * 3 - 1);
        assert!(f.split(':').all(|p| {
            p.len() == 2
                && p.chars()
                    .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
        }));
    }

    #[test]
    fn the_public_key_is_the_certificates_subject_key() {
        let dir = tempfile::tempdir().unwrap();
        let created = load_or_create(dir.path()).unwrap().public_key();
        assert_eq!(created.len(), 97, "an uncompressed P-384 point");
        assert_eq!(created[0], 4);
        let cert = CertificateDer::from_pem_file(dir.path().join(CERT)).unwrap();
        let mut bit_string = vec![0x03, created.len() as u8 + 1, 0];
        bit_string.extend_from_slice(&created);
        assert!(
            cert.windows(bit_string.len()).any(|w| w == bit_string),
            "the certificate's subjectPublicKey is the key"
        );
        assert_eq!(load_or_create(dir.path()).unwrap().public_key(), created);
    }

    #[derive(Debug)]
    struct NoLog;

    impl KeyLog for NoLog {
        fn log(&self, _: &str, _: &[u8], _: &[u8]) {}
    }

    #[test]
    fn a_connection_config_carries_extraction_and_its_key_log() {
        let identity = load_or_create(tempfile::tempdir().unwrap().path()).unwrap();
        let key_log: Arc<dyn KeyLog> = Arc::new(NoLog);
        let config = identity.server_config(false, true, Some(key_log.clone()));
        assert!(config.enable_secret_extraction);
        assert!(std::ptr::addr_eq(
            Arc::as_ptr(&config.key_log),
            Arc::as_ptr(&key_log)
        ));
        let plain = identity.server_config(false, false, None);
        assert!(!plain.enable_secret_extraction);
        assert!(!std::ptr::addr_eq(
            Arc::as_ptr(&plain.key_log),
            Arc::as_ptr(&key_log)
        ));
    }

    #[test]
    fn an_invalid_key_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let first = load_or_create(dir.path()).unwrap();
        fs::write(dir.path().join(KEY), "not a key").unwrap();
        assert_ne!(
            load_or_create(dir.path()).unwrap().fingerprint,
            first.fingerprint
        );
    }

    #[test]
    fn a_read_error_is_returned_and_keeps_the_key() {
        let dir = tempfile::tempdir().unwrap();
        load_or_create(dir.path()).unwrap();
        let key = fs::read(dir.path().join(KEY)).unwrap();
        fs::remove_file(dir.path().join(CERT)).unwrap();
        fs::create_dir(dir.path().join(CERT)).unwrap();
        let e = load_or_create(dir.path())
            .err()
            .expect("a certificate that cannot be read is an error");
        assert_eq!(e.kind(), io::ErrorKind::IsADirectory);
        assert_eq!(
            fs::read(dir.path().join(KEY)).unwrap(),
            key,
            "the key is kept"
        );
    }

    #[test]
    fn hostname_is_the_node_name_without_reading_files() {
        use repriseconfine::landlock;
        if landlock::abi() == 0 {
            eprintln!("skipped: the kernel has no Landlock");
            return;
        }
        let out = std::process::Command::new("uname")
            .arg("-n")
            .output()
            .unwrap();
        let node = String::from_utf8(out.stdout).unwrap().trim().to_owned();
        // The ruleset binds this thread only and refuses every file read.
        std::thread::spawn(move || {
            repriseconfine::no_new_privs().unwrap();
            landlock::restrict_self(landlock::Handled::all(landlock::abi())).unwrap();
            assert_eq!(hostname(), node, "the host name is uname's node name");
        })
        .join()
        .unwrap();
    }
}
