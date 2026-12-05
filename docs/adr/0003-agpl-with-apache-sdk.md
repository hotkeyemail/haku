# AGPL-3.0 for the platform, Apache-2.0 for the SDK

Haku's mail engine, services and applications are licensed AGPL-3.0-only (see [LICENSE](../../LICENSE)), so a future license version never applies without a deliberate choice, and `packages/sdk` is licensed Apache-2.0. AGPL keeps Haku open while preventing a closed hosted fork from competing with the open project; Apache-2.0 on the SDK lets any application integrate with Haku without license obligations.

## Considered Options

- **Apache-2.0 or MIT everywhere**: maximum adoption, but anyone could run a proprietary managed Haku on top of the project's work.
- **Source-available (BSL, FSL)**: stronger commercial protection, but not open source, which conflicts with "open by nature".

## Consequences

- Every dependency of AGPL code must have a compatible license; this is checked before adoption.
- Outside contributions are accepted under a DCO sign-off, not a CLA. Changing the license later would need every contributor's consent.
