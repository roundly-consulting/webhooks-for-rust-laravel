//! Enables or disables an inbound endpoint.

use laravel::model::update;

use crate::enums::DisableReason;
use crate::error::WebhooksError;
use crate::models::InboundEndpoint;
use crate::support::clock;

/// Enables or disables an inbound endpoint. A disabled endpoint answers 404, exactly like an
/// unknown one.
#[derive(Debug, Clone, Copy, Default)]
pub struct SetInboundEndpointState;

impl SetInboundEndpointState {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// A database failure.
    pub async fn execute(
        &self,
        mut endpoint: InboundEndpoint,
        enabled: bool,
    ) -> Result<InboundEndpoint, WebhooksError> {
        if enabled {
            update!(endpoint {
                enabled: true,
                disabled_at: None::<laravel::time::Timestamp>,
                disabled_reason: None::<DisableReason>,
            })
            .await?;
        } else {
            update!(endpoint {
                enabled: false,
                disabled_at: Some(clock::now()),
                disabled_reason: Some(DisableReason::Manual),
            })
            .await?;
        }
        Ok(endpoint)
    }
}
