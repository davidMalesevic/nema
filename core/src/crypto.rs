//! Verschlüsselung: AES-256-GCM mit einem Masterkey, der im OS-Schlüsselbund
//! liegt. Fallback ohne Schlüsselbund: Schlüssel wird per Argon2id aus einem
//! Master-Passwort abgeleitet.
//!
//! Dateiformat: `NEM2` || 12-Byte-Nonce || Ciphertext+Tag. Bei `NEM2` geht
//! ein Kontext als AAD in die Prüfsumme ein (Dateityp und Projekt-ID, z.B.
//! `nema:project:<id>`): Eine Datei lässt sich nicht unbemerkt an einem anderen
//! Platz laden. Das alte Format `NEM1` (ohne AAD) wird weiter gelesen und beim
//! nächsten Speichern ersetzt.

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{de::DeserializeOwned, Serialize};
use thiserror::Error;
use zeroize::Zeroizing;

pub const KEY_SIZE: usize = 32;
const NONCE_SIZE: usize = 12;
const MAGIC: &[u8; 4] = b"NEM2";
const MAGIC_V1: &[u8; 4] = b"NEM1";

/// Kontext (AAD) für den Verifier und den gewrappten Masterkey in `key.meta`.
const AAD_VERIFY: &str = "nema:verify";
const AAD_KEY: &str = "nema:wrapped-key";

/// Argon2id-Parameter. Fehlen sie in `key.meta` (ältere Tresore), gelten die
/// Werte von [`Argon2Params::LEGACY`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Argon2Params {
    /// Speicher in KiB
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Argon2Params {
    /// Werte bis Version 0.1.6 (64 MiB, t=3, p=1)
    pub const LEGACY: Argon2Params = Argon2Params { m_cost: 65536, t_cost: 3, p_cost: 1 };
    /// Werte für neue Tresore
    pub const CURRENT: Argon2Params = Argon2Params::LEGACY;
}

#[cfg(not(test))]
pub const KEYCHAIN_SERVICE: &str = "nema-anonymizer";
/// Tests dürfen nie den echten Schlüsselbund-Eintrag überschreiben — sonst
/// passt der Key dort nicht mehr zum Tresor des Nutzers.
#[cfg(test)]
pub const KEYCHAIN_SERVICE: &str = "nema-anonymizer-test";
pub const KEYCHAIN_ACCOUNT: &str = "master-key-v1";

const VERIFY_PLAINTEXT: &[u8] = b"nema-verify-v1";

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("kein OS-Schlüsselbund verfügbar: {0}")]
    KeychainUnavailable(String),
    #[error("Fehler im OS-Schlüsselbund: {0}")]
    Keychain(String),
    #[error("Entschlüsselung fehlgeschlagen — falscher Schlüssel oder beschädigte Daten")]
    Decrypt,
    #[error("ungültiges oder beschädigtes Datenformat")]
    Format,
}

#[derive(Clone)]
pub struct MasterKey(Zeroizing<[u8; KEY_SIZE]>);

impl MasterKey {
    pub fn random() -> Self {
        let mut key = Zeroizing::new([0u8; KEY_SIZE]);
        OsRng.fill_bytes(key.as_mut());
        Self(key)
    }

    pub fn from_bytes(bytes: [u8; KEY_SIZE]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    pub fn as_bytes(&self) -> &[u8; KEY_SIZE] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.as_bytes())
    }

    pub fn from_hex(s: &str) -> Result<Self, CryptoError> {
        let bytes = hex::decode(s).map_err(|_| CryptoError::Format)?;
        let arr: [u8; KEY_SIZE] = bytes.try_into().map_err(|_| CryptoError::Format)?;
        Ok(Self::from_bytes(arr))
    }
}

/// Prüft, ob ein OS-Schlüsselbund prinzipiell funktioniert (Backend vorhanden).
/// `true` auch dann, wenn dort noch kein Schlüssel liegt.
pub fn keychain_backend_available() -> bool {
    match keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT) {
        Ok(entry) => matches!(entry.get_password(), Ok(_) | Err(keyring::Error::NoEntry)),
        Err(_) => false,
    }
}

pub fn keychain_load_key() -> Result<MasterKey, CryptoError> {
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
        .map_err(|e| CryptoError::KeychainUnavailable(e.to_string()))?;
    let hex_key = entry.get_password().map_err(|e| match e {
        keyring::Error::NoEntry => {
            CryptoError::KeychainUnavailable("kein Schlüssel im Schlüsselbund".into())
        }
        other => CryptoError::Keychain(other.to_string()),
    })?;
    MasterKey::from_hex(&hex_key)
}

pub fn keychain_save_key(key: &MasterKey) -> Result<(), CryptoError> {
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
        .map_err(|e| CryptoError::KeychainUnavailable(e.to_string()))?;
    entry
        .set_password(&key.to_hex())
        .map_err(|e| CryptoError::Keychain(e.to_string()))
}

