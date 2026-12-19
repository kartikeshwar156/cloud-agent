//! Secrets store: values encrypted with AES-256-GCM in the `secrets` table. Used for database
//! passwords now; environment variables, job tokens and OAuth secrets later.
//!
//! The key is 32 bytes from `CA_SECRET_KEY` (64 hex characters) or, if that is unset, from
//! `CA_SECRET_KEY_FILE` (default `~/.config/cloud-agent/secret.key`), which is created on the
//! first start. Back the key up: without it the stored values can't be read. (Database VMs
//! keep their data either way; a new password is applied at their next boot.)
//!
//! Each value is bound to its scope and name (additional authenticated data), so a row copied
//! to another scope does not decrypt.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use sqlx::PgPool;

#[derive(Clone)]
pub struct SecretKey([u8; 32]);

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretKey(..)")
    }
}

impl SecretKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn from_hex(hex: &str) -> Result<Self> {
        let hex = hex.trim();
        if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            bail!("a secret key is 64 hex characters (32 bytes), e.g. from `openssl rand -hex 32`");
        }
        let mut key = [0u8; 32];
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)?;
        }
        Ok(Self(key))
    }

    pub fn generate() -> Result<Self> {
        let mut key = [0u8; 32];
        SystemRandom::new().fill(&mut key).map_err(|_| anyhow::anyhow!("no system randomness"))?;
        Ok(Self(key))
    }

    fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Reads the key file, or creates it (mode 0600) with a new key.
    pub fn load_or_create(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_hex(&text).with_context(|| format!("reading the secret key {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let key = Self::generate()?;
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                write_private(path, &key.to_hex())?;
                tracing::warn!(path = %path.display(), "created a new secret key; back it up, the stored passwords need it");
                Ok(key)
            }
            Err(e) => Err(e).with_context(|| format!("reading the secret key {}", path.display())),
        }
    }

    pub fn default_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/root".into());
        PathBuf::from(home).join(".config/cloud-agent/secret.key")
    }

    fn sealing_key(&self) -> LessSafeKey {
        LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &self.0).expect("32-byte key"))
    }

    /// Returns (nonce, ciphertext + tag).
    pub fn encrypt(&self, scope: &str, name: &str, plaintext: &str) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).map_err(|_| anyhow::anyhow!("no system randomness"))?;
        let mut data = plaintext.as_bytes().to_vec();
        self.sealing_key()
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(aad(scope, name)), &mut data)
            .map_err(|_| anyhow::anyhow!("encryption failed"))?;
        Ok((nonce.to_vec(), data))
    }

    pub fn decrypt(&self, scope: &str, name: &str, nonce: &[u8], ciphertext: &[u8]) -> Result<String> {
        let nonce: [u8; NONCE_LEN] = nonce.try_into().context("bad nonce length")?;
        let mut data = ciphertext.to_vec();
        let plain = self
            .sealing_key()
            .open_in_place(Nonce::assume_unique_for_key(nonce), Aad::from(aad(scope, name)), &mut data)
            .map_err(|_| {
                anyhow::anyhow!(
                    "secret {scope}/{name} can't be decrypted: the secret key changed (CA_SECRET_KEY / \
                     CA_SECRET_KEY_FILE)"
                )
            })?;
        Ok(String::from_utf8(plain.to_vec())?)
    }
}

fn aad(scope: &str, name: &str) -> Vec<u8> {
    format!("{scope}\n{name}").into_bytes()
}

#[cfg(unix)]
fn write_private(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

/// The value, creating it with `generate` the first time. Safe when called concurrently: the
/// first writer wins and everyone reads its value.
pub async fn get_or_create(
    db: &PgPool,
    key: &SecretKey,
    scope: &str,
    name: &str,
    generate: impl FnOnce() -> Result<String>,
) -> Result<String> {
    if let Some(v) = get(db, key, scope, name).await? {
        return Ok(v);
    }
    let (nonce, ct) = key.encrypt(scope, name, &generate()?)?;
    sqlx::query(
        "INSERT INTO secrets (scope, name, nonce, ciphertext) VALUES ($1, $2, $3, $4)
         ON CONFLICT (scope, name) DO NOTHING",
    )
    .bind(scope)
    .bind(name)
    .bind(nonce)
    .bind(ct)
    .execute(db)
    .await?;
    get(db, key, scope, name).await?.context("secret vanished right after insert")
}

pub async fn get(db: &PgPool, key: &SecretKey, scope: &str, name: &str) -> Result<Option<String>> {
    let row: Option<(Vec<u8>, Vec<u8>)> =
        sqlx::query_as("SELECT nonce, ciphertext FROM secrets WHERE scope = $1 AND name = $2")
            .bind(scope)
            .bind(name)
            .fetch_optional(db)
            .await?;
    row.map(|(n, c)| key.decrypt(scope, name, &n, &c)).transpose()
}

/// Deletes every secret of a scope (e.g. a service whose data was deleted).
pub async fn delete_scope(db: &PgPool, scope: &str) -> Result<u64> {
    Ok(sqlx::query("DELETE FROM secrets WHERE scope = $1").bind(scope).execute(db).await?.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_decrypt_only_with_the_same_key_scope_and_name() {
        let key = SecretKey::from_hex(&"ab".repeat(32)).unwrap();
        let (nonce, ct) = key.encrypt("service:shop:postgres", "password", "s3cret").unwrap();
        assert!(!ct.windows(6).any(|w| w == b"s3cret"), "stored encrypted");
        assert_eq!(key.decrypt("service:shop:postgres", "password", &nonce, &ct).unwrap(), "s3cret");
        assert!(key.decrypt("service:other:postgres", "password", &nonce, &ct).is_err(), "bound to its scope");
        let other = SecretKey::from_hex(&"cd".repeat(32)).unwrap();
        let err = other.decrypt("service:shop:postgres", "password", &nonce, &ct).unwrap_err();
        assert!(err.to_string().contains("secret key changed"), "{err}");

        let (n2, _) = key.encrypt("s", "n", "x").unwrap();
        assert_ne!(nonce, n2, "a fresh nonce every time");
        assert!(SecretKey::from_hex("abc").is_err());
    }

    #[test]
    fn the_key_file_is_created_once_and_private() {
        let dir = std::env::temp_dir().join(format!("ca-secret-key-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested/secret.key");
        let a = SecretKey::load_or_create(&path).unwrap();
        let b = SecretKey::load_or_create(&path).unwrap();
        assert_eq!(a.0, b.0, "the second start reads the same key");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
