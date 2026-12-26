# Debugging

RustCFML ships the Adobe/Lucee-familiar **debug output footer** — the panel
appended to a page showing where a request spent its time: the queries it ran
(with bound parameters), every template it executed, exceptions, log/trace
entries, and the request scopes. It is modelled on Lucee 6/7's data model, so it
feels native and existing Lucee debug habits carry over.

The footer is **off by default** and gated so it never leaks to ordinary
visitors. It is built on an internal observability hook bus — the same
foundation later profiling/tracing layers build on — that costs nothing when no
debugger is attached.

> Built with the `observability` Cargo feature, which is on by default for the
> native binary and off for the WebAssembly/Worker build.

## Quick start

Enable it for local development by adding a `debugging` block to your
[`.cfconfig.json`](configuration.md):

```jsonc
{
  "debugging": {
    "enabled": true
  }
}
```

With just `enabled: true`, the footer renders for requests from `127.0.0.1` /
`::1` (the default `showFromIPs` whitelist). Hit any `.cfm` page and scroll past
the content — the panel is added at the end of the page, just before `</body>`.

The panel renders inside a shadow root, so the page's own CSS can't restyle it
and nothing it adds (styles, class names, scripts) reaches the page. It needs
declarative shadow DOM (Chrome/Edge 111+, Safari 16.4+, Firefox 123+) or, on
older browsers, JavaScript to attach the root.

## Activation — the four gates

The footer renders only when **all four** of these pass (evaluated
cheapest/most-secure first; a request that fails any gate collects nothing and
allocates nothing):

1. **Enabled** — `debugging.enabled` is `true`.
2. **Viewer allowed** — the client IP is in `debugging.showFromIPs` **OR** the
   URL trigger matches (see below). This is the security gate: debug output
   leaks SQL, scope contents and file paths, so it is localhost-only by default
   and is enforced **identically in production**.
3. **Not suppressed by the page** — `<cfsetting showDebugOutput="false">` turns
   the footer off for that page (it can only turn it *off*, never bypass gates
   1–2). Non-HTML responses (JSON, binary, redirects) auto-suppress.
4. **Renderable** — there is an HTML/text response body to append to. Auto-render
   happens on web requests only; CLI runs still collect the data (so the BIFs
   below work) but don't get a panel appended to stdout.

### Running debug on a live site

Because the IP whitelist is honoured in production, the first-class way to debug
a live site is to leave `enabled: true` and restrict `showFromIPs` to your
office/VPN/ops addresses — every other visitor gets a normal page and never sees
the panel or any timing. Optionally add a secret URL trigger as a second path in.

### The URL trigger (a RustCFML enhancement)

Lucee core matches by IP only; RustCFML adds a **fully configurable** URL trigger
— both the variable *name* and its required *value* — which enables
security-by-obscurity:

```jsonc
"urlTrigger": {
  "enabled": true,
  "param": "myhiddenvar",   // the URL/form variable NAME (default "debug")
  "value": "s3cr3t-9f2a"    // required value (default "true"); set an unguessable secret
}
```

Then `?myhiddenvar=s3cr3t-9f2a` unlocks the footer for that request — for **any
client**, whatever `showFromIPs` says, so treat the value as a password.

The trigger is **off by default**: switch it on with `"enabled": true`. In
production mode two values are refused outright, so neither can expose a live
site: an empty `value` (presence-only — a bare `?debug`) and the published
default `"true"`. Choose your own secret.

### Error pages

With `debugging.enabled`, an uncaught error's page shows the message, detail and
stack trace (template paths included) only to a client whose address is in
`showFromIPs`. Every other client gets the generic *"The server encountered an
error processing your request"* page; the full error is always written to the
server log.

Behind a reverse proxy, set `trustForwardedFor` so the gate resolves the real
client IP rather than the proxy's (see the config reference below).

### Source lines in `cfcatch.tagContext`

Each `tagContext` entry carries `codePrintPlain` and `codePrintHTML`: the failing
line of the template and two lines either side, as Lucee does. That is template
source, not just a path. The generic error page above never shows it, but code
of your own that sends the caught error to a client does: `serializeJSON(cfcatch)`
in an API error handler, `writeDump(cfcatch)`, or an `onError` that returns the
struct. Return a message and an id to the client, and keep the exception
(`cfcatch`, `tagContext`) in the log.

