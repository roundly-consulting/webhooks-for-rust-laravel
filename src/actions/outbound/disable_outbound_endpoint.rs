//! Disables an outbound endpoint, once.

use laravel::model::update;

use super::CancelPendingDeliveries;
use crate::enums::DisableReason;
use crate::error::WebhooksError;
use crate::events::{EndpointDisabled, fire};
use crate::models::OutboundEndpoint;
use crate::support::clock;

/// Disables an outbound endpoint (a conditional update, so it happens and is announced once),
/// cancels its waiting deliveries and fires `EndpointDisabled`. With `min_failures`, only when
/// the endpoint has failed at least that many times in a row.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DisableOutboundEndpoint;

impl DisableOutboundEndpoint {
    pub(crate) async fn execute(
        &self,
        endpoint: &mut OutboundEndpoint,
        reason: DisableReason,
        min_failures: Option<i64>,
    ) -> Result<bool, WebhooksError> {
        let mut query = OutboundEndpoint::not_trashed()
            .filter(OutboundEndpoint::id.eq(endpoint.id))
            .filter(OutboundEndpoint::disabled_at.is_null());
        if let Some(min_failures) = min_failures {
            query = query.filter(OutboundEndpoint::consecutive_failures.ge(min_failures));
        }
        let affected = update!(query {
            enabled: false,
            disabled_at: Some(clock::now()),
            disabled_reason: Some(reason),
        })
        .await?;
        if let Some(fresh) = OutboundEndpoint::query()
            .filter(OutboundEndpoint::id.eq(endpoint.id))
            .first()
            .await?
        {
            *endpoint = fresh;
        }
        if affected != 1 {
            return Ok(false);
        }
        CancelPendingDeliveries.execute(endpoint.id).await?;
        fire(EndpointDisabled {
            endpoint: endpoint.clone(),
            reason,
        })
        .await;
        Ok(true)
    }
}
