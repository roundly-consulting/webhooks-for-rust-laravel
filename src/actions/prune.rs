//! Retention.

use laravel::model::update;
use laravel::time::Timestamp;

use crate::config::WebhooksConfig;
use crate::data::{PruneOptions, PruneResult};
use crate::enums::{InboundStatus, OutboundStatus};
use crate::error::WebhooksError;
use crate::models::{InboundDelivery, InboundEndpoint, OutboundAttempt, OutboundDelivery, OutboundEndpoint};
use crate::support::clock;

const CHUNK: u64 = 500;

/// Retention: clears payloads, bodies and response excerpts of finished deliveries older than
/// `WEBHOOKS_RETENTION_DAYS`, expired previous secrets, and (with
/// `WEBHOOKS_DELIVERY_RETENTION_DAYS`) deletes old delivery rows and the deleted endpoints
/// nothing points at any more. A dry run only counts.
#[derive(Debug, Clone, Copy, Default)]
pub struct Prune;

/// Every id `query` matches, a page at a time, as the PHP twin's `chunkById` walks them.
macro_rules! ids {
    ($model:ty, $query:expr) => {{
        let mut ids: Vec<crate::ids::WebhookId> = Vec::new();
        let mut last: Option<crate::ids::WebhookId> = None;
        loop {
            let query = $query;
            let query = match last {
                Some(last) => query.filter(<$model>::id.gt(last)),
                None => query,
            };
            let page: Vec<crate::ids::WebhookId> =
                query.order_by(<$model>::id).limit(CHUNK).pluck(<$model>::id).await?;
            crate::ids::advanced(
                <$model as laravel::model::Model>::META.table,
                last,
                page.iter().copied(),
            )?;
            let Some(&tail) = page.last() else { break };
            last = Some(tail);
            ids.extend(page);
        }
        ids
    }};
}

/// Deletes the rows under `ids` for good (a dry run counts them).
macro_rules! delete {
    ($model:ty, $ids:expr, $dry:expr) => {{
        let ids: &[crate::ids::WebhookId] = $ids;
        if $dry {
            ids.len() as u64
        } else {
            let mut count = 0_u64;
            for page in ids.chunks(500) {
                count += <$model>::query()
                    .filter(<$model>::id.is_in(page.to_vec()))
                    .delete()
                    .await?;
            }
            count
        }
    }};
}

