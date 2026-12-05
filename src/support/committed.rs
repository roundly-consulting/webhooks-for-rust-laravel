//! Writes whose after-commit work may fail: a host listener on a package model.

use std::sync::{Arc, Mutex, PoisonError};

use laravel::db::{self, AfterCommitError};

use crate::error::WebhooksError;

/// Runs `work` in a transaction and returns its value.
///
/// When the commit succeeded but held after-commit work failed (a host listener on a package
/// model, say), the write is stored: the failure is reported and the committed value returned,
/// so a caller never retries a write that already happened.
pub(crate) async fn transaction<T, F>(work: F) -> Result<T, WebhooksError>
where
    T: Clone + Send + 'static,
    F: AsyncFnOnce() -> Result<T, WebhooksError>,
{
    let slot: Arc<Mutex<Option<T>>> = Arc::default();
    let kept = Arc::clone(&slot);
    let result = db::transaction(async move |_tx| {
        let value = work().await.map_err(laravel::Error::from)?;
        *kept.lock().unwrap_or_else(PoisonError::into_inner) = Some(value.clone());
        Ok(value)
    })
    .await;
    match result {
        Ok(value) => Ok(value),
        Err(error) if error.is::<AfterCommitError>() => {
            match slot.lock().unwrap_or_else(PoisonError::into_inner).take() {
                Some(value) => {
                    laravel::report(error);
                    Ok(value)
                }
                None => Err(WebhooksError::lift(error)),
            }
        }
        Err(error) => Err(WebhooksError::lift(error)),
    }
}
