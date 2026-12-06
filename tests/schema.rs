//! The tables match the PHP twin's SQLite schema.

// The PHP golden is the integer-keyed contract (PHP skips it on other key types).
#![cfg(not(any(
    feature = "ulid-keys",
    feature = "uuid-keys",
    feature = "ulid-ids",
    feature = "uuid-ids"
)))]

mod common;

use laravel::testing::prelude::*;

#[laravel::test(app = common::create)]
async fn the_schema_matches_the_php_twin(app: Application) -> laravel::Result<()> {
    let _ = &app;
    // The golden is the PHP twin's SQLite schema; the PostgreSQL leg checks behaviour only.
    if laravel::db::default_connection()?.driver() != laravel::db::Driver::Sqlite {
        return Ok(());
    }
    testing_for_rust_laravel::schema::assert_matches_golden(
        common::DIR,
        "contract/schema.sqlite.json",
        &[
            "webhook_inbound_endpoints",
            "webhook_inbound_deliveries",
            "webhook_outbound_endpoints",
            "webhook_outbound_deliveries",
            "webhook_outbound_attempts",
        ],
    )
    .await
}
