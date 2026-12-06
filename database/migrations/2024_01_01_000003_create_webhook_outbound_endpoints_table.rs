//! The outbound endpoints table, column for column the PHP twin's migration: a subscriber URL
//! (encrypted), its scheme, secrets, event subscriptions and failure counters.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("webhook_outbound_endpoints", |table| {
            // `WEBHOOKS_PRIMARY_KEY_TYPE`: the `uuid-ids` / `ulid-ids` feature picks the package's keys.
            #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
            table.id();
            #[cfg(feature = "uuid-ids")]
            table.uuid("id").primary();
            #[cfg(feature = "ulid-ids")]
            table.ulid("id").primary();
            // `WEBHOOKS_KEY_TYPE`: the `uuid-keys` / `ulid-keys` feature picks the owner columns.
            #[cfg(not(any(feature = "ulid-keys", feature = "uuid-keys")))]
            table.nullable_morphs("owner");
            #[cfg(feature = "uuid-keys")]
            table.nullable_uuid_morphs("owner");
            #[cfg(feature = "ulid-keys")]
            table.nullable_ulid_morphs("owner");
            table.string("name").length(191).nullable();
            table.string("description").length(1000).nullable();
            table.text("url");
            table.string("url_host").length(253);
            table.string("signature_scheme").length(64).default("default");
            table.json("scheme_options").nullable();
            table.text("secret");
            table.text("previous_secret").nullable();
            table.date_time("previous_secret_expires_at").nullable();
            table.date_time("secret_rotated_at").nullable();
            table.json("event_types");
            table.text("headers").nullable();
            table.integer("rate_limit_per_minute").unsigned().nullable();
            table.boolean("enabled").default("1");
            table.date_time("disabled_at").nullable();
            table.string("disabled_reason").length(32).nullable();
            table.integer("consecutive_failures").unsigned().default("0");
            table.date_time("last_success_at").nullable();
            table.date_time("last_failure_at").nullable();
            table.date_time("created_at").nullable();
            table.date_time("updated_at").nullable();
            table.date_time("deleted_at").nullable();
            table.index(["enabled"]).name("whout_ep_enabled_idx");
        })
        .await
}