The excerpt is built when `tagContext` is read, not when the error is thrown, so
an error that is caught and never inspected pays nothing. It is left out, not
empty, when the template cannot be read (for example code run through
`evaluate()` or `astFromString()`). There is no setting to turn the excerpt off:
whether to add one for production is an open question.

## What the footer shows

| Section | Contents |
|---|---|
| **Queries** | Each `queryExecute` / `<cfquery>`: name, execution time, recordcount, datasource and issuing `template:line` on one line, with the SQL and the **bound parameters** (value + cfsqltype) in a collapsed sub-row behind that row's `+`. |
| **Execution Time** | The request total, split into **Application** and **Query** time. |
| **Request Memory** | What this request allocated, its peak, what it still holds as the page ends, and what it has freed so far (and how much of that the cycle collector freed). Under it, **Objects created**: structs, arrays, queries, closure scopes and component instances, each with how many were created, how many are still alive and their estimated size, and component instances broken down by class. See [Memory management](memory.md#per-request-memory). |
| **Files (Templates/Tags/CFCs)** | Every file executed — the requested page, each `<cfinclude>`, every custom tag and `<cfmodule>` body, `Application.cfc` lifecycle methods, and CFC method calls — aggregated per file with total / app / query / count / avg, and, when the request's memory is measured, the bytes each file allocated (**alloc KB**). A CFC row is followed by indented `↳ method()` sub-rows giving the total / count / avg **per method**, so a file with 321 executions shows which methods those were. Same scope as Lucee's Execution Time section ("templates, includes, modules, custom tags, and component method calls"); a body tag's start and end phases count as two executions, as they do on Lucee. |
| **Exceptions** | Exceptions raised during the request (including ones caught by `try`/`catch`), with type, message and tag context. |
| **Trace / Log** | `writeLog` / `<cflog>` and `trace` / `<cftrace>` entries. |
| **Generic data** | App- and framework-injected panels (see `debugAdd` below). |
| **Scopes** | The configured request scopes (`cgi`, `url`, `form`, … — never `variables`/`local`). Each is collapsed behind its heading. |
| **Runtime** | How the engine is running, each block collapsed behind its own heading: **CFConfig** (the settings this deploy changes from the defaults), **Environment variables**, **Flags** (the command line), and **Memory** (the process footprint, live heap and an estimated breakdown of where it is). |

### Expanding and collapsing

The bulky parts of the footer ship collapsed so the timings stay on one screen,
and open on a `+` you click:

- **Queries** — the `+` on a row reveals its SQL and params; the `+` in the
  column header opens every query at once.
- **Files** — the `+` on a CFC row reveals its per-method breakdown; the `+` in
  the column header opens every file at once.
- **Objects created, Scopes, Runtime and each block inside it** — the `+` on the
  heading reveals that block. In Objects created, the `+` on the component
  instances row lists them by class.

It is one small inline script and inline styles — no external assets, and
nothing is fetched. The `comment` template has no toggles (it is plain text).

## Templates

Five built-in templates, selected with `debugging.template`:

- `modern` *(default)* — the rich HTML panel.
- `classic` / `simple` — plainer HTML tables.
- `comment` — an HTML `<!-- … -->` block (visible only in view-source), handy
  when a visible panel would disturb the layout.
- `none` — collect the data (so the BIFs work) but render no panel.

## BIFs

Available whenever gates 1–2 pass:

- **`getDebugData()`** → a struct with the sections above (`queries`, `pages`,
  `exceptions`, `traces`, `genericData`, `scopes`, `total`, …). Times are in
  microseconds. Each `pages` entry carries a `methods` array (`name`, `count`,
  `total`) — the per-method breakdown, empty for a non-CFC file. Use it to build a custom/AJAX debug view or feed your own tooling.
- **`isDebugMode()`** → boolean; `true` when the footer is active this request.
- **`debugAdd(category, name, value)`** or **`debugAdd(category, struct)`** →
  append rows to the **Generic data** section. The supported channel for app code
  and frameworks to inject their own debug panel.

```cfscript
if ( isDebugMode() ) {
    debugAdd( "MyApp", { controller: "users.index", cacheHit: false } );
}
```

`<cfsetting showDebugOutput="false">` suppresses the footer for the current page.

## Configuration reference

The `debugging` block in `.cfconfig.json` (Lucee-compatible; unknown keys are
ignored):

```jsonc
{
  "debugging": {
    "enabled": false,                          // master switch
    "showFromIPs": ["127.0.0.1", "::1"],       // the security gate — exact IPs allowed to see the footer
    "trustForwardedFor": false,                // reverse-proxy client-IP resolution:
                                               //   false  = use the socket peer (default)
                                               //   true   = trust X-Forwarded-For / X-Real-IP (foot-gun; only
                                               //            safe if your edge overwrites the header on ingress)
    "urlTrigger": {                            // RustCFML enhancement (Lucee matches by IP only)
      "enabled": false,                        // off by default; when on it bypasses showFromIPs
      "param": "debug",                        // the URL/form variable NAME — rename to hide it
      "value": "true"                          // required value; "" and the default "true" are refused in production
    },
    "template": "modern",                      // modern | classic | simple | comment | none
    "highlightMs": 250,                        // queries slower than this (ms) are highlighted red
    "maxRecords": 10,                          // rolling cap per section
    "fields": {                                // section toggles
      "database": true,
      "exception": true,
      "tracing": true,
      "timer": true,
      "dump": true,
      "scopes": ["cgi", "url", "form"]         // which scopes to dump (never variables/local)
    }
  }
}
```

## Sampling profiler (FusionReactor-style)

The second observability layer is a **threshold-gated cooperative sampling
profiler**. When a request runs longer than a threshold (default 3s), a watchdog
thread asks that request's own VM to snapshot its CFML call stack on an interval
(default 200ms). The snapshots fold into an inverted call tree with self/total
sample counts, so you can see which functions a slow request actually spent its
time in — without instrumenting every call.

It is **off by default** and, like the footer, costs nothing when off. When
armed but a request stays *under* the threshold, the only cost is one relaxed
atomic load per executed source line (almost always false). Only a request that
crosses the threshold pays for stack snapshots, and that cost is constant
(one snapshot per interval) regardless of how much code the request runs.

Enable it under the `observability` block:

```jsonc
{
  "observability": {
    "enabled": true,
    "profiler": {
      "enabled": true,
      "thresholdMs": 3000,     // only requests slower than this start sampling
      "intervalMs": 200,       // sampling cadence once armed
      "maxSamples": 500,       // hard per-request cap
      "watchdogTickMs": 50     // how often the watchdog scans in-flight requests
    }
  }
}
```

**CFML surface:**

- `profileNow()` — force-start profiling the current request immediately
  (FusionReactor's "Profile now"). Takes one sample synchronously and returns
  `true` when the profiler is enabled, `false` when it is off server-wide.
- `getRequestProfile()` — the folded call tree for the current request as a
  struct: `{ sampleCount, root }`, where each node has `function`, `template`,
  `line`, `self`, `total`, `selfPercent`, `totalPercent`, and `children`.

**Admin endpoint:** in serve mode, `GET /__rustcfml/profiler` returns the most
recent profiled (slow) requests as JSON — route, sample count, and the call
tree. It 404s when the profiler is off.

## OpenTelemetry traces + metrics

The third observability layer exports **distributed traces** and **RED metrics**
as standard OpenTelemetry, so a slow or errored request in production can be
inspected in Grafana Tempo / Jaeger / Honeycomb / Datadog without runtime
degradation. It is in every release binary (the `obs-otel` Cargo feature is on by
default; it is not in the wasm/worker build) and does nothing until configured.

### Prometheus metrics only

To expose the RED metrics without tracing — no collector, no OTLP export, no
per-function hook — enable `observability.metrics`:

```json
{
  "observability": {
    "enabled": true,
    "metrics": { "enabled": true, "prometheusPath": "/__rustcfml/metrics" }
  }
}
```

Then point Prometheus at `http://<host>:<port>/__rustcfml/metrics`:

| Metric | Labels |
|---|---|
| `rustcfml_http_requests_total` | `route`, `status` (the status the client received, including `cfheader`'s and 404s) |
| `rustcfml_http_errors_total` | `route`, `error_type` |
| `rustcfml_http_request_duration_seconds` (histogram) | `route` |
| `rustcfml_db_queries_total` | `datasource` |
| `rustcfml_db_query_duration_seconds` (histogram) | `datasource` |
| `rustcfml_request_memory_allocated_bytes`, `_peak_bytes`, `_retained_bytes` (histograms) | `route` — recorded only while debugging is enabled |
| `rustcfml_memory_*`, `rustcfml_gc_*` (gauges and counters) | — footprint, live heap, collector sweeps and what they freed; listed in [Memory management](memory.md#prometheus) |

The endpoint is served by the engine, so anyone who can reach the server can read
it; restrict it at your proxy if the route names are sensitive.

#### Dashboards built for a Lucee container (`jvmCompatibility`)

Use the `rustcfml_*` metrics above where you can. This option is for a dashboard
you can't easily change.

A Lucee container usually runs the Prometheus JMX exporter, and its dashboards query
JVM metric names. With `"jvmCompatibility": true` in `observability.metrics`, the
endpoint also emits the engine's nearest equivalents **under those names**, so such a
dashboard keeps working unchanged:

| Metric (JMX-exporter name) | RustCFML value |
|---|---|
| `java_lang_Memory_HeapMemoryUsage_used` | process memory footprint, bytes (there is no separate heap) |
| `java_lang_GarbageCollector_CollectionTime` | cumulative cycle-collector time, milliseconds — `rate(...[3m])/180` gives the share of time collecting, as for a JVM |
| `java_lang_OperatingSystem_ProcessCpuLoad` | process CPU since the previous scrape, 0–1 across the available cores (container CPU quota honoured) |

The rest of what the JMX exporter emits (per-pool, per-thread and class-loading MBeans)
has no RustCFML equivalent and is not emitted. [Memory management](memory.md) explains
what the footprint and collection-time figures measure.

### Traces and metrics

- **Traces** reproduce the request → CFC-method → query transaction tree as OTel
  spans and export over **OTLP (HTTP/protobuf)** on a background batch thread, so
  export never sits on the request path. Head sampling
  (`ParentBased(TraceIdRatioBased)`) keeps overhead low; an inbound W3C
  `traceparent` is always continued. A **span allow-list + depth cap** bound how
  many spans a request emits — the request root, DB queries and template renders
  are always spanned; user functions are spanned only at/under `spanDepthCap` and
  matching `spanAllowList`. Uncaught exceptions record an `exception` span event
  and set the span status to Error; a `try/catch`-recovered exception does not.
- **RED metrics** (request rate, errors, duration + DB query count/duration) are
  exposed on a native **Prometheus scrape endpoint** (`/__rustcfml/metrics` by
  default) that Prometheus can scrape directly — no collector required.

```jsonc
{
  "observability": {
    "enabled": true,
    "otel": {
      "enabled": true,
      "endpoint": "http://localhost:4318",   // OTLP/HTTP collector (plain http only); /v1/traces is appended
      "serviceName": "rustcfml",
      "sampleRatio": 0.05,                    // head sampling (0.0–1.0)
      "spanDepthCap": 3,                      // user fns at/under this depth may be spanned
      "spanAllowList": ["*"],                 // name globs eligible for a span
      "captureSql": true,                     // put SQL text on query spans; false keeps interpolated values out of traces
      "metrics": { "enabled": true, "prometheusPath": "/__rustcfml/metrics" }
    }
  }
}
```

Semantic conventions emitted: HTTP server (`http.request.method`, `http.route`,
`url.path`, `http.response.status_code`, `client.address`, …) on the root span;
DB client (`db.system.name`, `db.query.text`, `db.operation.name`,
`db.namespace`, `db.response.returned_rows`) on query spans.

### Hanging your own spans under the request span

The engine spans the request, its queries and (within `spanDepthCap`) its
functions. Code that reports spans of its own, such as an APM facade or an
[extension](extensions.md), should parent them under the request span, or each
one starts a trace of its own. `otelTraceContext()` returns the request's root
span and the span currently open:

```cfml
ctx = otelTraceContext();
if (ctx.enabled) {
    // ctx.traceId        32 hex characters
    // ctx.spanId         16 hex characters, the request root span (stable)
    // ctx.currentSpanId  the innermost open engine span, or spanId when none is
    // ctx.sampled        whether the trace is being recorded
    // ctx.traceparent    W3C traceparent for currentSpanId
}
```

It returns `{ enabled: false }` when OpenTelemetry tracing is not configured
(including metrics-only mode, where there is no root span), so the call is also
the "is tracing on" test. Parent your span under `currentSpanId` to nest it
under the engine's own function span; use `spanId` when you need an identifier
that stays the same for the whole request.

A `cfthread` body sees its request's trace: the same `traceId` and `spanId`, with
`currentSpanId` fixed to the span that was current where the thread was spawned
(the thread has no engine spans of its own). Scheduled and async tasks start
without a trace context, since they outlive the request that submitted them.

> **Metrics-export note.** RustCFML exposes metrics via the standalone
> `prometheus` crate rather than `opentelemetry-prometheus` (whose release lags
> the core OTel line and would fork the dependency tree). **Traces** push over
> OTLP; **metric** OTLP *push* is a documented follow-up — a collector scraping
> the Prometheus endpoint (or its `prometheusexporter`) covers that case one hop
> downstream.

## Native CPU/wall-clock profiler (`--profile`)

The sampling profiler above works at the *CFML* level (which function is running).
The **native** profiler works one layer down — it samples the **Rust** call stack
(bytecode dispatch, BIF internals, allocator pressure), the hot spots the CFML
sampler can't see. It wraps [pprof-rs](https://docs.rs/pprof): a `SIGPROF` timer
samples at ~100 Hz with a malloc-free signal handler.

Build with the `obs-pprof` feature (Unix-only — it uses `SIGPROF`) and run a
one-shot script with `--profile`:

```bash
cargo build --release --features obs-pprof
./target/release/rustcfml --profile mybench.cfm
```

On exit it writes two files in the working directory:

- **`rustcfml-profile.svg`** — an interactive flamegraph (open in a browser).
- **`rustcfml-profile.pb`** — a pprof protobuf, loadable in `go tool pprof`,
  [speedscope](https://www.speedscope.app/), or Grafana Pyroscope.

`--profile` also works with **`--serve`**:

```bash
./target/release/rustcfml --serve ./www --profile
# drive load, then Ctrl+C — the flamegraph is written on graceful shutdown
```

In serve mode the sampler is **process-wide** (a `SIGPROF` timer over all worker
threads), so the flamegraph is an **aggregate** of CPU across every request
served during the window — the standard "profile the server under load" view, not
a single request. Idle runtime/park frames appear too (filter them out when
reading, or lean on the blocklist). Because sampling has a small always-on cost,
this is an ad-hoc "profile for a few minutes, then Ctrl+C" tool; **continuous**
serve-mode profiling (the Grafana Pyroscope SDK, route-tagged, at lower rates) is
a documented follow-up.

## Ops / production

Tail sampling (keep only slow/errored traces, off the app host) and a ready-to-run
Collector + Tempo + Grafana stack are covered in
[observability-ops.md](observability-ops.md).

## Notes & limitations

- The footer is a web-page artifact and auto-renders on web requests only; in
  CLI runs the data is still collected and reachable via `getDebugData()`.
- Per-template **Load** (compile/startup) time is not yet broken out separately —
  it folds into Application time.
- The remaining observability roadmap layer — a DAP step debugger — is designed
  and builds on the same hook bus, but is not yet shipped.
- OTLP **metric** push (traces already push over OTLP), continuous native
  profiling (Pyroscope), and `<cftransaction>` spans are documented follow-ups;
  the `TxnEvent` hook is wired into the bus but not yet emitted.
