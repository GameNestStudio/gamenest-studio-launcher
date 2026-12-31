//! Where the refresh tokens live between launcher starts: the Windows Credential Manager, one
//! entry per account.

use crate::error::{AppError, AppResult};

/// The one entry of launcher 0.6.0, from before there was one per account.
pub const LEGACY_NAME: &str = "refresh-token";

/// The entry of one account.
pub fn token_name(user_id: &str) -> String {
    format!("{LEGACY_NAME}:{user_id}")
}

pub trait SecretStore: Send + Sync {
    fn load(&self, name: &str) -> AppResult<Option<String>>;
    fn save(&self, name: &str, token: &str) -> AppResult<()>;
    /// Removing a token that is not there is fine.
    fn clear(&self, name: &str) -> AppResult<()>;
}

pub struct KeyringStore {
    service: String,
}

impl KeyringStore {
    /// `service` is the app identifier; tests pass another one, so they never touch a real sign-in.
    pub fn new(service: impl Into<String>) -> Self {
        Self { service: service.into() }
    }

    fn entry(&self, name: &str) -> AppResult<keyring::Entry> {
        keyring::Entry::new(&self.service, name).map_err(|error| store_error("öffnen", error))
    }
}

impl SecretStore for KeyringStore {
    fn load(&self, name: &str) -> AppResult<Option<String>> {
        match self.entry(name)?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(store_error("lesen", error)),
        }
    }

    fn save(&self, name: &str, token: &str) -> AppResult<()> {
        self.entry(name)?.set_password(token).map_err(|error| store_error("speichern", error))
    }

    fn clear(&self, name: &str) -> AppResult<()> {
        match self.entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(store_error("löschen", error)),
        }
    }
}

fn store_error(action: &str, error: keyring::Error) -> AppError {
    AppError::new(format!(
        "Die Anmeldung ließ sich in der Windows-Anmeldeinformationsverwaltung nicht {action}: {error}"
    ))
}

/// For tests: keeps the tokens in memory.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemoryStore(std::sync::Mutex<std::collections::BTreeMap<String, String>>);

#[cfg(test)]
impl MemoryStore {
    pub(crate) fn with(name: &str, token: &str) -> Self {
        let store = Self::default();
        store.0.lock().unwrap().insert(name.to_string(), token.to_string());
        store
    }

    /// The names of all entries, sorted.
    pub(crate) fn names(&self) -> Vec<String> {
        self.0.lock().unwrap().keys().cloned().collect()
    }
}

#[cfg(test)]
impl SecretStore for MemoryStore {
    fn load(&self, name: &str) -> AppResult<Option<String>> {
        Ok(self.0.lock().unwrap().get(name).cloned())
    }
    fn save(&self, name: &str, token: &str) -> AppResult<()> {
        self.0.lock().unwrap().insert(name.to_string(), token.to_string());
        Ok(())
    }
    fn clear(&self, name: &str) -> AppResult<()> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

/// A Credential Manager that refuses everything.
#[cfg(test)]
pub(crate) struct UnreadableStore;

#[cfg(test)]
impl SecretStore for UnreadableStore {
    fn load(&self, _name: &str) -> AppResult<Option<String>> {
        Err(AppError::new("Zugriff verweigert"))
    }
    fn save(&self, _name: &str, _token: &str) -> AppResult<()> {
        Err(AppError::new("Zugriff verweigert"))
    }
    fn clear(&self, _name: &str) -> AppResult<()> {
        Err(AppError::new("Zugriff verweigert"))
    }
}

/// A Credential Manager that can be read and cleared but saves nothing.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct NoSaveStore(pub(crate) MemoryStore);

#[cfg(test)]
impl SecretStore for NoSaveStore {
    fn load(&self, name: &str) -> AppResult<Option<String>> {
        self.0.load(name)
    }
    fn save(&self, _name: &str, _token: &str) -> AppResult<()> {
        Err(AppError::new("Zugriff verweigert"))
    }
    fn clear(&self, name: &str) -> AppResult<()> {
        self.0.clear(name)
    }
}

/// A Credential Manager that refuses to save while `refuse_saves` is on, and works otherwise.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct FlakyStore {
    pub(crate) store: MemoryStore,
    pub(crate) refuse_saves: std::sync::atomic::AtomicBool,
}

#[cfg(test)]
impl SecretStore for FlakyStore {
    fn load(&self, name: &str) -> AppResult<Option<String>> {
        self.store.load(name)
    }
    fn save(&self, name: &str, token: &str) -> AppResult<()> {
        if self.refuse_saves.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(AppError::new("Zugriff verweigert"));
        }
        self.store.save(name, token)
    }
    fn clear(&self, name: &str) -> AppResult<()> {
        self.store.clear(name)
    }
}

/// A Credential Manager that saves only under the name of 0.6.0.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct LegacyOnlyStore(pub(crate) MemoryStore);

#[cfg(test)]
impl SecretStore for LegacyOnlyStore {
    fn load(&self, name: &str) -> AppResult<Option<String>> {
        self.0.load(name)
    }
    fn save(&self, name: &str, token: &str) -> AppResult<()> {
        if name == LEGACY_NAME {
            self.0.save(name, token)
        } else {
            Err(AppError::new("Zugriff verweigert"))
        }
    }
    fn clear(&self, name: &str) -> AppResult<()> {
        self.0.clear(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_identifier_is_the_old_service_name() {
        // The service name is the identifier: another one would lose every saved sign-in.
        let conf: serde_json::Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], "cc.gamenest.studio");
    }

    #[test]
    fn token_names_are_per_account() {
        assert_eq!(LEGACY_NAME, "refresh-token");
        assert_eq!(token_name("abc"), "refresh-token:abc");
    }

    #[test]
    #[ignore = "schreibt in die Windows-Anmeldeinformationsverwaltung"]
    fn keyring_round_trip() {
        let store = KeyringStore::new("cc.gamenest.studio.test");
        store.clear("a").unwrap();
        store.clear("b").unwrap();

        store.save("a", "token-1").unwrap();
        assert_eq!(store.load("a").unwrap().as_deref(), Some("token-1"));
        assert_eq!(store.load("b").unwrap(), None);
        store.save("a", "token-2").unwrap();
        assert_eq!(store.load("a").unwrap().as_deref(), Some("token-2"));

        store.clear("a").unwrap();
        assert_eq!(store.load("a").unwrap(), None);
        store.clear("a").unwrap(); // clearing twice is fine
    }

    #[test]
    fn memory_store_round_trip() {
        let store = MemoryStore::default();
        assert_eq!(store.load("a").unwrap(), None);
        store.save("b", "token-2").unwrap();
        store.save("a", "token-1").unwrap();
        assert_eq!(store.load("a").unwrap().as_deref(), Some("token-1"));
        assert_eq!(store.names(), ["a", "b"]);
        store.clear("a").unwrap();
        assert_eq!(store.load("a").unwrap(), None);
        assert_eq!(store.names(), ["b"]);
    }
}
