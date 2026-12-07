# Management API: schema-first and code-first contracts

> Point-in-time evidence, not a decision. The [stack](../stack.md), [architecture](../architecture.md), and [ADRs](../adr/) own Haku's decisions; issue [#51](https://github.com/hotkeyemail/haku/issues/51) is to discuss this comparison.

Research date: 2026-12-07. Scope: one management operation and its consumers, not a dependency evaluation or a proposed implementation. These are illustrative, untested sketches; the fields, status codes, security scheme and DNS contents are examples, not product decisions. The registry's Drizzle schema is persistence, not automatically a public HTTP contract. Haku currently decides Effect HttpApi and Effect Schema, excludes Zod imports in Haku code, and requires a Promise-based SDK facade and a separate Effect export ([stack](../stack.md), [TypeScript rules](../typescript.md), [ADR 0001](../adr/0001-effect-for-the-control-plane.md)). Replacing that server choice would contradict the ADR and require a new ADR; the alternatives below do not change it.

## Common operation

`POST /instances/{instanceId}/domains` takes an instance ID and `{ "name": "example.org" }`. Example `201` body: `{ "id": "dom_1", "name": "example.org", "verificationStatus": "pending", "dnsRecords": [{ "type": "TXT", "name": "_verify.example.org", "value": "token" }] }`. Example errors are `403` not authorized, `404` instance not found, and `409` domain already exists, each with `{ "code": "...", "message": "..." }`. The operation also needs authentication and input validation; real authorization, ownership, normalization, record types, verification and error-disclosure behavior remain unspecified. The examples share this wire intent, but are not proven byte-for-byte equivalent without implementing and testing their adapters.

## Schema-first: OpenAPI

