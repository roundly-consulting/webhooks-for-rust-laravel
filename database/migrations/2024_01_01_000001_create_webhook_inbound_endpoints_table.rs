//! The inbound endpoints table, column for column the PHP twin's migration: one URL key a sender
//! posts to, with its scheme, secrets (encrypted) and limits.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("webhook_inbound_endpoints", |table| {
            table.id();
            table.nullable_morphs("owner");
            table.string("name").length(191).nullable();
            table.string("url_key").length(32);
            table.unique(["url_key"]).name("whin_ep_key_unique");
            table.string("signature_scheme").length(64).default("default");
            table.json("scheme_options").nullable();
            table.text("secret").nullable();
            table.text("previous_secret").nullable();
            table.date_time("previous_secret_expires_at").nullable();
            table.date_time("secret_rotated_at").nullable();
            table.string("handler").length(100).nullable();
            table.integer("rate_limit_per_minute").unsigned().nullable();
            table.integer("max_payload_bytes").unsigned().nullable();
            table.json("allowed_content_types").nullable();
            table.integer("tolerance_seconds").unsigned().nullable();
            table.boolean("enabled").default("1");
            table.date_time("disabled_at").nullable();
            table.string("disabled_reason").length(32).nullable();
            table.date_time("last_received_at").nullable();
            table.date_time("created_at").nullable();
            table.date_time("updated_at").nullable();
            table.date_time("deleted_at").nullable();
        })
        .await
}
