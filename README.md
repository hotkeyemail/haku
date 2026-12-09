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

## How it works

Haku separates the control plane, which manages organizations, instances, domains and mail accounts, from the mail services that handle email.

``` mermaid
flowchart TD
    User[Developers] --> Console[Console / CLI / API]
    Console --> Registry[Platform registry]
    Console --> Compute
    Clients[Mail clients and servers] --> Edge
    Edge --> Compute
    Compute --> Storage[(Isolated instance storage)]
    Compute -. Background work .-> Worker
    Worker --> Delivery[Email delivery]
```

- **Edge** is the always-available entry point. It holds protocol connections and routes each request to its instance.
- **Compute** runs mail operations on demand, and is the only service that writes instance data.
- **Worker** runs background work: outgoing delivery, retries and maintenance.

All three share one mail engine. Each instance keeps its mail in its own database and message storage, apart from every other instance.

Haku uses hexagonal architecture so deployments can swap provider adapters for storage, delivery and execution while sharing the same mail engine. We design deep modules with small interfaces that hide the details callers should not have to manage.

How the services behave is in the [architecture](docs/architecture.md), the technologies in the [stack](docs/stack.md), and what comes next in the [milestones](https://github.com/hotkeyemail/haku/milestones).

## Two ways to run Haku

                  Haku Cloud                   Self-hosted Haku
  --------------- ---------------------------- ---------------------------------
  Experience      Managed, API-first           Own your infrastructure
  Execution       Shared, on demand            Independently deployed services
  Storage         Managed, instance-isolated   Local or operator-managed
  Orchestration   Managed by Haku              Docker Compose, or your own cloud
  Mail engine     Haku                         Haku

Haku Cloud can take advantage of serverless providers, while self-hosted Haku runs on conventional infrastructure. Both retain the same resource model and service boundaries. Docker Compose is the current deployment target. AWS, Cloudflare and hosted deployment templates are tracked in the [Deployment targets milestone](https://github.com/hotkeyemail/haku/milestone/4).

## Scope

The initial product focuses on creating independent email instances, connecting domains, managing mail accounts, sending and receiving mail, and accessing mailboxes through standard protocols: JMAP, IMAP and SMTP, with JMAP supported from the first release.

Haku is infrastructure, not a webmail client, a marketing automation suite or a proprietary messaging ecosystem. Those products can be built on top of it.

## Direction

Build the mail engine and the self-hosted experience first, establish reliable isolation and email delivery, then bring the same experience to managed on-demand infrastructure. The [milestones](https://github.com/hotkeyemail/haku/milestones) and every open decision are GitHub issues.

------------------------------------------------------------------------

**haku.**

Your domains. Your mail. Your infrastructure, without the overhead.
