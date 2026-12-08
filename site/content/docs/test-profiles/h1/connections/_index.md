---
title: Connections
seo_title: "Held Connections: CON-1M, CON-1M-TLS and CON-5M"
description: "Grows a fleet of keep-alive connections, or TLS 1.3 sessions, step by step up to a million and scores how many the server holds and what holding them costs: CPU per request, memory per connection, p50 and p99 latency. CON-5M holds five million at once."
---

Three profiles hold a fleet of keep-alive connections open at once, every connection sending one request every four seconds. The other profiles keep at most 32,000 connections busy; these keep up to a million, or five million, mostly idle, the way a chat, push or IoT gateway does. CON-1M and CON-1M-TLS grow the fleet a step at a time - 1,024 connections, then 100,000 more a step, up to a million - and stop at the first step the server cannot hold, or holds with a p99 over 1 s: the score is how many it held, times what holding them cost at that step. What separates entries is how far they get and what the waiting costs: the memory each connection keeps, the CPU a request carries while the rest of the fleet sits in the poll set, and how long a request takes when it comes.

| Profile | On the board | Fleet | Rate | Load generator | Scored |
|---|---|---|---|---|---|
| `connections-1m` | CON-1M | 1,024 to 1,000,000, 100,000 more a step | one request per connection every 4s | gcannon, step ramp | Yes |
| `connections-1m-tls` | CON-1M-TLS | the same, over TLS 1.3 | one request per connection every 4s | gcannon, step ramp | Yes |
| `connections-5m` | CON-5M | 5,000,000 | 1,250,000 req/s | gcannon | No - and by allowlist only |

{{< cards >}}
  {{< card link="implementation" title="Implementation Guidelines" subtitle="What the listener must allow, how the load is run, what is measured, and how it is scored." icon="code" >}}
  {{< card link="validation" title="Validation" subtitle="All checks executed by the validation script for these test profiles." icon="check-circle" >}}
{{< /cards >}}
