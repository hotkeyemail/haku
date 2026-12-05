# haku.

**Email infrastructure, without the infrastructure.**

Open source. Isolated by design. On demand.

------------------------------------------------------------------------

## The idea

Email is a fundamental part of the internet, yet running an email server remains an infrastructure project of its own.

Haku is an open-source platform that makes creating and managing email infrastructure as simple as creating a database or deploying an application.

Create an instance. Connect a domain. Create mail accounts. Start sending and receiving email.

No dedicated server to maintain. No proprietary mailbox protocol. No unnecessary infrastructure to think about.

Haku brings the developer experience of modern infrastructure platforms to email.

## The instance

An instance is the fundamental resource in Haku: an independent email environment with its own identity, configuration and data.

Each instance contains domains, mail accounts, mailboxes, messages and settings. An organization can create multiple instances for different products, customers or environments.

``` text
Organization
├── production
│   ├── example.com
│   └── Mail accounts
│       └── Mailboxes
└── development
    ├── dev.example.com
    └── Mail accounts
        └── Mailboxes
```

Terms are defined in [GLOSSARY.md](GLOSSARY.md).

An instance is not a virtual machine or a container. It is a durable resource that Haku operates on demand.

Its data remains available even when no work is being performed. Shared infrastructure receives connections and executes operations as needed.

## What Haku believes in

### Simplicity by design

Email is already complex. Haku should not introduce complexity that its users do not need. Creating an instance should feel like creating a resource, not configuring a distributed system.

### Isolation by default

Every instance has an independent storage boundary. Sharing execution resources should never mean sharing access to customer data.

Isolation is a design goal backed by authorization, storage permissions and careful operational controls, not a claim that the platform itself has zero access to email.

### Compute on demand

Storage is durable. Execution is temporary. An inactive instance should not require dedicated running compute, while shared ingress remains available to accept email and maintain protocol connections.

Serverless, autoscaling execution is what sets Haku apart from conventional mail servers. Mail processing scales with traffic instead of with a fleet of long-running servers, and the architecture keeps that split even where a single server would be simpler.

### Open by nature

Haku embraces standard email protocols, portable data and self-hosting. Developers should be able to move their infrastructure without rewriting their applications.

### One Haku

Self-hosted Haku and Haku Cloud are two ways to run the same platform. The managed offering should not require a separate mail engine or a fundamentally different architecture.

## The experience

Haku is designed around a small set of intuitive actions:

1.  Create an organization and an instance.
2.  Connect and verify a domain.
3.  Create mail accounts and configure access.
4.  Connect an email client or integrate an application.
5.  Manage usage, settings and data from the console or API.

The console should make the state of an instance understandable at a glance.

The management API and CLI should offer the same resource-oriented experience for developers who prefer automation.

## The architecture

Haku separates the product layer from the infrastructure that actually handles email.

``` mermaid
flowchart TD
    User[Developers] --> Console[Console / CLI / API]
    Console --> Registry[Instance management]
    Clients[Mail clients and servers] --> Edge
    Edge --> Compute
    Registry --> Compute
    Compute --> Storage[(Isolated instance storage)]
    Compute -. Background work .-> Worker
    Worker -- Mail data --> Compute
    Worker -- Reads messages --> Storage
    Worker --> Delivery[Email delivery]
    Compute -. Mailbox changes .-> Edge
```

The diagram describes responsibilities and logical flows, not a fixed network topology or event transport. How the services behave is described in [docs/architecture.md](docs/architecture.md).

### Edge

The always-available entry point to Haku. Edge accepts email protocol connections, handles connection lifecycles and routes requests to the appropriate instance. Long-lived connections belong here rather than in ephemeral execution environments.

### Compute

The execution layer. Compute handles mailbox operations, authentication, message processing and other mail engine requests. It is shared across instances and designed to run on demand without owning persistent instance state. Compute is the only writer of instance data, including changes requested from the console or API.

### Worker

The background execution layer. Worker handles outgoing delivery, retries and maintenance. Work is durable and can be resumed independently of the request that created it. Worker reads message contents directly, but reads and changes mail data only through Compute.

Together, these are Haku's three independently deployable infrastructure services. They share a common mail engine rather than duplicating business logic.

## Storage

An instance owns its mail data. Haku owns the infrastructure that makes that data available.

Conceptually, storage is divided into three parts:

  ---------------------------------------------------------------------------------------------------
  Layer                               Purpose
  ----------------------------------- ---------------------------------------------------------------
  Platform registry                   Organizations, instance placement, routing and coordination

  Instance database                   Mail accounts, mailbox state, message metadata and synchronization

  Message storage                     Raw email contents and attachments
  ---------------------------------------------------------------------------------------------------

The current direction is SQLite-compatible databases per instance, with separate message storage and PostgreSQL for shared platform metadata. Local storage and managed cloud storage are interchangeable deployment choices at the architectural level. See [docs/stack.md](docs/stack.md) for the storage stack.

Storage providers, consistency mechanisms and access patterns can be selected and validated during implementation. They should not define the product's identity.

## Project structure

``` text
haku/
├── apps/       # Product layer: console, API, CLI, website
├── packages/   # Shared TypeScript: UI components, SDK
├── infra/      # Deployable services: edge, compute, worker
├── crates/     # Shared Rust: mail engine, protocols, storage, delivery, jobs
└── deploy/     # Deployment targets: Docker, Cloudflare, AWS
```

`crates/` is shared Rust implementation, not a collection of additional services. The detailed layout and technologies live in [docs/stack.md](docs/stack.md).

## Two ways to run Haku

                  Haku Cloud                   Self-hosted Haku
  --------------- ---------------------------- ---------------------------------
  Experience      Managed, API-first           Own your infrastructure
  Execution       Shared, on demand            Independently deployed services
  Storage         Managed, instance-isolated   Local or operator-managed
  Orchestration   Managed by Haku              Docker Compose, or your own cloud
  Mail engine     Haku                         Haku

Haku Cloud can take advantage of serverless providers, while self-hosted Haku runs on conventional infrastructure. Both retain the same resource model and service boundaries. Self-hosting is not tied to one provider: Haku ships deployment targets for Docker, Cloudflare and AWS.

## Scope

The initial product focuses on creating independent email instances, connecting domains, managing accounts, sending and receiving mail, and accessing mailboxes through standard protocols: JMAP, IMAP and SMTP, with JMAP supported from the first release.

Haku is infrastructure, not a webmail client, a marketing automation suite or a proprietary messaging ecosystem. Those products can be built on top of it.

## Direction

Build the mail engine and self-hosted experience first, establish reliable isolation and email delivery, then bring the same experience to managed on-demand infrastructure.

The first milestone is receiving mail end to end: SMTP in, stored in an instance, read over IMAP (including IDLE) and JMAP in real mail clients. Until the control plane exists, instances, domains and mail accounts are seeded into the real platform registry and instance databases, so routing and lookups use the production path from day one. Sending and outbound delivery follow.

Provider selection, database access, event coordination and operational guarantees belong in subsequent technical design documents. This concept deliberately leaves those details open for validation rather than treating them as settled decisions.

------------------------------------------------------------------------

**haku.**

Your domains. Your mail. Your infrastructure, without the overhead.
