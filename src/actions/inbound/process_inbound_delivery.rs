//! One run of an inbound delivery, on the queue.

use laravel::model::update;

use crate::enums::InboundStatus;
use crate::error::WebhooksError;
use crate::events::{WebhookProcessingFailed, WebhookReceived, fire};
use crate::handlers::{InboundWebhook, handlers};
use crate::models::{InboundDelivery, InboundEndpoint};
use crate::support::clock;

/// One run of an inbound delivery: fire `WebhookReceived`, then the endpoint's handler (none
/// bound: the event only). A failing handler leaves the job to retry; [`Self::fail`] records the
/// last failure.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ProcessInboundDelivery;

impl ProcessInboundDelivery {
    pub(crate) async fn execute(
        &self,
        delivery_id: crate::ids::WebhookId,
        run: i64,
        is_replay: bool,
        attempt: i64,
    ) -> laravel::Result<()> {
        let Some(mut delivery) = InboundDelivery::not_trashed()
            .filter(InboundDelivery::id.eq(delivery_id))
            .first()
            .await?
        else {
            return Ok(());
        };
        let endpoint = InboundEndpoint::query()
            .filter(InboundEndpoint::id.eq(delivery.endpoint_id))
            .first()
            .await?;
        // Deleted before its delivery ran: fail it, never leave it `queued` forever.
        let Some(endpoint) = endpoint.filter(|endpoint| !endpoint.trashed()) else {
            Self::fail(delivery_id, None, "endpoint_deleted", None).await?;
            return Ok(());
        };
        // Cleared by retention: the handler would run on nothing.
        let payload = delivery.decoded_payload();
        let Some(payload) = payload.filter(|_| delivery.payload_pruned_at.is_none()) else {
            Self::fail(delivery_id, None, "payload_pruned", None).await?;
            return Ok(());
        };
        let started = laravel::now().timestamp();
        let attempts = delivery.attempts + 1;
        update!(delivery {
            status: InboundStatus::Processing,
            processing_started_at: Some(clock::whole(started)),
            attempts: attempts,
        })
        .await?;
        let webhook = InboundWebhook {
            delivery_id: delivery.public_id.clone(),
            endpoint: endpoint.clone(),
            event_type: delivery.event_type.clone(),
            payload,
            headers: delivery.stored_headers(),
            received_at: delivery.received_at,
            is_replay,
            run,
            attempt,
        };
        laravel::event::dispatch(WebhookReceived {
            webhook: webhook.clone(),
        })
        .await?;
        if let Some(alias) = &endpoint.handler {
            handlers().resolve(alias)?.handle(&webhook).await?;
        }
        let elapsed = laravel::now().timestamp().as_millisecond() - started.as_millisecond();
        update!(delivery {
            status: InboundStatus::Processed,
            processed_at: Some(clock::now()),
            failed_at: None::<laravel::time::Timestamp>,
            last_error_code: None::<String>,
            last_error_message: None::<String>,
            duration_ms: Some(elapsed.max(0)),
        })
        .await?;
        Ok(())
    }

    /// The handler failed on its last try (`handler_failed`), or the endpoint is gone
    /// (`endpoint_deleted`): a safe error and `WebhookProcessingFailed`. Only the error's type
    /// name is stored, never its message (it may quote the payload).
    pub(crate) async fn fail(
        delivery_id: crate::ids::WebhookId,
        error: Option<&laravel::Error>,
        code: &str,
        run: Option<i64>,
    ) -> Result<(), WebhooksError> {
        // Only the current run, never a processed one, and once (the job's `failed` hook may
        // follow a failure the job recorded itself).
        let mut query = InboundDelivery::not_trashed()
            .filter(InboundDelivery::id.eq(delivery_id))
            .filter(InboundDelivery::status.ne(InboundStatus::Processed))
            .filter(InboundDelivery::status.ne(InboundStatus::Failed));
        if let Some(run) = run {
            query = query.filter(InboundDelivery::runs.eq(run));
        }
        let failed = laravel::model::update!(query {
            status: InboundStatus::Failed,
            failed_at: Some(clock::now()),
            last_error_code: Some(code.to_owned()),
            last_error_message: error.map(summary),
        })
        .await?;
        if failed != 1 {
            return Ok(());
        }
        if let Some(delivery) = InboundDelivery::query()
            .filter(InboundDelivery::id.eq(delivery_id))
            .first()
            .await?
        {
            fire(WebhookProcessingFailed {
                delivery,
                error_code: code.to_owned(),
            })
            .await;
        }
        Ok(())
    }
}

/// An error's short type name (PHP stores the exception's class basename).
pub(crate) fn summary(error: &laravel::Error) -> String {
    let name = error
        .downcast_ref::<WebhooksError>()
        .map_or_else(|| error.type_name(), |_| std::any::type_name::<WebhooksError>());
    let name = name.split('<').next().unwrap_or(name);
    name.rsplit("::").next().unwrap_or(name).to_owned()
}
