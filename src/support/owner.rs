//! Owners: their keys must fit the `owner_id` column, and scope endpoint queries.

use package_toolkit_for_rust_laravel::reference::{ModelRef, RefKey};

use crate::error::WebhooksError;

/// The owner's integer key (only `bigint` owner keys are supported).
pub(crate) fn key(owner: &ModelRef) -> Result<i64, WebhooksError> {
    match &owner.id {
        RefKey::Int(id) => Ok(*id),
        RefKey::String(id) if id.len() <= 19 && !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()) => {
            id.parse::<i64>().map_err(|_| mismatch(owner))
        }
        RefKey::String(_) => Err(mismatch(owner)),
    }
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
        for bad in ["", "01ARZ3NDEKTSV4RRFFQ69G5FAV", "99999999999999999999", "-1"] {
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
