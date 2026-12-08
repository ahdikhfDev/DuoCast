//! Local persistence and secrets.
//!
//! SQLite stores profiles, scenes, destinations, device trust and session
//! history. Stream keys and relay tokens never enter SQLite or `config.toml`; they
//! live in the OS keychain through [`secrets::SecretStore`].

pub mod db;
pub mod secrets;

pub use db::{
    Database, Destination, LATEST_SCHEMA_VERSION, Profile, SceneSummary, SessionEvent,
    SessionRecord, StorageError,
};
pub use secrets::{KeychainError, SecretStore};
