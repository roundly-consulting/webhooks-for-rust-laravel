//! Enables or disables an outbound endpoint.

use laravel::model::update;

use super::DisableOutboundEndpoint;
use crate::enums::DisableReason;
use crate::error::WebhooksError;
use crate::models::OutboundEndpoint;

/// Enables an outbound endpoint (its failure count starts over) or disables it by hand
/// (`manual`; its waiting deliveries are cancelled).
#[derive(Debug, Clone, Copy, Default)]
pub struct SetOutboundEndpointState;

impl SetOutboundEndpointState {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// A database failure.
    pub async fn execute(
        &self,
        mut endpoint: OutboundEndpoint,
        enabled: bool,
    ) -> Result<OutboundEndpoint, WebhooksError> {
        if !enabled {
            DisableOutboundEndpoint
                .execute(&mut endpoint, DisableReason::Manual, None)
                .await?;
            return Ok(endpoint);
        }
        update!(endpoint {
            enabled: true,
            disabled_at: None::<laravel::time::Timestamp>,
            disabled_reason: None::<DisableReason>,
            consecutive_failures: 0_i64,
        })
        .await?;
        Ok(endpoint)
    }
}
