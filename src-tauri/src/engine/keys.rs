//! The Google key. It lives in the Keychain and is never printed, logged or returned.

use std::sync::Mutex;

use super::{err, Result};

pub trait KeyStore: Send + Sync {
    fn get(&self) -> Result<Option<String>>;
    fn set(&self, key: &str) -> Result<()>;
    fn delete(&self) -> Result<()>;
    /// False when the key is gone once the app closes. An old copy is then left where it is.
    fn lasts(&self) -> bool;
}

const ACCOUNT: &str = "gemini-api-key";

pub struct Keychain {
    pub service: String,
}

impl Keychain {
    fn entry(&self) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, ACCOUNT).map_err(failed)
    }
}

/// The error inside can hold the stored bytes, so it is dropped here and not written anywhere.
fn failed(_: keyring::Error) -> super::EngineError {
    err("keychain", "The Mac's Keychain did not answer. Unlock it and try again.")
}

impl KeyStore for Keychain {
    fn get(&self) -> Result<Option<String>> {
        match self.entry()?.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(failed(e)),
        }
    }
    fn set(&self, key: &str) -> Result<()> {
        self.entry()?.set_password(key).map_err(failed)
    }
    fn delete(&self) -> Result<()> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(failed(e)),
        }
    }
    fn lasts(&self) -> bool {
        true
    }
}

/// For development and tests.
#[derive(Default)]
pub struct InMemory {
    key: Mutex<Option<String>>,
    pub lasts: bool,
}

impl InMemory {
    pub fn with(key: &str) -> Self {
        Self { key: Mutex::new(Some(key.into())), lasts: false }
    }
}

impl KeyStore for InMemory {
    fn get(&self) -> Result<Option<String>> {
        Ok(self.key.lock().unwrap().clone())
    }
    fn set(&self, key: &str) -> Result<()> {
        *self.key.lock().unwrap() = Some(key.into());
        Ok(())
    }
    fn delete(&self) -> Result<()> {
        *self.key.lock().unwrap() = None;
        Ok(())
    }
    fn lasts(&self) -> bool {
        self.lasts
    }
}