OpenAPI 3.1.1 defines paths, request bodies, response codes, schemas and security independently of the server language ([specification](https://spec.openapis.org/oas/v3.1.1.html)). A shortened but structurally complete example, with the three schemas below reused by the later sketches:

```yaml
openapi: 3.1.1
info: { title: Haku management API, version: 1.0.0 }
paths:
  /instances/{instanceId}/domains:
    post:
      operationId: createDomain
      security: [{ bearerAuth: [] }]
      parameters:
        - { name: instanceId, in: path, required: true, schema: { type: string } }
      requestBody:
        required: true
        content:
          application/json:
            schema: { $ref: '#/components/schemas/CreateDomain' }
      responses:
        '201':
          description: Domain created
          content:
            application/json:
              schema: { $ref: '#/components/schemas/Domain' }
        '403': { $ref: '#/components/responses/Error' }
        '404': { $ref: '#/components/responses/Error' }
        '409': { $ref: '#/components/responses/Error' }
components:
  securitySchemes:
    bearerAuth: { type: http, scheme: bearer }
  responses:
    Error:
      description: Request failed
      content:
        application/json:
          schema: { $ref: '#/components/schemas/Error' }
  schemas:
    CreateDomain:
      type: object
      required: [name]
      properties: { name: { type: string } }
    Domain:
      type: object
      required: [id, name, verificationStatus, dnsRecords]
      properties:
        id: { type: string }
        name: { type: string }
        verificationStatus: { type: string, enum: [pending, verified] }
        dnsRecords:
          type: array
          items:
            type: object
            required: [type, name, value]
            properties: { type: { type: string }, name: { type: string }, value: { type: string } }
    Error:
      type: object
      required: [code, message]
      properties: { code: { type: string }, message: { type: string } }
```

- **Reuse:** the public API publishes the document; generators can produce clients in TypeScript and other languages. The CLI can call a TypeScript SDK generated from it, while the server needs generated bindings or a separately implemented and validated handler. OpenAPI alone neither implements authorization nor enforces runtime behavior. [OpenAPI Generator's generator list](https://openapi-generator.tech/docs/generators/) documents clients and servers; its [typescript-fetch feature matrix](https://openapi-generator.tech/docs/generators/typescript-fetch/) shows generator-specific gaps, so test actual output against the document and Haku's rules.
- **Change propagation:** edit and review the document, regenerate the SDK, type-check consumers, release and upgrade the SDK. Existing deployed clients do not update themselves. Compare the new document with the last released one using, for example, [`oasdiff breaking` v1.40.0](https://github.com/oasdiff/oasdiff/blob/v1.40.0/docs/BREAKING-CHANGES.md); assign API and SDK versions and a compatibility policy separately. OpenAPI's `info.version` is document metadata, not automatic endpoint routing or a release policy. Schema diff cannot establish behavioral compatibility.
- **Maintenance:** the source document, validation, server conformance and SDK generator/version/configuration, generated output and reproducible generation/check steps. Effect-facing bindings or an adapter need investigation: generated TypeScript clients do not automatically meet Haku's Promise error-class and Effect-export requirements.

## Code-first: oRPC

An oRPC contract is TypeScript, shared separately from server implementation. This uses the documented v1 route style and Effect Schema conceptually; exact Effect version and adapter compatibility need a compile-and-wire test. Schemas below denote Effect Schema values for the common operation; `Input` contains `params` and `body`, `Domain` describes the response, and errors use the framework's wire format, which must be checked against the illustrative error body above.

```ts
const createDomain = oc
  .route({ method: 'POST', path: '/instances/{instanceId}/domains',
    inputStructure: 'detailed', successStatus: 201 })
  .input(Input) // { params: { instanceId: string }, body: { name: string } }
  .output(Domain)
  .errors({ FORBIDDEN: { status: 403 }, NOT_FOUND: { status: 404 },
    CONFLICT: { status: 409 } });
```

The [v1 input/output documentation](https://v1.orpc.dev/docs/openapi/input-output-structure) describes detailed input and success status; the [procedure contract](https://orpc.dev/docs/contract/procedure) describes inputs, outputs and typed errors. Current [Effect integration](https://orpc.dev/docs/integrations/effect) documents an Effect Schema extension and an OpenAPI JSON Schema converter. Current oRPC documentation also describes a newer beta API, so this sketch must not be mixed with that API without checking the pinned version.

- **Reuse:** the server implements the shared contract; a TypeScript CLI/SDK can construct a typed client from it. The [contract-first guide](https://orpc.dev/docs/contract-first) describes a contract-only client and an OpenAPI handler and specification for conventional HTTP consumers. Other languages can generate clients from the exported document; that requires checking schema conversion and wire fidelity, especially errors and security.
- **Change propagation:** in-repository TypeScript consumers see type errors when rebuilt against the changed contract. Published consumers must update a contract/SDK release; third-party consumers need an updated OpenAPI document and regenerated clients. Diff exported documents against a released baseline, and separately version the API and SDK. Static types and an OpenAPI diff do not detect all runtime behavior changes.
- **Maintenance:** contract package and schema definitions, oRPC server/client and Effect integration, HTTP adapter, OpenAPI conversion and export, SDK facade, version pins and CI checks. The current Effect integration documentation does not by itself prove compatibility with Haku's pinned Effect release or v1 oRPC; test that combination before relying on it. Replacing HttpApi would require revisiting ADR 0001; running a second stack also has an integration cost.

## Code-first: ts-rest

The contract declares HTTP paths and status-indexed responses. This schematic uses `Params`, `CreateDomain`, `Domain`, and `ApiError` to denote compatible Standard Schema values with the common shapes; it does not claim that a particular Haku Effect version works without an adapter.

```ts
const c = initContract();
const api = c.router({
  createDomain: {
    method: 'POST', path: '/instances/:instanceId/domains',
    pathParams: Params, body: CreateDomain,
    responses: { 201: Domain, 403: ApiError, 404: ApiError, 409: ApiError },
  },
});
```

The [contract documentation](https://ts-rest.com/contract/overview) describes path parameters, bodies and status-based responses. Standard Schema support and custom OpenAPI transformers were introduced in the pre-release [3.53.0-rc.0](https://github.com/ts-rest/ts-rest/releases/tag/v3.53.0-rc.0); do not assume earlier stable releases have them. The project's [maintenance notice](https://github.com/ts-rest/ts-rest/blob/main/README.md#maintenance-status) says ts-rest is no longer maintained, with no planned releases, security updates or support; its unfinished v4 is not a supported release.

- **Reuse:** a TypeScript client and supported server adapter can share the contract; the CLI can consume a packaged SDK. [`@ts-rest/open-api`](https://ts-rest.com/openapi) exports a document for public documentation and non-TypeScript client generation. The HTTP handler still implements authentication and authorization.
- **Change propagation:** rebuild and type-check the server and TypeScript consumers against the contract, publish and upgrade the SDK, regenerate and distribute OpenAPI-based clients, and compare the emitted OpenAPI against a released baseline. Versioning and support windows remain Haku decisions; downstream consumers do not update automatically.
- **Maintenance:** contract, server/client adapters and SDK wrapper, OpenAPI generation, release and compatibility checks. The OpenAPI package defaults to a Zod 3 transformer; its docs say other schema libraries require a supplied transformer. Effect Schema conversion and parity need implementation and tests. The unmaintained upstream makes ownership of fixes, including security fixes, a material maintenance consideration.

## Hono OpenAPI

[Hono's `@hono/zod-openapi` example](https://hono.dev/examples/zod-openapi) declares schemas and route responses in TypeScript, validates with Zod and emits OpenAPI. Its documented example imports Zod, conflicting with Haku's rule for Haku code; alternatives would need separate verification. It would also add or replace a server framework alongside the decided HttpApi. Its exported OpenAPI could follow the same generation, release and diff pipeline, subject to the same fidelity checks.

## What the comparison does not establish

No example was compiled, run, round-tripped through OpenAPI generation, or tested against a generated SDK. Schema translation can lose refinements or change response/error representations; runtime tests, auth tests and consumer compatibility tests are necessary evidence beyond type-checking or a document diff. This research makes no final choice.
