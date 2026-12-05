//! Counts a final failure against an endpoint.

use laravel::model::update;

use super::DisableOutboundEndpoint;
use crate::config::WebhooksConfig;
use crate::enums::DisableReason;
use crate::error::WebhooksError;
use crate::models::OutboundEndpoint;
use crate::support::clock;

/// Counts a delivery's final failure against its endpoint; past `WEBHOOKS_DISABLE_AFTER` in a
/// row the endpoint is disabled (`consecutive_failures`).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RecordEndpointFailure;

impl RecordEndpointFailure {
    pub(crate) async fn execute(&self, endpoint: &mut OutboundEndpoint) -> Result<(), WebhooksError> {
        let config = WebhooksConfig::current();
        update!(OutboundEndpoint::not_trashed().filter(OutboundEndpoint::id.eq(endpoint.id)) {
            last_failure_at: Some(clock::now()),
        })
        .await?;
        OutboundEndpoint::not_trashed()
            .filter(OutboundEndpoint::id.eq(endpoint.id))
            .increment(OutboundEndpoint::consecutive_failures, 1_i64)
            .await?;
        DisableOutboundEndpoint
            .execute(
                endpoint,
                DisableReason::ConsecutiveFailures,
                Some(config.disable_after.get()),
            )
            .await?;
        Ok(())
    }
}