pub fn keychain_delete_key() -> Result<(), CryptoError> {
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
        .map_err(|e| CryptoError::KeychainUnavailable(e.to_string()))?;
    match entry.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(CryptoError::Keychain(e.to_string())),
    }
}

/// Verifiziert, dass der Schlüsselbund den Key auch wirklich persistiert
/// (liefert ihn zurück). Captured kaputte/flüchtige Backends.
pub fn keychain_roundtrip_ok(key: &MasterKey) -> bool {
    if keychain_save_key(key).is_err() {
        return false;
    }
    matches!(keychain_load_key(), Ok(k) if k.to_hex() == key.to_hex())
}

/// Envelope: Masterkey mit einem passwort-abgeleiteten KEK verschlüsseln.
pub fn wrap_key(kek: &MasterKey, key: &MasterKey) -> Vec<u8> {
    encrypt(kek, key.as_bytes(), AAD_KEY)
}

pub fn unwrap_key(kek: &MasterKey, data: &[u8]) -> Result<MasterKey, CryptoError> {
    let plain = decrypt(kek, data, AAD_KEY)?;
    let arr: [u8; KEY_SIZE] = plain.try_into().map_err(|_| CryptoError::Decrypt)?;
    Ok(MasterKey::from_bytes(arr))
}

/// Leitet einen Schlüssel per Argon2id aus einem Passwort ab (Werte von
/// [`Argon2Params::LEGACY`]).
pub fn derive_key_from_password(password: &str, salt: &[u8; 16]) -> MasterKey {
    derive_key_with(password, salt, Argon2Params::LEGACY).expect("gültige Argon2-Parameter")
}

/// Wie [`derive_key_from_password`], mit gespeicherten Parametern. Ungültige
/// Parameter (beschädigte `key.meta`) ergeben einen Formatfehler.
pub fn derive_key_with(password: &str, salt: &[u8; 16], p: Argon2Params) -> Result<MasterKey, CryptoError> {
    let params = Params::new(p.m_cost, p.t_cost, p.p_cost, Some(KEY_SIZE)).map_err(|_| CryptoError::Format)?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = Zeroizing::new([0u8; KEY_SIZE]);
    argon2
        .hash_password_into(password.as_bytes(), salt, out.as_mut())
        .map_err(|_| CryptoError::Format)?;
    Ok(MasterKey(out))
}

fn cipher(key: &MasterKey) -> Aes256Gcm {
    Aes256Gcm::new_from_slice(key.as_bytes()).expect("Schlüssellänge ist fix 32 Byte")
}

