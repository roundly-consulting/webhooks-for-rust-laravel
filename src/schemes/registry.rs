//! The process-wide scheme registry (PHP's `Webhooks::schemes()`).

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use regex::Regex;

use super::{DefaultScheme, Rfc9421Scheme, SignatureScheme};
use crate::enums::SecretEncoding;
use crate::error::WebhooksError;

type Factory = Arc<dyn Fn() -> Arc<dyn SignatureScheme> + Send + Sync>;

static EXTENSIONS: LazyLock<RwLock<BTreeMap<String, Factory>>> = LazyLock::new(RwLock::default);
static NAME: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_.-]{0,63}$").ok());

const BUILT_IN: [&str; 2] = ["default", "rfc9421"];

/// The signature schemes by name: the built-in `default` and `rfc9421`, plus any added with
/// [`Schemes::extend`]. One registry per process: register in a provider's `boot` and the scheme
/// holds for every request and job. [`Schemes::forget`] removes one (tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct Schemes;

/// The scheme registry.
#[must_use]
pub fn schemes() -> Schemes {
    Schemes
}

impl Schemes {
    /// Adds (or replaces) the scheme `name`.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::UnknownScheme`] for a name outside `[a-z0-9][a-z0-9_.-]{0,63}`.
    pub fn extend(&self, name: &str, scheme: impl SignatureScheme) -> Result<(), WebhooksError> {
        let scheme: Arc<dyn SignatureScheme> = Arc::new(scheme);
        self.extend_with(name, move || Arc::clone(&scheme))
    }

    /// Adds (or replaces) the scheme `name`, built per use by `factory`.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::UnknownScheme`] for a name outside `[a-z0-9][a-z0-9_.-]{0,63}`.
    pub fn extend_with(
        &self,
        name: &str,
        factory: impl Fn() -> Arc<dyn SignatureScheme> + Send + Sync + 'static,
    ) -> Result<(), WebhooksError> {
        if !NAME.as_ref().is_some_and(|pattern| pattern.is_match(name)) {
            return Err(WebhooksError::UnknownScheme { name: name.to_owned() });
        }
        EXTENSIONS
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.to_owned(), Arc::new(factory));
        Ok(())
    }

    /// Drops a scheme added with [`Schemes::extend`]. A built-in one stays.
    pub fn forget(&self, name: &str) {
        EXTENSIONS.write().unwrap_or_else(PoisonError::into_inner).remove(name);
    }

    /// Every scheme name, sorted.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = BUILT_IN.iter().map(|name| (*name).to_owned()).collect();
        for name in EXTENSIONS.read().unwrap_or_else(PoisonError::into_inner).keys() {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        names.sort();
        names
    }

    /// Whether `name` is registered.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        BUILT_IN.contains(&name)
            || EXTENSIONS
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(name)
    }

    /// The scheme `name`.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::UnknownScheme`].
    pub fn resolve(&self, name: &str) -> Result<Arc<dyn SignatureScheme>, WebhooksError> {
        let extension = EXTENSIONS
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .cloned();
        if let Some(factory) = extension {
            return Ok(factory());
        }
        match name {
            "default" => Ok(Arc::new(DefaultScheme)),
            "rfc9421" => Ok(Arc::new(Rfc9421Scheme)),
            _ => Err(WebhooksError::UnknownScheme { name: name.to_owned() }),
        }
    }

    /// How the scheme reads an imported secret, as far as the package knows.
    #[must_use]
    pub fn secret_encoding(&self, name: &str) -> SecretEncoding {
        self.resolve(name)
            .map_or(SecretEncoding::Raw, |scheme| scheme.secret_encoding())
    }

    /// The scheme an outbound endpoint may use: registered, and able to sign.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::UnknownScheme`], or [`WebhooksError::SchemeCannotSign`].
    pub(crate) fn signing(self, name: &str) -> Result<String, WebhooksError> {
        let scheme = self.resolve(name)?;
        if !scheme.can_sign() && !scheme.signs_with_sentinel_key() {
            return Err(WebhooksError::SchemeCannotSign { name: name.to_owned() });
        }
        Ok(name.to_owned())
    }
}
