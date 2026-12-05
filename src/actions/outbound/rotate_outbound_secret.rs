//! Rotates an outbound endpoint's secret.

use laravel::model::update;
use laravel::time::Timestamp;

use crate::config::WebhooksConfig;
use crate::data::RotatedSecret;
use crate::enums::Direction;
use crate::error::WebhooksError;
use crate::events::{EndpointSecretRotated, fire};
use crate::models::OutboundEndpoint;
use crate::schemes::schemes;
use crate::support::rotation::Rotation;

/// Rotates an outbound endpoint's secret: until the grace ends, every message is signed with
/// both secrets, so the receiver can switch at its own pace.
#[derive(Debug, Clone, Copy, Default)]
pub struct RotateOutboundSecret;

impl RotateOutboundSecret {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// A grace in the past or longer than allowed, or a database failure.
    pub async fn execute(
        &self,
        endpoint: &mut OutboundEndpoint,
        grace: Option<Timestamp>,
    ) -> Result<RotatedSecret, WebhooksError> {
        let config = WebhooksConfig::current();
        let rotation = Rotation::plan(
            &config,
            grace,
            None,
            schemes().secret_encoding(&endpoint.signature_scheme),
        )?;
        let id = endpoint.id;
        let planned = rotation.clone();
        let rotated = laravel::db::transaction(async move |_| {
            let Some(mut locked) = OutboundEndpoint::query()
                .filter(OutboundEndpoint::id.eq(id))
                .lock_for_update()
                .first()
                .await?
            else {
                return Err(laravel::Error::from(WebhooksError::EndpointNotFound));
            };
            let current = locked.secret.as_str().to_owned();
            update!(locked {
                previous_secret: planned.previous(Some(&current)),
                previous_secret_expires_at: planned.previous_expires_at(),
                secret: planned.secret.clone(),
                secret_rotated_at: Some(planned.now),
            })
            .await?;
            Ok(locked)
        })
        .await
        .map_err(WebhooksError::lift)?;
        *endpoint = rotated;
        fire(EndpointSecretRotated {
            endpoint_id: endpoint.id,
            direction: Direction::Outbound,
            grace_ends_at: rotation.grace_ends_at,
        })
        .await;
        Ok(RotatedSecret {
            secret: rotation.secret,
            grace_ends_at: rotation.grace_ends_at,
        })
    }
}