/// Verschlüsselt im Format `NEM2`; `aad` bindet die Daten an ihren Platz.
pub fn encrypt(key: &MasterKey, plaintext: &[u8], aad: &str) -> Vec<u8> {
    let mut nonce_bytes = [0u8; NONCE_SIZE];
    OsRng.fill_bytes(&mut nonce_bytes);
    let ct = cipher(key)
        .encrypt(Nonce::from_slice(&nonce_bytes), Payload { msg: plaintext, aad: aad.as_bytes() })
        .expect("Verschlüsselung schlägt nicht fehl");
    let mut out = Vec::with_capacity(MAGIC.len() + NONCE_SIZE + ct.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    out
}

/// Entschlüsselt `NEM2` (mit `aad`) und das alte `NEM1` (ohne AAD).
pub fn decrypt(key: &MasterKey, data: &[u8], aad: &str) -> Result<Vec<u8>, CryptoError> {
    if data.len() < MAGIC.len() + NONCE_SIZE + 16 {
        return Err(CryptoError::Format);
    }
    let nonce = Nonce::from_slice(&data[MAGIC.len()..MAGIC.len() + NONCE_SIZE]);
    let ct = &data[MAGIC.len() + NONCE_SIZE..];
    let aad = match &data[..MAGIC.len()] {
        m if m == MAGIC => aad.as_bytes(),
        m if m == MAGIC_V1 => b"",
        _ => return Err(CryptoError::Format),
    };
    cipher(key).decrypt(nonce, Payload { msg: ct, aad }).map_err(|_| CryptoError::Decrypt)
}

/// Altes Format `NEM1` schreiben (nur für Tests der Umstellung).
#[cfg(test)]
pub(crate) fn encrypt_v1(key: &MasterKey, plaintext: &[u8]) -> Vec<u8> {
    let mut nonce = [0u8; NONCE_SIZE];
    OsRng.fill_bytes(&mut nonce);
    let ct = cipher(key).encrypt(Nonce::from_slice(&nonce), plaintext).expect("Verschlüsselung");
    [MAGIC_V1.as_ref(), &nonce, &ct].concat()
}

/// Im alten Format `NEM1` (ohne Bindung an den Platz)?
pub fn is_legacy(data: &[u8]) -> bool {
    data.starts_with(MAGIC_V1)
}

pub fn seal_json<T: Serialize + ?Sized>(key: &MasterKey, value: &T, aad: &str) -> Result<Vec<u8>, CryptoError> {
    let json = serde_json::to_vec(value).map_err(|_| CryptoError::Format)?;
    Ok(encrypt(key, &json, aad))
}

pub fn open_json<T: DeserializeOwned>(key: &MasterKey, data: &[u8], aad: &str) -> Result<T, CryptoError> {
    let plain = decrypt(key, data, aad)?;
    serde_json::from_slice(&plain).map_err(|_| CryptoError::Format)
}

/// Baut den Verifier für das Passwort-Modus: Versiegelter bekannter Klartext,
/// an dem ein falsches Passwort erkannt wird.
pub fn make_verifier(key: &MasterKey) -> String {
    hex::encode(encrypt(key, VERIFY_PLAINTEXT, AAD_VERIFY))
}

pub fn check_verifier(key: &MasterKey, verifier_hex: &str) -> bool {
    match hex::decode(verifier_hex) {
        Ok(data) => decrypt(key, &data, AAD_VERIFY).map(|p| p == VERIFY_PLAINTEXT).unwrap_or(false),
        Err(_) => false,
    }
}

pub fn new_salt() -> [u8; 16] {
    let mut s = [0u8; 16];
    OsRng.fill_bytes(&mut s);
    s
}

pub fn salt_to_b64(s: &[u8; 16]) -> String {
    B64.encode(s)
}

pub fn salt_from_b64(s: &str) -> Result<[u8; 16], CryptoError> {
    let v = B64.decode(s).map_err(|_| CryptoError::Format)?;
    v.try_into().map_err(|_| CryptoError::Format)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let key = MasterKey::random();
        let data = encrypt(&key, b"hallo welt", "a");
        let back = decrypt(&key, &data, "a").unwrap();
        assert_eq!(back, b"hallo welt");
        // anderer Platz: schlägt fehl
        assert!(matches!(decrypt(&key, &data, "b"), Err(CryptoError::Decrypt)));
    }

    #[test]
    fn legacy_nem1_still_reads() {
        let key = MasterKey::random();
        let mut nonce = [0u8; NONCE_SIZE];
        OsRng.fill_bytes(&mut nonce);
        let ct = cipher(&key).encrypt(Nonce::from_slice(&nonce), b"alt".as_ref()).unwrap();
        let data = [MAGIC_V1.as_ref(), &nonce, &ct].concat();
        assert!(is_legacy(&data));
        assert_eq!(decrypt(&key, &data, "egal").unwrap(), b"alt");
    }

    #[test]
    fn wrong_key_fails() {
        let k1 = MasterKey::random();
        let k2 = MasterKey::random();
        let data = encrypt(&k1, b"geheim", "a");
        assert!(matches!(decrypt(&k2, &data, "a"), Err(CryptoError::Decrypt)));
    }

    #[test]
    fn tamper_detected() {
        let key = MasterKey::random();
        let mut data = encrypt(&key, b"geheim", "a");
        let n = data.len();
        data[n - 1] ^= 1;
        assert!(decrypt(&key, &data, "a").is_err());
    }

    #[test]
    fn garbage_is_format_error() {
        let key = MasterKey::random();
        assert!(matches!(decrypt(&key, b"xx", "a"), Err(CryptoError::Format)));
        assert!(matches!(decrypt(&key, b"", "a"), Err(CryptoError::Format)));
    }

    #[test]
    fn password_derive_deterministic() {
        let salt = new_salt();
        let a = derive_key_from_password("geheim123", &salt);
        let b = derive_key_from_password("geheim123", &salt);
        assert_eq!(a.to_hex(), b.to_hex());
        let c = derive_key_from_password("geheim124", &salt);
        assert_ne!(a.to_hex(), c.to_hex());
    }

    #[test]
    fn wrap_unwrap_roundtrip() {
        let key = MasterKey::random();
        let salt = new_salt();
        let kek = derive_key_from_password("backup-passwort", &salt);
        let wrapped = wrap_key(&kek, &key);
        let back = unwrap_key(&kek, &wrapped).unwrap();
        assert_eq!(back.to_hex(), key.to_hex());
        // falscher KEK schlägt fehl
        let wrong = derive_key_from_password("anderes-passwort", &salt);
        assert!(unwrap_key(&wrong, &wrapped).is_err());
    }

    #[test]
    fn json_roundtrip_and_verifier() {
        #[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
        struct Demo {
            name: String,
            n: u32,
        }
        let key = MasterKey::random();
        let v = Demo { name: "Müller".into(), n: 42 };
        let sealed = seal_json(&key, &v, "demo").unwrap();
        let back: Demo = open_json(&key, &sealed, "demo").unwrap();
        assert_eq!(v, back);

        let verifier = make_verifier(&key);
        assert!(check_verifier(&key, &verifier));
        assert!(!check_verifier(&MasterKey::random(), &verifier));
    }
}
