//! The outbound attempts table, column for column the PHP twin's migration: one request of a
//! delivery, with its (capped) answer.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("webhook_outbound_attempts", |table| {
            // `WEBHOOKS_PRIMARY_KEY_TYPE`: the `uuid-ids` / `ulid-ids` feature picks the package's keys.
            #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
            table.id();
            #[cfg(feature = "uuid-ids")]
            table.uuid("id").primary();
            #[cfg(feature = "ulid-ids")]
            table.ulid("id").primary();
            #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
            table.foreign_id("delivery_id");
            #[cfg(feature = "uuid-ids")]
            table.uuid("delivery_id");
            #[cfg(feature = "ulid-ids")]
            table.ulid("delivery_id");
            table.small_integer("series").unsigned();
            table.small_integer("number").unsigned();
            table.boolean("manual").default("0");
            table.date_time("started_at");
            table.integer("duration_ms").unsigned().nullable();
            table.small_integer("response_status").unsigned().nullable();
            table.text("response_body").nullable();
            table.boolean("response_truncated").default("0");
            table.integer("retry_after_seconds").unsigned().nullable();
            table.string("remote_address").length(45).nullable();
            table.string("error_code").length(32).nullable();
            table.string("error_message").length(1000).nullable();
            table.date_time("next_attempt_at").nullable();
            table.date_time("created_at").nullable();
            table.date_time("updated_at").nullable();
            table.date_time("deleted_at").nullable();
            table.unique(["delivery_id", "series", "number"]).name("whout_at_number_unique");
            table
                .foreign(["delivery_id"])
                .references("webhook_outbound_deliveries", ["id"])
                .name("whout_at_delivery_fk")
                .restrict_on_delete();
        })
        .await
}
