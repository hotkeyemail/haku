# Edge TCP ingress and direct-to-MX relay hosting

> Point-in-time evidence, not a decision. What Haku decided is in the [ADRs](../adr/), the [architecture](../architecture.md) and the [stack](../stack.md); what is still open is in the [issues](https://github.com/hotkeyemail/haku/issues).

Research date: 2026-12-08. Scope: two Haku Cloud hosting questions against primary vendor documentation:

1. Can **Cloudflare Containers** expose public raw TCP ingress for stock SMTP and IMAP clients (covering Workers inbound TCP beta, Cloudflare Spectrum, port/TLS/client-IP constraints, and whether a native, zero-client-tunnel path exists)?
2. Can general-purpose platforms (**AWS EC2**, **AWS ECS**, **AWS Lightsail**, **Cloudflare Workers**, and **Cloudflare Containers**) host Haku's direct-to-MX outbound relay (requiring outbound port 25, stable IPv4, and configurable PTR), and how does that differ from provider-managed SMTP?
3. How does **Fly.io** compare briefly for Edge and Relay?

Background constraints from Haku's architecture: Edge (`infra/edge`) must stay persistent and accept standard mail protocols without requiring bespoke client software—inbound SMTP (`25`), IMAP with `STARTTLS` (`143`), implicit-TLS IMAP (`993`), and JMAP HTTPS (`443`) in Milestone 1, plus SMTP submission (`465`, `587`) in Milestone 3 ([architecture](../architecture.md#routing), [`infra/edge/src/config.rs`](../../infra/edge/src/config.rs), [Milestone 3](https://github.com/hotkeyemail/haku/milestone/3)). Outbound delivery uses a relay pool on hosts that permit outbound port 25 and configurable reverse DNS, with Worker owning the queue and sending controls ([ADR 0005](../adr/0005-relay-pool-with-sending-controls.md), [outbound-relay.md](outbound-relay.md)).

## Summary

| Question | Finding |
| --- | --- |
| Cloudflare Containers for Edge (`infra/edge`) | **Not viable on Pro/Business; gated to Spectrum Enterprise (plus public-beta Workers `connect()`) with serious mail caveats.** Containers have no direct public TCP ingress; public TCP requires **Spectrum → Worker `connect()` (beta) → Durable Object → `container.getTcpPort()`**. Pro/Business allows only **one** Worker-origin Spectrum app per zone on **one** TCP port. Even on Spectrum Enterprise, Worker origins forbid `proxy_protocol` and port ranges, Spectrum has no PTR records, `socket.startTls()` is unsupported on inbound Spectrum sockets, and Cloudflare Tunnel without Spectrum requires client-side `cloudflared`/WARP. |
| Direct-to-MX relay on AWS EC2 | **Viable (with AWS approval).** Outbound port 25 is blocked by default per Region and lifted via AWS Support (~48h review). Elastic IPs provide stable IPv4, and PTR (rDNS) is self-serve via Console/CLI (`modify-address-attribute`) once a matching forward `A` record exists. |
| Direct-to-MX relay on AWS ECS | **Depends on launch/network mode.** ECS on EC2 (`host`/`bridge`) inherits the host instance's EIP, port 25 approval, and self-serve PTR. **ECS Fargate** (and EC2 `awsvpc`) tasks cannot attach EIPs directly; egress via a public NAT Gateway can hold EIPs with configurable PTR, but AWS Support must explicitly lift port 25 on the NAT Gateway's EIP(s), and NAT Gateway EIP sharing complicates Haku's per-pool IP isolation. |
| Direct-to-MX relay on AWS Lightsail | **Viable with caveats.** Outbound port 25 is blocked by default; removal requires submitting the AWS Support form as the **AWS account root user**. Static IPs provide stable IPv4 (1 per instance), but PTR is **not self-serve** (must be requested/removed via Support) and Lightsail lacks EC2's self-serve rDNS API. |
| Direct-to-MX relay on Cloudflare Workers / Containers | **Not viable.** Workers `connect()` explicitly prohibits outbound port 25 and lacks stable egress IPv4 or configurable PTR. Containers have no documented port 25 SMTP relay support, run on dynamically placed microVMs with no static egress IPv4 or configurable PTR, and default to `enableInternet: false` under the `durable_object` policy. |
| Provider-managed SMTP (SES / Cloudflare Email Service) | **Different architecture.** Managed SMTP/API services (SES on 25/465/587/2465/2587; Cloudflare Email Sending beta on implicit-TLS `465` only) eliminate port 25 and PTR management, but place all Haku Cloud tenants under provider reputation/quotas—which [ADR 0005](../adr/0005-relay-pool-with-sending-controls.md) rejects as the primary Haku Cloud relay. |
| Fly.io comparison | **Strong for Edge (`infra/edge`); unsuitable for Relay (`infra/relay`).** Fly `[[services]]` exposes raw TCP pass-through on any port `1–65535` (including 25/143/465/587/993) on a **$2/mo dedicated IPv4**, with optional PROXY protocol v1/v2. For outbound MX relay, Fly has no per-account port 25 block and offers ~$3.60/mo static egress IPs, **but provides no customer-configurable PTR records**. |

---

## 1. Cloudflare Containers for public raw TCP ingress (Edge)

### 1.1 How traffic reaches a Cloudflare Container

Cloudflare Containers run inside isolated Linux microVMs paired with a Durable Object (`ctx.container`) and **are not exposed directly to the public internet** ([Container Fundamentals](https://developers.cloudflare.com/containers/concepts/)). Every request enters through a Worker, which calls a Durable Object, which opens HTTP/WebSocket or raw TCP connections to the container port internally via `this.ctx.container.getTcpPort(port)` ([Durable Object Container API](https://developers.cloudflare.com/containers/api/durable-object-container/#gettcpport)).

Cloudflare documents **one** architecture for exposing raw TCP from a Container to the public internet without client-side software:

```text
Stock mail client / MX
  → Cloudflare Spectrum (TCP proxy)
  → Worker connect(socket) handler [public beta]
  → Durable Object connect()
  → container.getTcpPort(port).connect(...)
  → Container TCP listener
```

Sources: [Container Fundamentals](https://developers.cloudflare.com/containers/concepts/), [Route TCP traffic to a Worker](https://developers.cloudflare.com/spectrum/how-to/route-tcp-traffic-to-a-worker/), [Bidirectional gRPC with Workers and Containers](https://developers.cloudflare.com/containers/examples/bidirectional-grpc/).

### 1.2 Workers inbound TCP beta (`connect()` handler)

- **Scope & trigger:** Workers can export a `connect(socket, env, ctx)` handler (**public beta**). Public TCP connections reach this handler **only** via a Cloudflare Spectrum application configured with `traffic_type: "worker"` (internal Worker-to-Worker TCP uses service bindings; HTTP `CONNECT` requests to a Worker URL do not invoke `connect()`) ([Connect handler](https://developers.cloudflare.com/workers/runtime-apis/handlers/connect/)).
- **Client address metadata:** For Spectrum-originated connections, `await socket.opened` resolves `SocketInfo` where `remoteAddress` holds the client's IP and source port (e.g., `203.0.113.7:12345` or `[2001:db8::1]:12345`), and `localAddress` holds the Spectrum edge IP and port ([Connect handler — Connection addresses](https://developers.cloudflare.com/workers/runtime-apis/handlers/connect/#connection-addresses)).
- **Half-close and piping:** Inbound `Socket`s preserve TCP half-closes; forwarding to a Durable Object or `getTcpPort()` requires `allowHalfOpen: true` and bidirectional `ReadableStream`/`WritableStream` piping in both the Worker and the Durable Object ([Bidirectional gRPC example](https://developers.cloudflare.com/containers/examples/bidirectional-grpc/)).
- **TLS / `STARTTLS` limitation:** Cloudflare explicitly documents that **`socket.startTls()` is not supported on inbound Spectrum sockets**, even when Spectrum TLS termination is off ([Connect handler — TLS](https://developers.cloudflare.com/workers/runtime-apis/handlers/connect/#tls), [TCP sockets — Opportunistic TLS](https://developers.cloudflare.com/workers/runtime-apis/tcp-sockets/#opportunistic-tls-starttls)). Spectrum's own TLS termination (`tls: "flexible"` on Spectrum Enterprise) expects TLS from the first byte of the TCP connection, so **`STARTTLS` protocols (SMTP `25`/`587`, IMAP `143`) must pass raw encrypted/plaintext bytes through Spectrum and the Worker directly to the Container**, leaving certificate loading and TLS upgrades inside the Container ([Route TCP traffic to a Worker](https://developers.cloudflare.com/spectrum/how-to/route-tcp-traffic-to-a-worker/#terminate-tls-with-spectrum-enterprise)).

### 1.3 Cloudflare Spectrum port, plan, and protocol constraints

| Constraint | Pro / Business (without Spectrum Enterprise) | Spectrum Enterprise | Primary source |
| --- | --- | --- | --- |
| Supported TCP ports | All TCP ports (`tcp/<port>`), single port per app | All TCP ports (`tcp/<port>`); port ranges allowed for direct/DNS origins, **forbidden for Worker origins** | [Configuration options](https://developers.cloudflare.com/spectrum/reference/configuration-options/#ports) |
| Worker-origin app quota | **One Worker-origin app per zone**, on **one TCP port** | Paid add-on (separate from a zone's Enterprise plan); supports multiple apps | [Protocols per plan](https://developers.cloudflare.com/spectrum/protocols-per-plan/) |
| Free plan | Not supported | Not supported | [Protocols per plan](https://developers.cloudflare.com/spectrum/protocols-per-plan/) |
| Edge TLS termination | Not available (`tls` field must be omitted; TCP passthrough only) | `tls: "off"` or `"flexible"` for Worker origins; requires Advanced or Custom cert (Universal SSL unsupported) | [Settings by plan](https://developers.cloudflare.com/spectrum/reference/settings-by-plan/), [Limitations](https://developers.cloudflare.com/spectrum/reference/limitations/#universal-ssl) |
| Proxy Protocol (`v1`/`v2`) | **Forbidden** for Worker origins | **Forbidden** for Worker origins (supported only on direct/DNS non-tunnel origins) | [Route TCP traffic to a Worker](https://developers.cloudflare.com/spectrum/how-to/route-tcp-traffic-to-a-worker/#configuration-constraints) |
| Edge IPv4 stability & PTR | Dynamic Spectrum IPs (10 IPv4 hostname quota/account); **no PTR records** | Static IPs or BYOIP (/24 IPv4 minimum) available as Enterprise add-ons; Spectrum apps have **no PTR records** | [Static IP](https://developers.cloudflare.com/spectrum/about/static-ip/), [BYOIP](https://developers.cloudflare.com/spectrum/about/byoip/), [Configuration options — SMTP](https://developers.cloudflare.com/spectrum/reference/configuration-options/#smtp) |

### 1.4 Native / no-client-tunnel options and why Cloudflare Containers fail Haku's Edge fit

1. **Can Cloudflare Tunnel (`cloudflared`) expose raw TCP without a client tunnel?**
   **No, not by itself.** Cloudflare Tunnel's arbitrary-TCP access model requires installing **`cloudflared` (`cloudflared access tcp` / `cf access tcp`) or the Cloudflare One WARP client on every connecting user device**, and `cloudflared` authentication relies on WebSockets which Cloudflare notes can drop persistent connections ([Client-side cloudflared](https://developers.cloudflare.com/cloudflare-one/access-controls/applications/non-http/cloudflared-authentication/arbitrary-tcp/)). Stock external MTAs (port 25) and stock IMAP/SMTP clients (Thunderbird, Apple Mail) cannot run `cloudflared` or WARP.
2. **Does a no-client-tunnel path exist on Cloudflare?**
   **Only via Spectrum:**
   - *Spectrum → Worker `connect()` (beta) → Container:* No client tunnel needed, **but Pro/Business permits only one port per zone** (Haku needs at least `25`, `143`, and `993`, plus `465`/`587` later, alongside HTTPS `443`). Moving to **Spectrum Enterprise** lifts the one-app limit, but Worker origins still forbid `proxy_protocol`—so `infra/edge` inside the Container loses the real peer IP unless Haku modifies Edge and its Worker shim to prepend/parse PROXY protocol headers or custom framing, breaking Haku's standard Edge binary contract.
   - *Spectrum Enterprise → direct IP origin (`origin_direct`) or Tunnel virtual network (`virtual_network_id`):* Proxies raw TCP without a client tunnel, **but points to an external host/container outside Cloudflare Containers**. Note that `virtual_network_id` (Tunnel private origin) also disables `proxy_protocol` ([Configuration options — Virtual network origin](https://developers.cloudflare.com/spectrum/reference/configuration-options/#virtual-network-origin)), whereas `origin_direct` supports `proxy_protocol` v1/v2 ([Settings by plan](https://developers.cloudflare.com/spectrum/reference/settings-by-plan/)).
3. **Additional Container/Worker friction for persistent mail ingress:**
   - **Runtime update grace window:** Cloudflare Workers runtime updates give existing connections up to **20 minutes** before terminating remaining requests/connections ([Workers Limits — Runtime updates](https://developers.cloudflare.com/workers/platform/limits/#runtime-updates)). Long-lived IMAP IDLE sessions must expect periodic drops at least on runtime rollouts.
   - **Container persistence & scaling:** Host maintenance restarts can stop Containers with `SIGTERM`, Containers have **no built-in stateless autoscaling** (callers must pick an instance name at random from a fixed pool), and every connection to a given instance funnels through a single-threaded Durable Object ([Containers FAQ](https://developers.cloudflare.com/containers/faq/), [Lifecycle of a Container](https://developers.cloudflare.com/containers/concepts/architecture/), [Durable Object limits](https://developers.cloudflare.com/durable-objects/platform/limits/)).
   - **Spectrum SMTP caveats:** Cloudflare notes Spectrum does not set reverse DNS on Spectrum IPs and warns that if a domain's MX points to a Spectrum IP while an outbound mail server sends from a different IP, remote checks comparing MX and sending IP can mismatch ([Configuration options — SMTP](https://developers.cloudflare.com/spectrum/reference/configuration-options/#smtp)). (For Haku, keeping inbound Edge and outbound Relay separate is already intended by [ADR 0005](../adr/0005-relay-pool-with-sending-controls.md), so MX IP != outbound relay IP is normal as long as SPF/DKIM/DMARC/PTR align on the relay IP.)

---

## 2. Hosting Haku's direct-to-MX outbound relay (`infra/relay`)

Direct-to-MX delivery ([outbound-relay.md](outbound-relay.md)) requires three network primitives on the relay host: **(1) unblocked outbound TCP port 25**, **(2) stable public IPv4** (so SPF, warm-up reputation, and IP pools remain consistent), and **(3) configurable PTR / FCrDNS** matching the relay's `EHLO` hostname.

### 2.1 General-purpose providers compared

| Provider | Outbound port 25 | Stable IPv4 | Configurable PTR (rDNS) | Verdict for `infra/relay` |
| --- | --- | --- | --- | --- |
| **AWS EC2** | Blocked by default; removable per Region via AWS Support form (~48h review) | Elastic IP (EIP) | Self-serve via Console, `aws ec2 modify-address-attribute`, or PowerShell (after forward `A` record; GovCloud via Support) | **Viable.** Best AWS fit for Haku's multi-pool relay (`ADR 0005`). |
| **AWS ECS (EC2 launch type, `host`/`bridge`)** | Same as EC2 (uses host EC2 ENI) | Host EC2 Elastic IP | Self-serve on host EIP via `modify-address-attribute` | **Viable.** Container packaging on EC2 instances with direct EIP control. |
| **AWS ECS (Fargate or EC2 `awsvpc`)** | Blocked by default; **must route via NAT Gateway EIPs** and obtain Support approval for those EIPs | NAT Gateway EIP (max 2 by default, adjustable to 8); Fargate public IPs are ephemeral | Configurable on the NAT Gateway's EIP, **but** tasks share NAT Gateway EIPs (harder per-pool IP binding) | **Awkward.** No direct task EIP; NAT Gateway adds cost, extra hops, and pool-pinning friction. |
| **AWS Lightsail** | Blocked by default; removal requires form submitted as **AWS account root user** | Lightsail Static IP (1 per instance) | **Support-only** (up to 2 static IPs in the unblock form; no self-serve API; Support must also remove PTR before releasing IP) | **Viable for simple setups, poor for pools.** Root-user & manual Support PTR workflow does not scale cleanly. |
| **Cloudflare Workers** | **Explicitly prohibited** (`Connections to port 25 are prohibited`) | None for `connect()` (dynamic non-CF prefix; Dedicated CDN Egress IPs exclude `connect()`) | None | **Not viable.** |
| **Cloudflare Containers** | No documented port 25 relay support (`enableInternet` defaults `false` on `durable_object` policy; shared serverless network) | None documented (dynamic microVM placement, no static egress IPv4) | None | **Not viable.** |
| **Fly.io (Machines)** | No per-account port 25 block (per Fly staff) | App-scoped static egress IP ($3.60/mo per IPv4+IPv6 pair per region; max 64 Machines/IP) | **Not supported** (no customer-configurable PTR) | **Not viable** for direct-to-MX delivery. |

### 2.2 AWS EC2 details

- **Port 25 restriction:** Amazon EC2 blocks outbound TCP port 25 to public IPv4 and IPv6 addresses by default (private VPC/RFC 1918/RFC 6598 CIDRs remain open) ([EC2 service quotas](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/ec2-resource-limits.html)). Lifting it requires submitting AWS Support's *Request to remove email sending limitations* form per Region, detailing the use case, anti-spam plan, and Elastic IPs (~48 hours processing time; AWS notes requests can be rejected if the anti-spam plan is insufficient) ([re:Post EC2 port 25](https://repost.aws/knowledge-center/ec2-port-25-throttle)).
- **Stable IPv4 & self-serve PTR:** Once a forward `A` record points to an Elastic IP, customers can set and clear PTR self-serve via the EC2 Console or `aws ec2 modify-address-attribute --allocation-id <id> --domain-name <fqdn>` (and `reset-address-attribute` to clear). Associating a PTR locks the EIP to the account until cleared (Support-configured PTRs require Support to unlock before release). Standard Regions are self-serve; AWS GovCloud (US) requires Support ([EC2 reverse DNS](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/Using_Elastic_Addressing_Reverse_DNS.html)).

### 2.3 AWS ECS (EC2 vs. Fargate) details

- **ECS on EC2 (`host` or `bridge` network mode):** Containers share the underlying EC2 instance's primary ENI and attached Elastic IP ([ECS EC2 task networking](https://docs.aws.amazon.com/AmazonECS/latest/developerguide/task-networking.html)). Because each pool (`probation`, `standard`, `dedicated`) can run on EC2 instances with known EIPs, Haku gets deterministic source IP selection, self-serve PTR, and standard EC2 port 25 approval without a NAT Gateway.
- **ECS on EC2 (`awsvpc` mode) and AWS Fargate:**
  - In `awsvpc` mode on EC2, task ENIs are **not assigned public IP addresses** and require a private subnet with a **NAT Gateway** for internet egress ([ECS `awsvpc` task networking](https://docs.aws.amazon.com/AmazonECS/latest/developerguide/task-networking-awsvpc.html)).
  - In Fargate, public-subnet tasks only receive an ephemeral auto-assigned public IP on their task ENI (no EIP attachment), so stable egress IPv4 also requires private subnets + a **public NAT Gateway** with Elastic IP(s) ([Fargate task networking](https://docs.aws.amazon.com/AmazonECS/latest/developerguide/fargate-task-networking.html), [NAT Gateway basics](https://docs.aws.amazon.com/vpc/latest/userguide/nat-gateway-basics.html)).
  - **NAT Gateway port 25 nuance:** AWS's EC2/Lambda Knowledge Center article explicitly explains using a NAT Gateway EIP on the port 25 removal form ([re:Post EC2/Lambda port 25](https://repost.aws/knowledge-center/ec2-port-25-throttle)), and AWS community reports confirm that lifting port 25 for EC2 instances in a Region does **not** automatically unblock a NAT Gateway's EIP—the NAT Gateway's specific EIP(s) must be submitted in the unblock request ([re:Post NAT Gateway SMTP egress thread](https://repost.aws/questions/QUIQDkVrDaQZuuwpgPsaRF8Q/smtp-egress-ports-25-465-587-through-nat-gateway-silently-dropped-even-after-ec2-email-sending-limits-were-removed)). Each public NAT Gateway defaults to max 2 EIPs (adjustable to 8), and multiple NAT Gateways/subnets would be needed to separate IP pools cleanly.

### 2.4 AWS Lightsail details

- **Port 25 & root-user requirement:** Lightsail blocks outbound port 25 by default. To lift the block and set rDNS, the operator must sign in to the Lightsail console **as the AWS account root user** and submit the *Request to remove email sending limitations* form per Region ([Lightsail reverse DNS](https://docs.aws.amazon.com/lightsail/latest/userguide/amazon-lightsail-configuring-reverse-dns.html), [re:Post Lightsail port 25](https://repost.aws/knowledge-center/lightsail-port-25-throttle)).
- **Static IP & PTR limits:** Lightsail allows one static IP per instance (the default public IP changes on stop/start) ([Lightsail static IP](https://docs.aws.amazon.com/lightsail/latest/userguide/lightsail-create-static-ip.html)). Up to two static IPs can be submitted per form, AWS Support configures the PTR record (after a matching `A` record exists), and **Lightsail does not expose EC2's self-serve rDNS API**; deleting the static IP later requires another Support request to remove the rDNS record ([Lightsail reverse DNS](https://docs.aws.amazon.com/lightsail/latest/userguide/amazon-lightsail-configuring-reverse-dns.html), [re:Post Lightsail port 25](https://repost.aws/knowledge-center/lightsail-port-25-throttle)).

### 2.5 Cloudflare Workers and Cloudflare Containers details

- **Workers:** The `connect()` TCP sockets API (`cloudflare:sockets`) explicitly fails port 25 connections (`Connections to port 25 are prohibited`) and sources outbound TCP from dynamic Cloudflare prefixes outside Cloudflare's published IP list ([Workers TCP sockets](https://developers.cloudflare.com/workers/runtime-apis/tcp-sockets/)). Dedicated CDN Egress IPs (Smart Shield) explicitly **do not apply to `connect()`** ([Smart Shield — Workers](https://developers.cloudflare.com/smart-shield/configuration/dedicated-egress-ips/other-products/#connect)), and Zero Trust Gateway dedicated egress IPs apply only to Gateway-proxied Zero Trust / `cf1:network` traffic on Zero Trust Enterprise, not open-internet MX delivery ([Workers VPC](https://developers.cloudflare.com/workers-vpc/configuration/vpc-networks/), [Dedicated egress IPs](https://developers.cloudflare.com/cloudflare-one/traffic-controls/egress-policies/dedicated-egress-ips/)).
- **Containers:** Under the `durable_object` scheduling policy, `enableInternet` defaults to `false` ([Durable Object Container API — `start`](https://developers.cloudflare.com/containers/api/durable-object-container/#start)); outbound intercepts only cover HTTP and HTTPS ([Handle outbound traffic](https://developers.cloudflare.com/containers/configuration/outbound-traffic/#non-http-traffic)). Even with `enableInternet: true`, Containers dynamically start across eligible Cloudflare locations ([Placement](https://developers.cloudflare.com/containers/concepts/placement/)) with no documented static egress IPv4, no configurable PTR, and no supported port 25 SMTP relay path.

### 2.6 Provider-managed SMTP vs. direct-to-MX relay

Provider-managed email services differ fundamentally from hosting Haku's `infra/relay`:

- **Amazon SES:** Provides a managed SMTP interface on ports **25, 587, 2587** (`STARTTLS`) and **465, 2465** (implicit TLS), plus an HTTPS API ([What is Amazon SES?](https://docs.aws.amazon.com/ses/latest/dg/Welcome.html), [Using SMTP to send email](https://docs.aws.amazon.com/ses/latest/dg/send-email-smtp.html), [SES SMTP credentials](https://docs.aws.amazon.com/ses/latest/dg/smtp-credentials.html)). AWS operates the outbound MTAs, IP addresses, and PTR records. Traffic from EC2/Fargate to SES on ports 587/465/2465/2587 bypasses EC2's port 25 restriction.
- **Cloudflare Email Service (Email Sending Beta):** Provides a Workers binding, REST API, and authenticated SMTP submission **exclusively over implicit TLS on port 465** (`smtp.mx.cloudflare.net:465`); plaintext SMTP, `STARTTLS` on 587, and outbound relay on port 25 are explicitly unsupported, and marketing email is prohibited ([Cloudflare Email Service](https://developers.cloudflare.com/email-service/), [Send email over SMTP](https://developers.cloudflare.com/email-service/api/send-emails/smtp/), [FAQ](https://developers.cloudflare.com/email-service/reference/faq/)).

**Why this distinction matters for Haku:** Managed SMTP is an external smart-host option for self-hosters behind blocked port 25 ([#92](https://github.com/hotkeyemail/haku/issues/92)), **not** a replacement for `infra/relay` in Haku Cloud. Using SES or Cloudflare Email Service for Haku Cloud would place every customer instance under one vendor account's limits and suspension risk, eliminate Haku-managed probation/standard/dedicated IP pools ([ADR 0005](../adr/0005-relay-pool-with-sending-controls.md)), and prevent direct-to-MX delivery over port 25.

---

## 3. Brief comparison: Fly.io for Edge and Relay

| Dimension | Fly.io (`[[services]]` / Machines) | Fit for Haku |
| --- | --- | --- |
| **Inbound raw TCP ports** | Arbitrary external ports `1–65535` and port ranges (`start_port`–`end_port`) in `fly.toml` ([Configuration — `services.ports`](https://docs.fly.io/reference/configuration/#services-ports)). | Covers SMTP (`25`), IMAP (`143`), IMAPS (`993`), SMTPS (`465`), Submission (`587`), and HTTPS (`443`) on one app/Edge. |
| **TLS & `STARTTLS` handling** | Unset `handlers` (`handlers = []`) provides **raw TCP pass-through** to the Machine, allowing Edge to handle `STARTTLS` and implicit TLS directly ([Public Network Services](https://docs.fly.io/networking/services/#tcp-pass-through)). | Matches `infra/edge`'s existing `tokio-rustls` listener model without proxy termination interference. |
| **Ingress IP & client IP** | Plaintext/`STARTTLS` or app-terminated TLS requires a **dedicated Anycast IPv4** (`fly ips allocate-v4`, **$2/month**); shared IPv4 only routes HTTP `Host` or TLS SNI. Supports `handlers = ["proxy_proto"]` (v1 or v2) to pass client IP ([Public Network Services](https://docs.fly.io/networking/services/#dedicated-ipv4), [Pricing](https://docs.fly.io/about/pricing/)). | Viable for `infra/edge` (requiring PROXY protocol support in Edge if `proxy_proto` is enabled, or direct Machine binding without it). |
| **Persistent vs. idle** | `auto_stop_machines` defaults to `"off"` ([Configuration — `services`](https://docs.fly.io/reference/configuration/#the-services-sections)). | Fits persistent Edge (`infra/edge`) for IMAP IDLE and SMTP listeners. |
| **Direct-to-MX outbound relay** | No per-account outbound port 25 block ([Fly.io Community staff reply](https://community.fly.io/t/outbound-port-25-direct-to-mx-smtp-blocked-by-default-on-new-accounts/28537)); static egress IPv4+IPv6 pairs available (`fly ips allocate-egress`, ~$3.60/mo per region, max 64 Machines/IP, max 1024 concurrent connections per destination IP) ([Egress IP addresses](https://docs.fly.io/networking/egress-ips/)). **No customer-configurable PTR records.** | **Not viable for `infra/relay`:** without PTR/FCrDNS, major receivers reject or spam-folder direct-to-MX mail, and Fly explicitly recommends third-party email relays instead. |

---

## 4. What remains unverified

- **AWS port 25 approval reliability on fresh accounts:** Approval of AWS's *Request to remove email sending limitations* form is discretionary and takes up to 48 hours; whether a newly provisioned Haku Cloud AWS account receives approval for multiple Elastic IPs across probation/standard/dedicated pools—or requires an established account history—was not tested.
- **Exact Cloudflare Containers outbound port 25 behavior with `enableInternet: true`:** Cloudflare's Workers `connect()` documentation explicitly documents a hard block on port 25, whereas the Cloudflare Containers documentation does not publish a port-block table for `enableInternet: true`. Because Containers lack static egress IPv4 and configurable PTR regardless, `enableInternet: true` cannot host a direct-to-MX relay either way, though the exact runtime failure mode on port 25 from inside a Container was not probed empirically.
- **Worker-origin TCP throughput and billing under Spectrum:** Spectrum + Worker `connect()` is in public beta; real-world overhead of piping every SMTP/IMAP byte through two JS `ReadableStream`/`WritableStream` hops (Worker + Durable Object) and Durable Object duration charges for long-lived IMAP IDLE connections were not benchmarked.
