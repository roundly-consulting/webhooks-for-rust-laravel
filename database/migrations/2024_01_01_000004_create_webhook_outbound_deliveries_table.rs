//! The outbound deliveries table, column for column the PHP twin's migration: one message to one
//! endpoint, its stored body and its retry state.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("webhook_outbound_deliveries", |table| {
            // `WEBHOOKS_PRIMARY_KEY_TYPE`: the `uuid-ids` / `ulid-ids` feature picks the package's keys.
            #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
            table.id();
            #[cfg(feature = "uuid-ids")]
            table.uuid("id").primary();
            #[cfg(feature = "ulid-ids")]
            table.ulid("id").primary();
            table.char("public_id").length(26);
            table.unique(["public_id"]).name("whout_dl_public_unique");
            #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
            table.foreign_id("endpoint_id");
            #[cfg(feature = "uuid-ids")]
            table.uuid("endpoint_id");
            #[cfg(feature = "ulid-ids")]
            table.ulid("endpoint_id");
            table.string("event_type").length(191);
            table.long_text("body").nullable();
            table.integer("body_bytes").unsigned();
            table.char("body_digest").length(64);
            table.date_time("payload_pruned_at").nullable();
            table.string("status").length(16);
            table.small_integer("attempts").unsigned().default("0");
            table.small_integer("series").unsigned().default("1");
            table.small_integer("max_attempts").unsigned();
            table.date_time("next_attempt_at").nullable();
            table.date_time("claimed_until").nullable();
            table.char("dispatch_token").length(26).nullable();
            table.date_time("dispatched_at").nullable();
            table.date_time("redispatch_at").nullable();
            table.date_time("last_attempt_at").nullable();
            table.date_time("succeeded_at").nullable();
            table.date_time("failed_at").nullable();
            table.small_integer("last_response_status").unsigned().nullable();
            table.integer("last_duration_ms").unsigned().nullable();
            table.string("last_error_code").length(32).nullable();
            table.string("last_error_message").length(1000).nullable();
            table.date_time("created_at").nullable();
            table.date_time("updated_at").nullable();
            table.date_time("deleted_at").nullable();
            table.index(["status", "next_attempt_at"]).name("whout_dl_due_idx");
            table.index(["status", "redispatch_at"]).name("whout_dl_redispatch_idx");
            table.index(["endpoint_id", "created_at"]).name("whout_dl_endpoint_idx");
            table
                .foreign(["endpoint_id"])
                .references("webhook_outbound_endpoints", ["id"])
                .name("whout_dl_endpoint_fk")
                .restrict_on_delete();
        })
        .await
}
