# Changelog

All notable changes to `webhooks-for-rust-laravel` are documented in this file. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## Unreleased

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

### Fixed

- Inbound: a wildcard content type (`application/*+json`) is matched in linear time; a huge
  `Content-Type` header could pin a worker before the signature check.
- Inbound: malformed numbers (`[1-2]`, `[0123]`) are refused as invalid JSON instead of being
  stored as strings.