impl Prune {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// A database failure.
    #[allow(clippy::too_many_lines)] // one pass per table, in the PHP twin's order
    pub async fn execute(&self, options: PruneOptions) -> Result<PruneResult, WebhooksError> {
        let config = WebhooksConfig::current();
        let now = options.now.map_or_else(clock::now, clock::whole);
        let dry = options.dry_run;
        let cutoff = clock::plus(now, -config.retention_days.get() * 86_400);
        let finished = [
            OutboundStatus::Succeeded,
            OutboundStatus::Failed,
            OutboundStatus::Cancelled,
        ];

        // Only finished deliveries: a run still to come would otherwise get no payload.
        let ids = ids!(
            InboundDelivery,
            InboundDelivery::not_trashed()
                .filter(InboundDelivery::payload.is_not_null())
                .filter(InboundDelivery::received_at.lt(cutoff))
                .filter(InboundDelivery::status.is_in([InboundStatus::Processed, InboundStatus::Failed]))
        );
        let mut inbound_payloads = 0;
        if !dry {
            for page in ids.chunks(500) {
                // The status again: a replay that started since the ids were read keeps its payload.
                inbound_payloads += update!(InboundDelivery::query()
                    .filter(InboundDelivery::id.is_in(page.to_vec()))
                    .filter(InboundDelivery::status.is_in([InboundStatus::Processed, InboundStatus::Failed])) {
                    payload: None::<String>,
                    payload_pruned_at: Some(now),
                })
                .await?;
            }
        }
        let inbound_payloads = if dry { ids.len() as u64 } else { inbound_payloads };

        let ids = ids!(
            OutboundDelivery,
            OutboundDelivery::not_trashed()
                .filter(OutboundDelivery::body.is_not_null())
                .filter(OutboundDelivery::created_at.lt(cutoff))
                .filter(OutboundDelivery::status.is_in(finished))
        );
        let mut outbound_bodies = 0;
        if !dry {
            for page in ids.chunks(500) {
                outbound_bodies +=
                    // The status again: a redelivery that started since the ids were read keeps
                    // its body.
                    update!(OutboundDelivery::query()
                        .filter(OutboundDelivery::id.is_in(page.to_vec()))
                        .filter(OutboundDelivery::status.is_in(finished)) {
                        body: None::<String>,
                        payload_pruned_at: Some(now),
                    })
                    .await?;
            }
        }
        let outbound_bodies = if dry { ids.len() as u64 } else { outbound_bodies };

        let ids = ids!(
            OutboundAttempt,
            OutboundAttempt::query()
                .filter(OutboundAttempt::deleted_at.is_null())
                .filter(OutboundAttempt::response_body.is_not_null())
                .filter(OutboundAttempt::started_at.lt(cutoff))
        );
        let mut attempt_bodies = 0;
        if !dry {
            for page in ids.chunks(500) {
                attempt_bodies += update!(OutboundAttempt::query().filter(OutboundAttempt::id.is_in(page.to_vec())) {
                    response_body: None::<String>,
                })
                .await?;
            }
        }
        let attempt_bodies = if dry { ids.len() as u64 } else { attempt_bodies };

        let inbound_secrets = ids!(
            InboundEndpoint,
            InboundEndpoint::query()
                .filter(InboundEndpoint::previous_secret.is_not_null())
                .filter(InboundEndpoint::previous_secret_expires_at.le(now))
        );
        let outbound_secrets = ids!(
            OutboundEndpoint,
            OutboundEndpoint::query()
                .filter(OutboundEndpoint::previous_secret.is_not_null())
                .filter(OutboundEndpoint::previous_secret_expires_at.le(now))
        );
        let mut expired_secrets = (inbound_secrets.len() + outbound_secrets.len()) as u64;
        if !dry {
            expired_secrets = 0;
            for page in inbound_secrets.chunks(500) {
                expired_secrets += update!(InboundEndpoint::query().filter(InboundEndpoint::id.is_in(page.to_vec())) {
                    previous_secret: None::<String>,
                    previous_secret_expires_at: None::<Timestamp>,
                })
                .await?;
            }
            for page in outbound_secrets.chunks(500) {
                expired_secrets +=
                    update!(OutboundEndpoint::query().filter(OutboundEndpoint::id.is_in(page.to_vec())) {
                        previous_secret: None::<String>,
                        previous_secret_expires_at: None::<Timestamp>,
                    })
                    .await?;
            }
        }

        let (mut inbound_deliveries, mut outbound_deliveries, mut attempts, mut endpoints) = (0, 0, 0, 0);
        if let Some(keep_days) = config.delivery_retention() {
            let old = clock::plus(now, -keep_days * 86_400);
            let outbound = ids!(
                OutboundDelivery,
                OutboundDelivery::query()
                    .filter(OutboundDelivery::created_at.lt(old))
                    .filter(OutboundDelivery::status.is_in(finished))
            );
            for page in outbound.chunks(500) {
                let attempts_of = OutboundAttempt::query().filter(OutboundAttempt::delivery_id.is_in(page.to_vec()));
                attempts += if dry {
                    attempts_of.count().await?
                } else {
                    attempts_of.delete().await?
                };
            }
            outbound_deliveries = delete!(OutboundDelivery, &outbound, dry);
            let inbound = ids!(
                InboundDelivery,
                InboundDelivery::query().filter(InboundDelivery::received_at.lt(old))
            );
            inbound_deliveries = delete!(InboundDelivery, &inbound, dry);

            // Deleted endpoints go once nothing in the log points at them any more.
            let mut orphans: Vec<crate::ids::WebhookId> = Vec::new();
            for id in ids!(
                InboundEndpoint,
                InboundEndpoint::query()
                    .filter(InboundEndpoint::deleted_at.is_not_null())
                    .filter(InboundEndpoint::deleted_at.lt(old))
            ) {
                // As the PHP twin: a dry run removes no delivery, so every one still holds.
                if !InboundDelivery::query()
                    .filter(InboundDelivery::endpoint_id.eq(id))
                    .exists()
                    .await?
                {
                    orphans.push(id);
                }
            }
            endpoints += delete!(InboundEndpoint, &orphans, dry);
            let mut orphans: Vec<crate::ids::WebhookId> = Vec::new();
            for id in ids!(
                OutboundEndpoint,
                OutboundEndpoint::query()
                    .filter(OutboundEndpoint::deleted_at.is_not_null())
                    .filter(OutboundEndpoint::deleted_at.lt(old))
            ) {
                // As the PHP twin: a dry run removes no delivery, so every one still holds.
                if !OutboundDelivery::query()
                    .filter(OutboundDelivery::endpoint_id.eq(id))
                    .exists()
                    .await?
                {
                    orphans.push(id);
                }
            }
            endpoints += delete!(OutboundEndpoint, &orphans, dry);
        }

        Ok(PruneResult {
            inbound_payloads,
            outbound_bodies,
            attempt_bodies,
            inbound_deliveries,
            outbound_deliveries,
            attempts,
            expired_secrets,
            dry_run: dry,
            endpoints,
        })
    }
}
