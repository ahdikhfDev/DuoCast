//! OS keychain access for stream keys and relay tokens.
//!
//! The service name is stable (`duocast`); the username encodes the profile and
//! destination so keys can be rotated or deleted individually. No secret is ever
//! written to SQLite, TOML or logs.

use zeroize::Zeroizing;

#[derive(Debug, thiserror::Error)]
pub enum KeychainError {
    #[error("keychain tidak tersedia: {0}")]
    Unavailable(String),
    #[error("keychain menolak permintaan: {0}")]
    Denied(String),
    #[error("format referensi rahasia tidak valid: {0}")]
    InvalidReference(String),
}

#[derive(Debug, Clone)]
pub struct SecretStore {
    service: String,
}

impl Default for SecretStore {
    fn default() -> Self {
        Self::new("duocast")
    }
}

impl SecretStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    pub fn service(&self) -> &str {
        &self.service
    }

    /// `duocast/<profileId>/<destinationId>` as described in the planning docs.
    pub fn stream_key_reference(profile_id: &str, destination_id: &str) -> String {
        format!("{profile_id}/{destination_id}")
    }

    pub fn set_stream_key(
        &self,
        profile_id: &str,
        destination_id: &str,
        key: &str,
    ) -> Result<(), KeychainError> {
        validate_stream_reference(profile_id, destination_id)?;
        let entry = self.entry(&Self::stream_key_reference(profile_id, destination_id))?;
        entry
            .set_password(key)
            .map_err(|err| KeychainError::Denied(redact_error(&err)))
    }

    pub fn get_stream_key(
        &self,
        profile_id: &str,
        destination_id: &str,
    ) -> Result<Option<Zeroizing<String>>, KeychainError> {
        validate_stream_reference(profile_id, destination_id)?;
        let entry = self.entry(&Self::stream_key_reference(profile_id, destination_id))?;
        match entry.get_password() {
            Ok(value) => Ok(Some(Zeroizing::new(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(KeychainError::Denied(redact_error(&err))),
        }
    }

    pub fn delete_stream_key(
        &self,
        profile_id: &str,
        destination_id: &str,
    ) -> Result<bool, KeychainError> {
        validate_stream_reference(profile_id, destination_id)?;
        let entry = self.entry(&Self::stream_key_reference(profile_id, destination_id))?;
        match entry.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(err) => Err(KeychainError::Denied(redact_error(&err))),
        }
    }

    pub fn set_relay_token(&self, token: &str) -> Result<(), KeychainError> {
        let entry = self.entry("relay-token")?;
        entry
            .set_password(token)
            .map_err(|err| KeychainError::Denied(redact_error(&err)))
    }

    pub fn get_relay_token(&self) -> Result<Option<Zeroizing<String>>, KeychainError> {
        let entry = self.entry("relay-token")?;
        match entry.get_password() {
            Ok(value) => Ok(Some(Zeroizing::new(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(KeychainError::Denied(redact_error(&err))),
        }
    }

    fn entry(&self, username: &str) -> Result<keyring::Entry, KeychainError> {
        if username.is_empty() || username.contains('\0') {
            return Err(KeychainError::InvalidReference(username.to_owned()));
        }
        keyring::Entry::new(&self.service, username)
            .map_err(|err| KeychainError::Unavailable(redact_error(&err)))
    }
}

fn validate_stream_reference(profile_id: &str, destination_id: &str) -> Result<(), KeychainError> {
    if profile_id.is_empty() || destination_id.is_empty() {
        return Err(KeychainError::InvalidReference(format!(
            "{profile_id}/{destination_id}"
        )));
    }
    Ok(())
}

fn redact_error(err: &keyring::Error) -> String {
    // Error strings can contain the service/username but never the secret. Keep
    // them short and free of any platform path noise.
    let text = err.to_string();
    text.chars().take(160).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_is_stable() {
        assert_eq!(
            SecretStore::stream_key_reference("default", "youtube"),
            "default/youtube"
        );
        let store = SecretStore::default();
        assert_eq!(store.service(), "duocast");
    }

    #[test]
    fn rejects_empty_reference_without_touching_the_store() {
        let store = SecretStore::new("duocast-test");
        assert!(matches!(
            store.get_stream_key("", "dest"),
            Err(KeychainError::InvalidReference(_))
        ));
    }
}
