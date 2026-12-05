//! Owners: their keys must fit the `owner_id` column, and scope endpoint queries.

use package_toolkit_for_rust_laravel::reference::ModelRef;

use crate::error::WebhooksError;

/// The owner's integer key (only `bigint` owner keys are supported).
pub(crate) fn key(owner: &ModelRef) -> Result<i64, WebhooksError> {
    // Canonical spellings only: `"05"` never names row 5.
    owner.int_key().ok_or_else(|| mismatch(owner))
}

fn mismatch(owner: &ModelRef) -> WebhooksError {
    WebhooksError::KeyTypeMismatch {
        owner: owner.kind.clone(),
        key_type: "bigint".to_owned(),
    }
}

/// Whether a row's owner columns name `owner`.
pub(crate) fn owns(owner: &ModelRef, owner_type: Option<&str>, owner_id: Option<i64>) -> bool {
    owner_type == Some(owner.kind.as_str()) && owner_id.is_some() && key(owner).ok() == owner_id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_keys_must_fit_a_bigint() {
        assert_eq!(key(&ModelRef::new("Team", 5_i64)).ok(), Some(5));
        assert_eq!(key(&ModelRef::new("Team", "42")).ok(), Some(42));
        for bad in [
            "",
            "01ARZ3NDEKTSV4RRFFQ69G5FAV",
            "99999999999999999999",
            "-1",
            "05",
            "+5",
            " 5",
        ] {
            assert!(
                matches!(
                    key(&ModelRef::new("Team", bad)),
                    Err(WebhooksError::KeyTypeMismatch { .. })
                ),
                "{bad}"
            );
        }
        let team = ModelRef::new("Team", 5_i64);
        assert!(owns(&team, Some("Team"), Some(5)));
        assert!(!owns(&team, Some("User"), Some(5)));
        assert!(!owns(&team, Some("Team"), None));
        assert!(!owns(&team, None, Some(5)));
    }
}
