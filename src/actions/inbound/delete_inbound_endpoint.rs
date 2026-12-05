//! Soft-deletes an inbound endpoint.

use laravel::model::update;

use crate::error::WebhooksError;
use crate::models::InboundEndpoint;
use crate::support::clock;

/// Soft-deletes an inbound endpoint: its URL answers 404 from now on and its secrets are wiped
/// at once. The delivery log stays until retention removes it; `webhooks:prune` then removes the
/// endpoint row too. A delivery still waiting to be processed fails (`endpoint_deleted`).
#[derive(Debug, Clone, Copy, Default)]
pub struct DeleteInboundEndpoint;

impl DeleteInboundEndpoint {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// A database failure.
    pub async fn execute(&self, mut endpoint: InboundEndpoint) -> Result<(), WebhooksError> {
        let now = clock::now();
        update!(endpoint {
            secret: None::<String>,
            previous_secret: None::<String>,
            previous_secret_expires_at: None::<laravel::time::Timestamp>,
            deleted_at: Some(now),
        })
        .await?;
        Ok(())
    }
}
