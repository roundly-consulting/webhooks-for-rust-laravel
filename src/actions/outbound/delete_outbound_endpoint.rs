//! Soft-deletes an outbound endpoint.

use laravel::model::update;

use super::CancelPendingDeliveries;
use crate::error::WebhooksError;
use crate::models::OutboundEndpoint;
use crate::support::clock;

/// Soft-deletes an outbound endpoint: its URL, headers and secrets are wiped at once and its
/// waiting deliveries cancelled. The delivery log stays until retention removes it.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeleteOutboundEndpoint;

impl DeleteOutboundEndpoint {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// A database failure.
    pub async fn execute(&self, endpoint: OutboundEndpoint) -> Result<(), WebhooksError> {
        let id = endpoint.id;
        laravel::db::transaction(async move |_| {
            let mut endpoint = endpoint;
            update!(endpoint {
                secret: String::new(),
                previous_secret: None::<String>,
                previous_secret_expires_at: None::<laravel::time::Timestamp>,
                url: String::new(),
                headers: None::<serde_json::Value>,
                deleted_at: Some(clock::now()),
            })
            .await?;
            Ok(())
        })
        .await
        .map_err(WebhooksError::lift)?;
        CancelPendingDeliveries.execute(id).await?;
        Ok(())
    }
}
