//! The inbound deliveries table, column for column the PHP twin's migration: one verified
//! request, its (sanitized, optionally encrypted) payload and its processing runs.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("webhook_inbound_deliveries", |table| {
            // `WEBHOOKS_PRIMARY_KEY_TYPE`: the `uuid-ids` / `ulid-ids` feature picks the package's keys.
            #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
            table.id();
            #[cfg(feature = "uuid-ids")]
            table.uuid("id").primary();
            #[cfg(feature = "ulid-ids")]
            table.ulid("id").primary();
            table.char("public_id").length(26);
            table.unique(["public_id"]).name("whin_dl_public_unique");
            #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
            table.foreign_id("endpoint_id");
            #[cfg(feature = "uuid-ids")]
            table.uuid("endpoint_id");
            #[cfg(feature = "ulid-ids")]
            table.ulid("endpoint_id");
            table.string("idempotency_key");
            table.string("external_id").nullable();
            table.string("event_type").length(191).nullable();
            table.string("status").length(16);
            table.json("headers").nullable();
            table.long_text("payload").nullable();
            table.integer("payload_bytes").unsigned();
            table.char("payload_digest").length(64);
            table.date_time("payload_pruned_at").nullable();
            table.string("signature_slot").length(16).nullable();
            table.date_time("received_at");
            table.date_time("queued_at").nullable();
            table.date_time("processing_started_at").nullable();
            table.date_time("processed_at").nullable();
            table.date_time("failed_at").nullable();
            table.small_integer("runs").unsigned().default("1");
            table.small_integer("attempts").unsigned().default("0");
            table.integer("duration_ms").unsigned().nullable();
            table.string("last_error_code").length(32).nullable();
            table.string("last_error_message").length(1000).nullable();
            table.date_time("created_at").nullable();
            table.date_time("updated_at").nullable();
            table.date_time("deleted_at").nullable();
            table.unique(["endpoint_id", "idempotency_key"]).name("whin_dl_key_unique");
            table.index(["status", "received_at"]).name("whin_dl_status_idx");
            table.index(["endpoint_id", "received_at"]).name("whin_dl_endpoint_idx");
            table.index(["endpoint_id", "payload_digest"]).name("whin_dl_digest_idx");
            table
                .foreign(["endpoint_id"])
                .references("webhook_inbound_endpoints", ["id"])
                .name("whin_dl_endpoint_fk")
                .restrict_on_delete();
        })
        .await
}
