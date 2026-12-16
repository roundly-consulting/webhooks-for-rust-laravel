//! The key types, chosen at build time because a model's field types can't follow runtime config
//! (the PHP twin's two settings):
//!
//! - [`OwnerKey`], the owner morph on both endpoint tables (`WEBHOOKS_KEY_TYPE`): an integer, or a
//!   UUID / ULID with the `uuid-keys` / `ulid-keys` feature;
//! - [`WebhookId`], the package's own primary keys and the foreign keys between its tables
//!   (`WEBHOOKS_PRIMARY_KEY_TYPE`): an integer, or a UUID / ULID with the `uuid-ids` / `ulid-ids`
//!   feature. Wire ids are ULIDs either way.

use package_toolkit_for_rust_laravel::reference::RefKey;

#[cfg(all(feature = "ulid-keys", feature = "uuid-keys"))]
compile_error!("enable one of the `ulid-keys` and `uuid-keys` features, not both");

#[cfg(all(feature = "ulid-ids", feature = "uuid-ids"))]
compile_error!("enable one of the `ulid-ids` and `uuid-ids` features, not both");

/// An owner's key as the `owner_id` columns store it: an integer, or a ULID / UUID with the
/// `ulid-keys` / `uuid-keys` feature (`WEBHOOKS_KEY_TYPE`).
#[cfg(not(any(feature = "ulid-keys", feature = "uuid-keys")))]
pub type OwnerKey = i64;
/// An owner's key (the `ulid-keys` feature), bound and stored lower case as PHP's `HasUlids`
/// writes it.
#[cfg(feature = "ulid-keys")]
pub type OwnerKey = package_toolkit_for_rust_laravel::ulid::LowerUlid;
/// An owner's key (the `uuid-keys` feature).
#[cfg(feature = "uuid-keys")]
pub type OwnerKey = laravel::str::Uuid;

/// The package's own keys (endpoints, deliveries, attempts) and the foreign keys between its
/// tables: an auto-incrementing integer, or a ULID / version 7 UUID with the `ulid-ids` /
/// `uuid-ids` feature (`WEBHOOKS_PRIMARY_KEY_TYPE`). Both string keys are time-ordered, so key
/// order stays creation order.
#[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
pub type WebhookId = i64;
/// The package's own keys (the `ulid-ids` feature), bound and stored lower case as PHP's
/// `HasUlids` writes them.
#[cfg(feature = "ulid-ids")]
pub type WebhookId = package_toolkit_for_rust_laravel::ulid::LowerUlid;
/// The package's own keys (the `uuid-ids` feature).
#[cfg(feature = "uuid-ids")]
pub type WebhookId = laravel::str::Uuid;

/// The owner key type this build stores (`bigint`, `ulid` or `uuid`): what `WEBHOOKS_KEY_TYPE`
/// must say.
#[must_use]
pub const fn owner_key_type() -> &'static str {
    if cfg!(feature = "ulid-keys") {
        "ulid"
    } else if cfg!(feature = "uuid-keys") {
        "uuid"
    } else {
        "bigint"
    }
}

/// The package's own key type this build stores (`bigint`, `ulid` or `uuid`): what
/// `WEBHOOKS_PRIMARY_KEY_TYPE` must say.
#[must_use]
pub const fn primary_key_type() -> &'static str {
    if cfg!(feature = "ulid-ids") {
        "ulid"
    } else if cfg!(feature = "uuid-ids") {
        "uuid"
    } else {
        "bigint"
    }
}

/// `key` read in a canonical spelling only, so one row never answers to many keys: an integer as
/// `5` or `"5"` (never `"05"`, `"+5"`, `" 5"`); a UUID in its lowercase hyphenated form; a ULID in
/// its 26 characters, all lower case (as PHP's `HasUlids` and `LowerUlid` store it) or all upper
/// case (as Laravel Rust's `Ulid` prints it).
macro_rules! canonical_parser {
    ($name:ident, $key:ty, $uuid:literal, $ulid:literal) => {
        #[must_use]
        pub(crate) fn $name(key: &RefKey) -> Option<$key> {
            #[cfg(not(any(feature = $ulid, feature = $uuid)))]
            {
                key.as_int()
            }
            #[cfg(feature = $uuid)]
            {
                match key {
                    RefKey::String(id) => id.parse::<$key>().ok().filter(|uuid| uuid.to_string() == *id),
                    RefKey::Int(_) => None,
                }
            }
            #[cfg(feature = $ulid)]
            {
                match key {
                    RefKey::String(id) if *id == id.to_ascii_uppercase() || *id == id.to_ascii_lowercase() => id
                        .parse::<$key>()
                        .ok()
                        .filter(|ulid| ulid.to_string().eq_ignore_ascii_case(id)),
                    _ => None,
                }
            }
        }
    };
}

canonical_parser!(parse_owner_key, OwnerKey, "uuid-keys", "ulid-keys");
canonical_parser!(parse_id, WebhookId, "uuid-ids", "ulid-ids");

