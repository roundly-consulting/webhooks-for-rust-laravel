//! Rotates an inbound endpoint's secret.

use laravel::model::update;
use laravel::time::Timestamp;

use crate::config::WebhooksConfig;
use crate::data::RotatedSecret;
use crate::enums::Direction;
use crate::error::WebhooksError;
use crate::events::{EndpointSecretRotated, fire};
use crate::models::InboundEndpoint;
use crate::schemes::schemes;
use crate::support::rotation::Rotation;

/// Rotates an inbound endpoint's secret: the old one keeps verifying until the grace ends
/// (default `WEBHOOKS_SECRET_GRACE`; a grace of now = no overlap). Pass a secret to import the
/// sender's new one instead of generating one.
#[derive(Debug, Clone, Copy, Default)]
pub struct RotateInboundSecret;

impl RotateInboundSecret {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// A grace in the past or longer than allowed, an unusable imported secret, or a database
    /// failure.
    pub async fn execute(
        &self,
        endpoint: &mut InboundEndpoint,
        grace: Option<Timestamp>,
        secret: Option<&str>,
    ) -> Result<RotatedSecret, WebhooksError> {
        let config = WebhooksConfig::current();
        let rotation = Rotation::plan(
            &config,
            grace,
            secret,
            schemes().secret_encoding(&endpoint.signature_scheme),
        )?;
        let id = endpoint.id;
        let planned = rotation.clone();
        // Under a row lock, so two concurrent rotations can't both keep a "previous".
        let rotated = laravel::db::transaction(async move |_| {
            let Some(mut locked) = InboundEndpoint::query()
                .filter(InboundEndpoint::id.eq(id))
                .lock_for_update()
                .first()
                .await?
            else {
                return Err(laravel::Error::from(WebhooksError::EndpointNotFound));
            };
            let current = locked.secret.as_deref().cloned();
            update!(locked {
                previous_secret: planned.previous(current.as_deref()),
                previous_secret_expires_at: planned.previous_expires_at(),
                secret: Some(planned.secret.clone()),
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
            direction: Direction::Inbound,
            grace_ends_at: rotation.grace_ends_at,
        })
        .await;
        Ok(RotatedSecret {
            secret: rotation.secret,
            grace_ends_at: rotation.grace_ends_at,
        })
    }
}
