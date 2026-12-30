//! Secrets for GraphLink peers (docs/vault.md): the rules of a write-only `Secret` entity over a store the machine keeps safe.
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

pub mod bridge;
pub mod cli;
pub mod peer;
pub mod serve;

/// Where the values live. A store reports failures as text that never contains a value.
pub trait Store: Send + Sync {
    fn set(&self, name: &str, value: &str) -> Result<(), String>;
    fn get(&self, name: &str) -> Result<Option<String>, String>;
    fn delete(&self, name: &str) -> Result<(), String>;
}

/// Nothing is kept past the process: for tests, and for a peer that must not keep anything.
#[derive(Default)]
pub struct Memory { values: Mutex<HashMap<String, String>> }
impl Memory {
    /// what the store holds (a test's view; a peer reads through `Vault::value`)
    pub fn get_value(&self, name: &str) -> Option<String> { self.values.lock().unwrap().get(name).cloned() }
}
impl std::fmt::Debug for Memory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "Memory({} values, hidden)", self.values.lock().unwrap().len()) }
}
impl Store for Memory {
    fn set(&self, name: &str, value: &str) -> Result<(), String> { self.values.lock().unwrap().insert(name.into(), value.into()); Ok(()) }
    fn get(&self, name: &str) -> Result<Option<String>, String> { Ok(self.values.lock().unwrap().get(name).cloned()) }
    fn delete(&self, name: &str) -> Result<(), String> { self.values.lock().unwrap().remove(name); Ok(()) }
}

/// The system's secret store (Keychain, Credential Manager, Secret Service), service `graphlink-vault`, account = the name.
pub struct Native;
const SERVICE: &str = "graphlink-vault";
impl Native {
    fn entry(name: &str) -> Result<keyring::Entry, String> { keyring::Entry::new(SERVICE, name).map_err(|e| format!("no secret store on this machine: {e}")) }
}
impl Store for Native {
    fn set(&self, name: &str, value: &str) -> Result<(), String> { Native::entry(name)?.set_password(value).map_err(|e| format!("the secret store refused the write: {e}")) }
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        match Native::entry(name)?.get_password() { Ok(v) => Ok(Some(v)), Err(keyring::Error::NoEntry) => Ok(None), Err(e) => Err(format!("the secret store could not be read: {e}")) }
    }
    fn delete(&self, name: &str) -> Result<(), String> {
        match Native::entry(name)?.delete_credential() { Ok(()) | Err(keyring::Error::NoEntry) => Ok(()), Err(e) => Err(format!("the secret store refused the delete: {e}")) }
    }
}

pub fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 128 || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err(format!("a secret's name is 1 to 128 characters of letters, digits, - _ and . (got {} characters)", name.chars().count()));
    }
    Ok(())
}
pub fn check_value(value: &str) -> Result<(), String> {
    if value.is_empty() || value.chars().any(|c| c.is_control()) { return Err("a secret's value is not empty and is one line (no control character)".into()); }
    Ok(())
}

pub struct Vault {
    store: Arc<dyn Store>,
    /// the secrets whose entity exists, and when each was written (None: set elsewhere or not set)
    made: BTreeMap<String, Option<f64>>,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.debug_struct("Vault").field("secrets", &self.made.keys().collect::<Vec<_>>()).finish_non_exhaustive() }
}

impl Vault {
    pub fn new(store: Arc<dyn Store>) -> Vault { Vault { store, made: BTreeMap::new() } }
    /// the system's store; an error on a machine that has none
    pub fn open() -> Result<Vault, String> { Native::entry("probe").map(|_| Vault::new(Arc::new(Native))) }

    /// Makes the entity (idempotent); with a value, writes it.
    pub fn create(&mut self, name: &str, value: Option<&str>, now: f64) -> Result<(), String> {
        check_name(name)?;
        if let Some(v) = value { check_value(v)?; }
        self.made.entry(name.to_string()).or_insert(None);
        if let Some(v) = value { self.write(name, v, now)?; }
        Ok(())
    }

    pub fn write(&mut self, name: &str, value: &str, now: f64) -> Result<(), String> {
        check_name(name)?;
        if !self.made.contains_key(name) { return Err(format!("secret {name} does not exist: create it first")); }
        check_value(value)?;
        self.store.set(name, value)?;
        self.made.insert(name.to_string(), Some(now));
        Ok(())
    }

    /// Deletes the value from the store and the entity.
    pub fn forget(&mut self, name: &str) { if self.made.remove(name).is_some() { let _ = self.store.delete(name); } }

    /// The props of the entity: that a value is held and when it was written, never the value. None: no such secret.
    pub fn props(&self, name: &str) -> Option<Vec<(String, J)>> {
        let at = self.made.get(name)?;
        let set = at.is_some() || self.store.get(name).ok().flatten().is_some();
        Some(vec![("set".into(), json!(set)), ("set_at".into(), at.map(|t| json!(t)).unwrap_or(J::Null))])
    }

    /// The value, for the embedding peer's own code at the moment it needs it.
    pub fn value(&self, name: &str) -> Option<String> { if self.made.contains_key(name) { self.store.get(name).ok().flatten() } else { None } }

    pub fn names(&self) -> Vec<String> { self.made.keys().cloned().collect() }
}
