//! Secret storage.
//!
//! Mail passwords, OAuth refresh tokens and AI API keys live in the OS
//! keychain (macOS Keychain, Windows Credential Manager, Linux Secret
//! Service). The database only stores the secret's name, such as
//! `mail:info@example.com` or `llm:openai`.
//!
//! Secrets travel as [`SecretString`], which hides its value from `Debug`
//! output and logs and wipes memory on drop.

use std::collections::HashMap;
use std::sync::Mutex;

use ps_core::{Error, Result};
pub use secrecy::{ExposeSecret, SecretString};

/// Service name under which every secret is filed in the keychain.
pub const SERVICE: &str = "com.productivitysuite.desktop";

/// Anything that can hold secrets by name.
pub trait Vault: Send + Sync {
    fn set(&self, name: &str, secret: &SecretString) -> Result<()>;
    fn get(&self, name: &str) -> Result<Option<SecretString>>;
    fn delete(&self, name: &str) -> Result<()>;

    fn exists(&self, name: &str) -> Result<bool> {
        Ok(self.get(name)?.is_some())
    }
}

fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 200
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:@+-".contains(c));
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(format!("bad secret name: {name:?}")))
    }
}

/// The real vault, backed by the OS keychain.
pub struct KeyringVault {
    service: String,
}

impl KeyringVault {
    pub fn new() -> Self {
        Self::with_service(SERVICE)
    }

    pub fn with_service(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, name: &str) -> Result<keyring::Entry> {
        check_name(name)?;
        keyring::Entry::new(&self.service, name).map_err(vault_err)
    }
}

impl Default for KeyringVault {
    fn default() -> Self {
        Self::new()
    }
}

fn vault_err(e: keyring::Error) -> Error {
    Error::Vault(e.to_string())
}

impl Vault for KeyringVault {
    fn set(&self, name: &str, secret: &SecretString) -> Result<()> {
        self.entry(name)?
            .set_password(secret.expose_secret())
            .map_err(vault_err)?;
        tracing::info!(name, "secret saved");
        Ok(())
    }

    fn get(&self, name: &str) -> Result<Option<SecretString>> {
        match self.entry(name)?.get_password() {
            Ok(p) => Ok(Some(SecretString::from(p))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(vault_err(e)),
        }
    }

    fn delete(&self, name: &str) -> Result<()> {
        match self.entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {
                tracing::info!(name, "secret deleted");
                Ok(())
            }
            Err(e) => Err(vault_err(e)),
        }
    }
}

/// An in memory vault for tests and for machines with no keychain.
#[derive(Default)]
pub struct MemoryVault {
    items: Mutex<HashMap<String, SecretString>>,
}

impl Vault for MemoryVault {
    fn set(&self, name: &str, secret: &SecretString) -> Result<()> {
        check_name(name)?;
        self.items
            .lock()
            .unwrap()
            .insert(name.to_string(), secret.clone());
        Ok(())
    }

    fn get(&self, name: &str) -> Result<Option<SecretString>> {
        check_name(name)?;
        Ok(self.items.lock().unwrap().get(name).cloned())
    }

    fn delete(&self, name: &str) -> Result<()> {
        check_name(name)?;
        self.items.lock().unwrap().remove(name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_vault_round_trip() {
        let v = MemoryVault::default();
        assert!(!v.exists("llm:openai").unwrap());
        v.set("llm:openai", &SecretString::from("sk-test")).unwrap();
        assert_eq!(
            v.get("llm:openai").unwrap().unwrap().expose_secret(),
            "sk-test"
        );
        v.delete("llm:openai").unwrap();
        assert!(v.get("llm:openai").unwrap().is_none());
    }

    #[test]
    fn rejects_odd_names() {
        let v = MemoryVault::default();
        assert!(v.set("", &SecretString::from("x")).is_err());
        assert!(v.set("a/b", &SecretString::from("x")).is_err());
        assert!(v
            .set("mail:info@example.com", &SecretString::from("x"))
            .is_ok());
    }

    #[test]
    fn secret_is_hidden_in_debug_output() {
        let s = SecretString::from("hunter2");
        assert!(!format!("{s:?}").contains("hunter2"));
    }
}
