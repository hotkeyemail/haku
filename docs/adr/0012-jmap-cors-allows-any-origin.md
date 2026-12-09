# JMAP allows any origin, without credentials

A JMAP web client is often served from a different origin than the deployment's shared hostname, and RFC 8620 sets no CORS policy, so Edge answers every JMAP response with `Access-Control-Allow-Origin: *` and answers preflight requests itself, allowing `GET` and `POST` with the `Authorization`, `Content-Type` and `Accept` headers. It never sends `Access-Control-Allow-Credentials`: clients sign in with an `Authorization` header they set themselves, so a browser never attaches cookies or remembered credentials to a cross-origin request whose response a page can read. Compute accepts API requests only with the `application/json` content type, so a cross-origin page cannot send one without a preflight.

## Considered Options

- **An allowlist of origins for each deployment or instance**: limits which web clients can call the API, but the credential is what authorizes a request, so the list adds configuration without adding protection, and it breaks every web client the operator did not foresee.
- **Reflecting the request's origin with credentials allowed**: lets a page on any origin use credentials the browser remembers, which turns every logged-in browser into a confused deputy.
- **No CORS headers**: only native clients and web clients on the shared hostname could connect.

## Consequences

- Cookie-based sign-in can never be added to the JMAP endpoints without revisiting this decision.
- When Bearer tokens arrive ([#120](https://github.com/hotkeyemail/haku/issues/120)), they fit this policy unchanged.
