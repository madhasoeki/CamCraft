//! Desktop side of Wi-Fi pairing (`docs/PROTOCOL.md` §6): the permanent identity key and the
//! per-connection handshake state.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
use camcraft_protocol::{
    PAIR_COMMITMENT_LEN, PAIR_NONCE_LEN, PAIR_PUBLIC_KEY_LEN, PAIRING_VERSION, PairChallenge,
    PairResponse, PairReveal, PairState, PairStatus, pairing_code, pairing_message,
};
use thiserror::Error;

const KEY_FILE_NAME: &str = "pairing_key.pk8";
const MAX_CLIENT_NAME_CHARS: usize = 64;

/// Pairing failures. All of them except [`PairingError::PhoneBusy`] stop automatic reconnection.
#[derive(Debug, Error)]
pub enum PairingError {
    /// The phone already serves another PC. Reported before this PC revealed anything.
    #[error("The phone is already in use by another PC")]
    PhoneBusy,

    /// The user declined the request on the phone.
    #[error("Pairing was declined on the phone")]
    Denied,

    /// Nobody answered the request on the phone in time.
    #[error("Pairing was not approved on the phone in time. Connect again to retry")]
    Expired,

    /// Another PC is waiting for approval, or started streaming before this one was admitted.
    #[error("The phone is busy with another PC. Connect again to retry")]
    PromptBusy,

    /// The phone could not verify this PC's response.
    #[error("Pairing failed: the phone rejected this PC's identity")]
    Rejected,

    /// The connection ended after this PC identified itself but before it was approved.
    #[error("Pairing was interrupted ({0}). Connect again to retry")]
    Interrupted(String),

    /// The phone requires a pairing version this build does not know.
    #[error("Pairing needs a newer CamCraft on this PC (phone uses pairing version {0})")]
    UnsupportedVersion(u8),

    /// The peer broke the handshake rules, which may mean someone is tampering with it.
    #[error("Pairing stopped: the phone sent an invalid pairing message ({0})")]
    Violation(&'static str),

    /// The identity key could not be read or created.
    #[error("Pairing key {} is unavailable: {reason}", path.display())]
    Key { path: PathBuf, reason: String },
}

/// Permanent ECDSA P-256 identity of this PC. The private key never leaves the machine.
pub struct DesktopIdentity {
    key: EcdsaKeyPair,
    public_key: [u8; PAIR_PUBLIC_KEY_LEN],
}

impl DesktopIdentity {
    /// Loads the identity from `dir`, creating it on first use.
    ///
    /// An unreadable or damaged key is reported instead of replaced, because replacing it would
    /// silently unpair every phone.
    pub fn load_or_create(dir: &Path) -> Result<Self, PairingError> {
        let path = dir.join(KEY_FILE_NAME);
        let result = match fs::read(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => create_key(dir, &path),
            other => other.map_err(|e| e.to_string()),
        };
        result
            .and_then(|pkcs8| Self::from_pkcs8(&pkcs8))
            .map_err(|reason| PairingError::Key { path, reason })
    }

    fn from_pkcs8(pkcs8: &[u8]) -> Result<Self, String> {
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8)
            .map_err(|e| format!("not a valid P-256 key ({e})"))?;
        let public_key = key
            .public_key()
            .as_ref()
            .try_into()
            .map_err(|_| "unexpected public key length".to_owned())?;
        Ok(Self { key, public_key })
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, String> {
        self.key
            .sign(&SystemRandom::new(), message)
            .map(|signature| signature.as_ref().to_vec())
            .map_err(|_| "signing failed".to_owned())
    }
}

/// Creates the key atomically so that a GUI and a CLI started together agree on one identity.
fn create_key(dir: &Path, path: &Path) -> Result<Vec<u8>, String> {
    // Keeps the temporary files of simultaneous calls in this process apart.
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom::new())
        .map_err(|_| "key generation failed".to_owned())?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;