/// The next page of `size` rows of `$query` after the key `$after`, in key order: the PHP twin's
/// `chunkById` walk. The framework's `chunk_by_id` reads integer keys only; this pages on the key
/// itself, so UUID- and ULID-keyed tables walk the same way.
macro_rules! page_by_id {
    ($model:ty, $query:expr, $after:expr, $size:expr) => {{
        let after: Option<crate::ids::WebhookId> = $after;
        let query = $query;
        let query = match after {
            Some(last) => query.filter(<$model>::id.gt(last)),
            None => query,
        };
        match query.order_by(<$model>::id.asc()).limit($size).get().await {
            Ok(page) => crate::ids::advanced(
                <$model as laravel::model::Model>::META.table,
                after,
                page.iter().map(|row| row.id),
            )
            .map(|()| page),
            Err(error) => Err(error),
        }
    }};
}
pub(crate) use page_by_id;

/// Fails when a page holds a key at or before the walk's cursor `after`: the next page would repeat
/// this one forever. ULIDs bind lower case (PHP's `HasUlids`), so a table that mixes cases (rows
/// an older build wrote upper case) doesn't page in time order.
pub(crate) fn advanced(
    table: &str,
    after: Option<WebhookId>,
    mut page: impl Iterator<Item = WebhookId>,
) -> laravel::Result<()> {
    match after {
        Some(after) if page.any(|id| id <= after) => Err(laravel::Error::msg(format!(
            "Paging [{table}] stopped: the keys did not move past [{after}]. ULID keys must be stored lower case."
        ))),
        _ => Ok(()),
    }
}

/// An id that names no row: `0`, the nil UUID or the all-zero ULID. What a command looks up for
/// an id it can't parse (so the lookup answers "not found"), and an unsaved row's placeholder.
#[must_use]
pub(crate) fn unmatched_id() -> WebhookId {
    #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
    {
        0
    }
    #[cfg(feature = "uuid-ids")]
    {
        laravel::str::Uuid::nil()
    }
    #[cfg(feature = "ulid-ids")]
    {
        laravel::str::Ulid::from(0_u128).into()
    }
}

/// `id` as the PHP twin spells it in derived ids, cache and lock keys (`Keys::of`): the integer,
/// or the UUID / ULID in lower case (PHP's models mint lower-case ULIDs), so both runtimes derive
/// the same public id for a caller's own id and share one rate limit.
#[must_use]
pub(crate) fn text(id: WebhookId) -> String {
    id.to_string().to_ascii_lowercase()
}

/// An endpoint, delivery or attempt id given as text (a command argument, a signature's key id),
/// canonical spellings only: `"05"` names no row.
#[must_use]
pub fn parse_webhook_id(id: &str) -> Option<WebhookId> {
    parse_id(&RefKey::String(id.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
    #[test]
    fn integer_ids_are_canonical() {
        assert_eq!(parse_webhook_id("5"), Some(5));
        for bad in ["05", "+5", " 5", "-1", "", "01ARZ3NDEKTSV4RRFFQ69G5FAV"] {
            assert_eq!(parse_webhook_id(bad), None, "{bad}");
        }
        assert_eq!(primary_key_type(), "bigint");
    }

    #[cfg(feature = "uuid-ids")]
    #[test]
    fn uuid_ids_are_canonical() {
        let spelled = "0193b6a2-6f1e-7c3a-9d2b-4c5e6f708192";
        assert_eq!(
            parse_webhook_id(spelled).map(|id| id.to_string()).as_deref(),
            Some(spelled)
        );
        assert_eq!(parse_webhook_id(&spelled.to_uppercase()), None);
        assert_eq!(parse_webhook_id("5"), None);
        assert_eq!(primary_key_type(), "uuid");
    }

    #[cfg(feature = "ulid-ids")]
    #[test]
    fn ulid_ids_are_canonical() {
        let spelled = "01hzy3m5q8v2n4k6r9t0w1x2y3";
        let parsed = parse_webhook_id(spelled);
        assert_eq!(parsed.map(|id| id.to_string()).as_deref(), Some(spelled));
        assert_eq!(parse_webhook_id(&spelled.to_uppercase()), parsed);
        assert_eq!(parse_webhook_id("01HZY3M5Q8V2N4K6R9T0W1x2y3"), None);
        assert_eq!(primary_key_type(), "ulid");
    }

    #[cfg(not(any(feature = "ulid-keys", feature = "uuid-keys")))]
    #[test]
    fn integer_owner_keys_are_canonical() {
        assert_eq!(parse_owner_key(&RefKey::Int(5)), Some(5));
        assert_eq!(parse_owner_key(&RefKey::String("05".into())), None);
        assert_eq!(owner_key_type(), "bigint");
    }

    #[cfg(feature = "uuid-keys")]
    #[test]
    fn uuid_owner_keys_are_canonical() {
        let spelled = "0193b6a2-6f1e-7c3a-9d2b-4c5e6f708192";
        assert!(parse_owner_key(&RefKey::String(spelled.into())).is_some());
        assert_eq!(parse_owner_key(&RefKey::String(spelled.to_uppercase())), None);
        assert_eq!(parse_owner_key(&RefKey::Int(5)), None);
        assert_eq!(owner_key_type(), "uuid");
    }

    #[cfg(feature = "ulid-keys")]
    #[test]
    fn ulid_owner_keys_are_canonical() {
        let spelled = "01HZY3M5Q8V2N4K6R9T0W1X2Y3";
        let parsed = parse_owner_key(&RefKey::String(spelled.into()));
        assert!(parsed.is_some());
        assert_eq!(parse_owner_key(&RefKey::String(spelled.to_lowercase())), parsed);
        assert_eq!(parse_owner_key(&RefKey::Int(5)), None);
        assert_eq!(owner_key_type(), "ulid");
    }
}
