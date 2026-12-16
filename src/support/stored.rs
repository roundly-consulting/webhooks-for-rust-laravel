//! Stored payloads and bodies: `enc:` + Laravel-encrypted text, or `raw:` + the text (the PHP
//! twin's `StoredText` cast), so turning encryption on or off never strands old rows.

use crate::config::WebhooksConfig;
use crate::error::WebhooksError;

const ENCRYPTED: &str = "enc:";
const PLAIN: &str = "raw:";

/// The stored form of `text`.
pub(crate) fn write(text: &str, config: &WebhooksConfig) -> Result<String, WebhooksError> {
    if config.encrypt_payloads {
        let encrypted = laravel::crypt::encrypt_string(text).map_err(|_| WebhooksError::EncryptionUnavailable)?;
        Ok(format!("{ENCRYPTED}{encrypted}"))
    } else {
        Ok(format!("{PLAIN}{text}"))
    }
}

/// The text behind a stored value; `None` when absent or unreadable.
pub(crate) fn read(stored: Option<&str>) -> Option<String> {
    let stored = stored?;
    if let Some(encrypted) = stored.strip_prefix(ENCRYPTED) {
        return laravel::crypt::decrypt_string(encrypted).ok();
    }
    stored.strip_prefix(PLAIN).map(str::to_owned)
}

/// A row the database returned but a column of which could not be read (a value that no longer
/// decrypts).
pub(crate) fn undecodable(error: &laravel::Error) -> bool {
    matches!(
        error.downcast_ref::<laravel::db::DatabaseError>(),
        Some(laravel::db::DatabaseError::ColumnDecode { .. })
    )
}