    let temp = dir.join(format!(
        "{KEY_FILE_NAME}.{}.{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_file(&temp);
    let written = write_private_file(&temp, pkcs8.as_ref())
        // Unlike `rename`, `hard_link` never replaces a key another process just created.
        .and_then(|()| match fs::hard_link(&temp, path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            other => other,
        })
        .and_then(|()| fs::read(path));
    let _ = fs::remove_file(&temp);
    written.map_err(|e| e.to_string())
}

fn write_private_file(path: &Path, contents: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(contents)?;
    file.sync_all()
}

/// Returns the per-user directory that holds the identity key.
#[must_use]
pub fn default_identity_dir() -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        identity_dir_from(
            std::env::var_os("LOCALAPPDATA").as_deref(),
            None,
            "CamCraft",
        )
    } else {
        identity_dir_from(
            std::env::var_os("XDG_DATA_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
            "camcraft",
        )
    }
}

fn identity_dir_from(
    data_dir: Option<&OsStr>,
    home: Option<&OsStr>,
    app_dir: &str,
) -> Option<PathBuf> {
    // The XDG specification requires relative paths to be ignored.
    let absolute = |dir: Option<&OsStr>| dir.map(PathBuf::from).filter(|dir| dir.is_absolute());
    absolute(data_dir)
        .or_else(|| absolute(home).map(|home| home.join(".local").join("share")))
        .map(|dir| dir.join(app_dir))
}

fn client_name() -> String {
    #[cfg(target_os = "linux")]
    let name = fs::read_to_string("/proc/sys/kernel/hostname").ok();
    #[cfg(not(target_os = "linux"))]
    let name = std::env::var("COMPUTERNAME").ok();

    let name: String = name
        .unwrap_or_default()
        .trim()
        .chars()
        .take(MAX_CLIENT_NAME_CHARS)
        .collect();
    if name.is_empty() {
        "CamCraft PC".to_owned()
    } else {
        name
    }
}

enum Stage {
    /// No pairing message seen; old Android versions and USB stay here.
    Idle,
    Responded {
        commitment: [u8; PAIR_COMMITMENT_LEN],
        client_nonce: [u8; PAIR_NONCE_LEN],
        public_key: [u8; PAIR_PUBLIC_KEY_LEN],
        code_shown: bool,
    },
    Done,
}

/// Handshake state of one connection.
pub(crate) struct PairingHandshake {
    stage: Stage,
}

impl PairingHandshake {
    pub(crate) const fn new() -> Self {
        Self { stage: Stage::Idle }
    }

    /// True after this PC identified itself and before the phone approved it.
    pub(crate) const fn awaiting_approval(&self) -> bool {
        matches!(self.stage, Stage::Responded { .. })
    }

    /// Answers `PAIR_CHALLENGE`.
    pub(crate) fn on_challenge(
        &mut self,
        challenge: &PairChallenge,
        identity_dir: Option<&Path>,
    ) -> Result<PairResponse, PairingError> {
        if !matches!(self.stage, Stage::Idle) {
            return Err(PairingError::Violation("unexpected challenge"));
        }
        if challenge.pairing_version != PAIRING_VERSION {
            return Err(PairingError::UnsupportedVersion(challenge.pairing_version));
        }
        let key_error = |reason: String| PairingError::Key {
            path: identity_dir.unwrap_or(Path::new(KEY_FILE_NAME)).to_owned(),
            reason,
        };
        let dir = identity_dir.ok_or_else(|| key_error("no home directory".to_owned()))?;
        let identity = DesktopIdentity::load_or_create(dir)?;

        let mut client_nonce = [0u8; PAIR_NONCE_LEN];
        aws_lc_rs::rand::fill(&mut client_nonce)
            .map_err(|_| key_error("system random generator failed".to_owned()))?;
        let message = pairing_message(&challenge.commitment, &client_nonce, &identity.public_key);
        let signature = identity.sign(&message).map_err(key_error)?;

        self.stage = Stage::Responded {
            commitment: challenge.commitment,
            client_nonce,
            public_key: identity.public_key,
            code_shown: false,
        };
        Ok(PairResponse {
            client_name: client_name(),
            public_key: identity.public_key,
            client_nonce,
            signature,
        })
    }

