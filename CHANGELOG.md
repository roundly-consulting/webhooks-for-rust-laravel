# Changelog

All notable changes to `webhooks-for-rust-laravel` are documented in this file. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## 0.2.0 - 2026-12-17

### Changed

- Builds on Laravel Rust 0.4 (`laravel-rust = "0.4"`), with the roundly crates at 0.2 and the
  `ulid` crate 3 (for the upper-case wire ids, unchanged).
- **Breaking:** `OwnerKey` (`ulid-keys`) and `WebhookId` (`ulid-ids`) are `laravel::str::Ulid`, not
  the toolkit's removed `LowerUlid`; they still bind and store lower case, and mixed-case spellings
  still name no row.

## 0.1.0 - 2026-12-16

### Added

- The Laravel Rust twin of `webhooks-for-laravel` 1.0.1: the same tables, payloads, signatures,
  inbound verdicts and problem bodies, proven against the PHP twin's golden fixtures.
- Inbound: per-endpoint URLs verified with Standard Webhooks HMAC or RFC 9421 message signatures,
  timestamp tolerance, deduplication, payload limits, content types, rate limits, stored and
  handed to a registered handler on the queue with backoff; replay.
- Outbound: signed deliveries through the SSRF guard on every attempt and redirect, per-endpoint
  rate limits, retries with the PHP twin's backoff, auto-disable after consecutive failures,
  redelivery, broadcasts and `BroadcastsAsWebhook` events.
- Secret rotation with a grace period, retention pruning, `webhooks:*` commands (`retry`,
  `prune`, `doctor`, `make-scheme`, …), host-model trait `HasWebhooks`, resources without class
  names, `WebhooksFake` and `SignedWebhookRequest` for tests.
- UUID and ULID keys, as in PHP: endpoint owners with the `uuid-keys` / `ulid-keys` feature
  (`WEBHOOKS_KEY_TYPE`), the package's own keys with `uuid-ids` / `ulid-ids`
  (`WEBHOOKS_PRIMARY_KEY_TYPE`). `OwnerKey`, `WebhookId`, `owner_key_type()`, `primary_key_type()`
  and `parse_webhook_id()` name the build's types; the key settings take PHP's spellings.

### Changed

- Builds on Laravel Rust 0.3 (`laravel-rust = "0.3"`); migrations take 0.3's `Transaction`, and an
  undecryptable stored value is recognised by 0.3's `DatabaseError::ColumnDecode`. A host that mounts
  the inbound route inside the `web` group now gets 0.3's CSRF `403` instead of `419`.
- With `ulid-keys` / `ulid-ids`, `OwnerKey` / `WebhookId` are the toolkit's `LowerUlid`: owner keys,
  the package's own keys and the foreign keys between its tables are bound, stored and printed lower
  case, as PHP's `HasUlids` writes them, so the sweep, bulk redelivery and prune page through the
  rows PHP wrote. Ids still read in either case. A ULID-keyed `HasWebhooks` model uses `LowerUlid`.

### Fixed

- The retry sweep, lost-attempt recovery, inbound requeue, bulk redelivery and prune page on the
  key itself instead of the framework's integer-only `chunk_by_id`, so string-keyed tables walk too.
- Inbound: a wildcard content type (`application/*+json`) is matched in linear time; a huge
  `Content-Type` header could pin a worker before the signature check.
- Inbound: malformed numbers (`[1-2]`, `[0123]`) are refused as invalid JSON instead of being
  stored as strings.
- Outbound: a stored body that no longer decrypts (or was pruned after the claim) is never sent as
  a signed empty body; the attempt is recorded `unexpected`.
- Outbound: an endpoint whose encrypted columns no longer decrypt records an `unexpected` attempt
  instead of looping through the sweep forever.
- Outbound: an attempt and the delivery's next state are written in one transaction, so a failed
  write can no longer leave a row `sending` with no claim that nothing recovers.
- Outbound: a host listener failing after a send committed is reported and the stored delivery
  returned, so a caller retrying without an id never queues a second delivery.
- Retention re-checks the status when it clears a body or payload, so a redelivery or replay that
  started meanwhile keeps it.
- Inbound: a padded or blank `id_header` scheme option is read as the scheme reads it, so a resent
  RFC 9421 request whose delivery is stored answers 200 duplicate, not 401 `replayed`.
- Inbound jobs: `WEBHOOKS_INBOUND_HANDLER_TRIES` bounds every try (releases count, as in PHP), an
  error around the handler on the last try fails the delivery, and a `failed` hook records
  `handler_failed` when the worker fails the job itself. New `MaxAttemptsExceeded` error.
- `webhooks:rotate-secret --grace` past `i64` saturates and is refused as too long, as in PHP,
  instead of rotating with the default grace.
- The default scheme answers `stale_timestamp` for a timestamp past year 9999, as PHP does, not
  `invalid_timestamp`.
- The mounted inbound route lifts the framework's 2 MB body limit, so an endpoint limit raised
  past it is honoured and a larger body gets the pipeline's problem answer. The `mount` example
  uses `routing.routes` (the `web` group's CSRF check refuses every sender) and names
  `WEBHOOKS_INBOUND_URL`.
- `WEBHOOKS_DELIVERY_RETENTION_DAYS=forever` keeps delivery rows forever (PHP's `null`); a blank
  environment value reads as unset, so it can't say it.
- `webhooks:install` prints `laravel migrate`, not the PHP twin's `php artisan migrate`.
- A broadcast skips (and reports) an endpoint whose encrypted columns no longer decrypt instead of failing for every endpoint.
- The published crate ships `stubs/`: `webhooks:make-scheme` embeds them, so a crates.io build failed to compile.
- The retry sweep claims a lost `sending` row (as read: series, attempts, dispatch token) and records its `worker_lost` attempt in one transaction; an attempt number already taken is reported and skipped instead of aborting every later sweep.
- A redelivery resets the row only as the caller read it (same series, still finished): a stale or racing second redelivery returns `DeliveryInProgress` instead of resetting a series its job is recording into; a bulk redelivery skips such a row.
- A replay updates the row only as the caller read it (same run number and status): a stale copy returns `DeliveryInProgress` instead of moving the run number back to a finished run and leaving the row `queued` for good.
- Inbound: an event type a custom scheme returns is cut to the column's 191 characters like the payload's `type`; a longer one failed the insert (500, retried forever) on PostgreSQL and MySQL.
- RFC 9421: the signed nonce stands in for a missing delivery id unless an `Idempotency-Key` is accepted (`WEBHOOKS_INBOUND_ACCEPT_IDEMPOTENCY_HEADER`) and not blank; a blank or ignored header made a signed request a 400 `missing_id`.
- `SignedWebhookRequest::with_header` (and `idempotency_key`) replace a header whatever its case: `with_header("content-type", …)` added a second `Content-Type` behind the default one, which the pipeline read.
- Custom outbound header values refuse every control byte the HTTP layer refuses (all but tab, and DEL), not only CR, LF and NUL: such an endpoint saved, then failed every delivery without ever being disabled.
- The README example imports `Application`, `json!` and `HasWebhooks` and shows `impl HasWebhooks for Team {}`, so it compiles as written.

### Removed

- `http::ROUTE`: Laravel Rust names no routes, so nothing used it.
- `WebhooksError::NotAHandler` and `NotAScheme`: the registries take typed values, so neither could be returned.
