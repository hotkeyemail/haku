# Better Auth: passwordless self-hosted sign-in

> Point-in-time evidence, not a decision. What Haku decided is in the [ADRs](../adr/), the [architecture](../architecture.md) and the [stack](../stack.md); what is still open is in the [roadmap](../roadmap.md).

Research date: 2026-12-07. Source: `better-auth/better-auth` at commit [`6420ad7`](https://github.com/better-auth/better-auth/blob/6420ad7) (package `better-auth` 1.7.29). Question: [#47](https://github.com/hotkeyemail/haku/issues/47). Constraint: no custom Better Auth plugins.

## Summary

| Question | Answer | Smallest workaround |
| --- | --- | --- |
| 1. Magic-link token without sending email | **Yes, indirectly.** No "create link" API, but delivery is our own `sendMagicLink` callback, which receives `url` and `token` | Call `auth.api.signInMagicLink` on the server; `sendMagicLink` returns the URL to the caller (e.g. via request-scoped storage or a marker in `metadata`) instead of emailing |
| 2. Close sign-up after the first User, reopenable | **No setting for it.** `disableSignUp` flags exist but are static booleans | `databaseHooks.user.create.before` reads a settings row (and a user count) and returns `false` when sign-up is closed |
| 3. Enable providers by config presence | **Yes, at startup.** Each social provider accepts `enabled` or a (async) function returning `null` to drop it; plugins are an ordinary array | Build `socialProviders` and `plugins` conditionally from config; changing them without restart needs a new `betterAuth()` instance |
| 4. First-run setup creating and signing in the Administrator | **No dedicated flow.** | Setup endpoint (guarded by "no users yet") calls `signInMagicLink` as in 1 and redirects the browser to the returned verify URL, which creates the user and sets the session |

## 1. Magic link without email

- The sign-in endpoint generates the token (`generateToken` or 32 random chars), stores a verification row, builds `/magic-link/verify?token=…&callbackURL=…`, then calls `options.sendMagicLink({ email, url, token, metadata }, ctx)` ([magic-link/index.ts L259-L313](https://github.com/better-auth/better-auth/blob/6420ad7/packages/better-auth/src/plugins/magic-link/index.ts#L259-L313)). Nothing else sends mail; the callback decides.
- `sendMagicLink` is a required option ([L51](https://github.com/better-auth/better-auth/blob/6420ad7/packages/better-auth/src/plugins/magic-link/index.ts#L51)); `metadata` is passed straight through from the request body ([L133](https://github.com/better-auth/better-auth/blob/6420ad7/packages/better-auth/src/plugins/magic-link/index.ts#L133)).
- The endpoint is a regular Better Auth endpoint, callable server-side as `auth.api.signInMagicLink({ body, headers })` ([to-auth-endpoints.ts](https://github.com/better-auth/better-auth/blob/6420ad7/packages/better-auth/src/api/to-auth-endpoints.ts)). It only returns `{ status: true }`, so the URL must leave through the callback.
- Tokens default to 5 minutes (`expiresIn`, [L276](https://github.com/better-auth/better-auth/blob/6420ad7/packages/better-auth/src/plugins/magic-link/index.ts#L276)); a console-handed link likely wants a longer value. `storeToken: "hashed"` keeps only a hash in the database ([L195-L205](https://github.com/better-auth/better-auth/blob/6420ad7/packages/better-auth/src/plugins/magic-link/index.ts#L195-L205)).

## 2. Closing sign-up

- `emailAndPassword.disableSignUp` ([init-options.ts L805](https://github.com/better-auth/better-auth/blob/6420ad7/packages/core/src/types/init-options.ts#L805)), per-provider `disableSignUp`/`disableImplicitSignUp` ([oauth-provider.ts](https://github.com/better-auth/better-auth/blob/6420ad7/packages/core/src/oauth2/oauth-provider.ts), enforced in [link-account.ts L570](https://github.com/better-auth/better-auth/blob/6420ad7/packages/better-auth/src/oauth2/link-account.ts#L570)) and magic-link `disableSignUp` ([L65](https://github.com/better-auth/better-auth/blob/6420ad7/packages/better-auth/src/plugins/magic-link/index.ts#L65), checked at verify [L434](https://github.com/better-auth/better-auth/blob/6420ad7/packages/better-auth/src/plugins/magic-link/index.ts#L434)) are all fixed when the instance is built.
- `databaseHooks.user.create.before` runs for every user creation, receives the endpoint context, and aborts creation when it returns `false` ([init-options.ts L1436-L1460](https://github.com/better-auth/better-auth/blob/6420ad7/packages/core/src/types/init-options.ts#L1436), [with-hooks.ts L56](https://github.com/better-auth/better-auth/blob/6420ad7/packages/better-auth/src/db/with-hooks.ts#L56)). That covers all sign-up paths with one runtime check. Admin-created users (`/admin/create-user`) pass through the same hook, so the hook must let the Administrator's own creations through (e.g. allow when `context` is null or the path is `/admin/create-user`).

## 3. Providers by configuration

- `socialProviders` values are `AwaitableFunction<config & { enabled?: boolean }>` ([social-providers/index.ts L90-L96](https://github.com/better-auth/better-auth/blob/6420ad7/packages/core/src/social-providers/index.ts#L90-L96)). Context creation resolves functions, skips `null` and `enabled === false`, and warns on a missing `clientId` ([create-context.ts L225-L253](https://github.com/better-auth/better-auth/blob/6420ad7/packages/better-auth/src/context/create-context.ts#L225-L253)).
- This happens once, when the auth context is created. A provider added in the console after start-up needs the app to rebuild its `betterAuth()` instance (or restart). The magic-link plugin is included or not by building the `plugins` array conditionally ([init-options.ts L952](https://github.com/better-auth/better-auth/blob/6420ad7/packages/core/src/types/init-options.ts#L952)).

## 4. First-run Administrator

- No setup or "first user" concept in core. `/admin/create-user` can create a user without a password ([admin/routes.ts L252-L254, L300](https://github.com/better-auth/better-auth/blob/6420ad7/packages/better-auth/src/plugins/admin/routes.ts#L300)) but requires an admin session and does not sign anyone in.
- Smallest path with public APIs: a setup route available only while the user table is empty calls `signInMagicLink` for the entered email (as in 1) and redirects to the URL; `/magic-link/verify` creates the user if sign-up is allowed and sets the session cookie. Set the Administrator role in `databaseHooks.user.create.after` (or `before` returning `{ data }`) when it is the first user. The same hook from 2 then closes sign-up.