    /// Checks `PAIR_REVEAL` against the commitment and returns the code to show.
    pub(crate) fn on_reveal(&mut self, reveal: &PairReveal) -> Result<String, PairingError> {
        let Stage::Responded {
            commitment,
            client_nonce,
            public_key,
            code_shown,
        } = &mut self.stage
        else {
            return Err(PairingError::Violation("unexpected reveal"));
        };
        if *code_shown {
            return Err(PairingError::Violation("repeated reveal"));
        }
        if !reveal.opens(commitment) {
            return Err(PairingError::Violation("nonce does not match"));
        }
        *code_shown = true;
        Ok(pairing_code(&reveal.nonce, client_nonce, public_key))
    }

    /// Applies `PAIR_STATUS`; only `approved` lets the session continue.
    pub(crate) fn on_status(&mut self, status: PairStatus) -> Result<(), PairingError> {
        match (&self.stage, status.state) {
            (Stage::Idle, PairState::Busy) => Err(PairingError::PhoneBusy),
            (Stage::Responded { .. }, state) => match state {
                PairState::Approved => {
                    self.stage = Stage::Done;
                    Ok(())
                }
                PairState::Denied => Err(PairingError::Denied),
                PairState::Expired => Err(PairingError::Expired),
                PairState::Busy => Err(PairingError::PromptBusy),
                PairState::Invalid => Err(PairingError::Rejected),
                PairState::Unknown => Err(PairingError::Violation("unknown status")),
            },
            _ => Err(PairingError::Violation("unexpected status")),
        }
    }

    /// Called for every packet that belongs to an open session.
    pub(crate) fn on_session_packet(&mut self) -> Result<(), PairingError> {
        if self.awaiting_approval() {
            return Err(PairingError::Violation("session data before approval"));
        }
        self.stage = Stage::Done;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1, UnparsedPublicKey};
    use camcraft_protocol::pairing_commitment;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("camcraft-pairing-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const NONCE: [u8; PAIR_NONCE_LEN] = [7; PAIR_NONCE_LEN];

    fn challenge() -> PairChallenge {
        PairChallenge {
            pairing_version: PAIRING_VERSION,
            commitment: pairing_commitment(&NONCE),
        }
    }

    fn status(state: PairState) -> PairStatus {
        PairStatus { state }
    }

    #[test]
    fn identity_is_created_once_privately_and_reused() {
        let dir = TempDir::new("identity");
        let first = DesktopIdentity::load_or_create(&dir.0).unwrap();
        let second = DesktopIdentity::load_or_create(&dir.0).unwrap();
        assert_eq!(first.public_key, second.public_key);
        assert_eq!(first.public_key[0], 4);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.0.join(KEY_FILE_NAME))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn simultaneous_first_use_agrees_on_one_identity() {
        const THREADS: usize = 8;
        for _ in 0..10 {
            let dir = TempDir::new("simultaneous");
            let barrier = std::sync::Barrier::new(THREADS);
            let keys: Vec<_> = std::thread::scope(|scope| {
                let threads: Vec<_> = (0..THREADS)
                    .map(|_| {
                        scope.spawn(|| {
                            barrier.wait();
                            DesktopIdentity::load_or_create(&dir.0).unwrap().public_key
                        })
                    })
                    .collect();
                threads.into_iter().map(|t| t.join().unwrap()).collect()
            });
            assert!(keys.iter().all(|key| *key == keys[0]));
            assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
        }
    }

    #[test]
    fn damaged_identity_is_reported_and_kept() {
        let dir = TempDir::new("damaged");
        fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(KEY_FILE_NAME);
        fs::write(&path, b"broken").unwrap();
        assert!(matches!(
            DesktopIdentity::load_or_create(&dir.0),
            Err(PairingError::Key { .. })
        ));
        assert_eq!(fs::read(&path).unwrap(), b"broken");
    }

    #[test]
    fn response_is_signed_and_code_matches_the_phone() {
        let dir = TempDir::new("flow");
        let mut handshake = PairingHandshake::new();
        let challenge = challenge();
        let response = handshake.on_challenge(&challenge, Some(&dir.0)).unwrap();
        assert!(handshake.awaiting_approval());

        let message = pairing_message(
            &challenge.commitment,
            &response.client_nonce,
            &response.public_key,
        );
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &response.public_key)
            .verify(&message, &response.signature)
            .unwrap();

        let code = handshake.on_reveal(&PairReveal { nonce: NONCE }).unwrap();
        assert_eq!(
            code,
            pairing_code(&NONCE, &response.client_nonce, &response.public_key)
        );
        handshake.on_status(status(PairState::Approved)).unwrap();
        assert!(!handshake.awaiting_approval());
        handshake.on_session_packet().unwrap();
    }

    #[test]
    fn each_connection_uses_a_fresh_client_nonce() {
        let dir = TempDir::new("nonce");
        let respond = || {
            PairingHandshake::new()
                .on_challenge(&challenge(), Some(&dir.0))
                .unwrap()
        };
        let (a, b) = (respond(), respond());
        assert_eq!(a.public_key, b.public_key);
        assert_ne!(a.client_nonce, b.client_nonce);
    }

    #[test]
    fn out_of_order_and_tampered_messages_are_refused() {
        let dir = TempDir::new("order");
        let dir = Some(dir.0.as_path());
        let reveal = PairReveal { nonce: NONCE };
        let violation = |result| matches!(result, Err(PairingError::Violation(_)));

        let mut idle = PairingHandshake::new();
        assert!(violation(idle.on_reveal(&reveal).map(|_| ())));
        assert!(violation(idle.on_status(status(PairState::Approved))));

        let mut responded = PairingHandshake::new();
        responded.on_challenge(&challenge(), dir).unwrap();
        assert!(violation(
            responded.on_challenge(&challenge(), dir).map(|_| ())
        ));
        assert!(violation(responded.on_session_packet()));
        let forged = PairReveal {
            nonce: [8; PAIR_NONCE_LEN],
        };
        assert!(violation(responded.on_reveal(&forged).map(|_| ())));
        responded.on_reveal(&reveal).unwrap();
        assert!(violation(responded.on_reveal(&reveal).map(|_| ())));
        assert!(violation(responded.on_status(status(PairState::Unknown))));

        let mut open = PairingHandshake::new();
        open.on_session_packet().unwrap();
        assert!(violation(open.on_challenge(&challenge(), dir).map(|_| ())));

        let newer = PairChallenge {
            pairing_version: PAIRING_VERSION + 1,
            ..challenge()
        };
        assert!(matches!(
            PairingHandshake::new().on_challenge(&newer, dir),
            Err(PairingError::UnsupportedVersion(2))
        ));
    }

    #[test]
    fn identity_dir_prefers_xdg_and_ignores_relative_paths() {
        let os = |s| Some(OsStr::new(s));
        #[cfg(unix)]
        {
            assert_eq!(
                identity_dir_from(os("/data"), os("/home/a"), "camcraft"),
                Some(PathBuf::from("/data/camcraft"))
            );
            assert_eq!(
                identity_dir_from(os("relative"), os("/home/a"), "camcraft"),
                Some(PathBuf::from("/home/a/.local/share/camcraft"))
            );
        }
        assert_eq!(identity_dir_from(os(""), None, "camcraft"), None);
    }
}
