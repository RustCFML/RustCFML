//! Strongly-typed schema for `.cfconfig.json`.
//!
//! Every field is `#[serde(default)]`. Unknown keys are silently ignored so a
//! config file authored for Lucee/BoxLang loads cleanly even when it carries
//! engine-specific sections RustCFML cannot use.
//!
//! All string fields support Lucee-compatible `${VAR:default}` placeholders,
//! expanded in a single pass by [`RustCfmlConfig::expand_env`] right after
//! parse. See [`crate::env`] for the exact resolution order.

use indexmap::IndexMap;
use serde::Deserialize;
use std::path::PathBuf;

use crate::env::expand_env_vars;

// ─────────────────────────────────────────────
// Root
// ─────────────────────────────────────────────

/// The `extensions` key, in either shape it can arrive in.
///
/// RustCFML's own form is an object. Lucee writes an **array** of `.lex`
/// extension records under the same key, and a config exported from Lucee or
/// CommandBox must not fail to parse just because it mentions extensions we do
/// not use — so that shape is accepted and ignored.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(untagged)]
pub enum ExtensionsSection {
    /// RustCFML's `.rcx` configuration.
    RustCfml(Box<ExtensionsCfg>),
    /// Lucee's `.lex` list. Parsed so the file loads; otherwise ignored.
    LuceeLexList(Vec<serde_json::Value>),
}

impl Default for ExtensionsSection {
    fn default() -> Self {
        ExtensionsSection::RustCfml(Box::default())
    }
}

impl ExtensionsSection {
    /// The RustCFML configuration, or the defaults when the key held Lucee's
    /// `.lex` array instead.
    pub fn cfg(&self) -> ExtensionsCfg {
        match self {
            ExtensionsSection::RustCfml(c) => (**c).clone(),
            ExtensionsSection::LuceeLexList(_) => ExtensionsCfg::default(),
        }
    }
}

/// How `.rcx` extensions are found, filtered and configured.
///
/// Extensions load **once per process**, before anything is compiled, so this
/// is read from the SERVER-level `.cfconfig.json` only. A per-application
/// config cannot enable or disable an extension: by the time an application is
/// resolved the extension is already loaded into the process, and there is no
/// unload.
#[derive(Debug, Clone, Default, serde::Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExtensionsCfg {
    /// An additional directory, searched BEFORE the built-in locations
    /// (`<app>/extensions`, `~/.rustcfml/extensions`, `<binary>/extensions`).
    pub directory: Option<String>,
    /// When non-empty, only these extensions load, by declared name.
    pub enabled: Vec<String>,
    /// Extensions to skip, by declared name. Applied after `enabled`.
    pub disabled: Vec<String>,
    /// Per-extension settings, handed to that extension's `on_load` as an
    /// ordinary CFML struct. Keyed by declared extension name.
    pub settings: IndexMap<String, serde_json::Value>,
    /// Whether the process runs in sandbox mode. NOT read from the
    /// `extensions` key: the loader fills it from `--sandbox` / `security.sandbox`
    /// (an extension is native code the sandbox cannot confine, so in sandbox
    /// mode none loads unless it is named in `sandbox_allow`).
    #[serde(skip)]
    pub sandbox: bool,
    /// `security.sandboxAllowExtensions`: the extensions a sandboxed process may
    /// still load, by declared name. Filled by the loader, like `sandbox`.
    #[serde(skip)]
    pub sandbox_allow: Vec<String>,
}

impl ExtensionsCfg {
    /// Whether sandbox mode alone keeps `name` from loading.
    pub fn refused_by_sandbox(&self, name: &str) -> bool {
        self.sandbox && !self.sandbox_allow.iter().any(|a| a.eq_ignore_ascii_case(name))
    }

    /// Whether `name` should be loaded.
    pub fn allows(&self, name: &str) -> bool {
        if self.refused_by_sandbox(name) {
            return false;
        }
        if self.disabled.iter().any(|d| d.eq_ignore_ascii_case(name)) {
            return false;
        }
        if self.enabled.is_empty() {
            return true;
        }
        self.enabled.iter().any(|e| e.eq_ignore_ascii_case(name))
    }

    /// The settings block for `name`, if any.
    pub fn settings_for(&self, name: &str) -> Option<&serde_json::Value> {
        self.settings
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    }
}

#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct RustCfmlConfig {
    pub server: ServerCfg,
    pub runtime: RuntimeCfg,
    pub datasources: IndexMap<String, DatasourceCfg>,
    /// Component/path mappings (virtual prefix → physical directory). Accepts
    /// both RustCFML's native `mappings` key and the CommandBox/cfconfig
    /// `CFMappings` alias, and per-value either a plain string path or the
    /// cfconfig object form `{ "physical": "/path", "primary": "physical" }`.
    #[serde(alias = "CFMappings", deserialize_with = "de_mappings", default)]
    pub mappings: IndexMap<String, String>,
    #[serde(rename = "customTagPaths")]
    pub custom_tag_paths: Vec<String>,
    /// Search `customTagPaths` RECURSIVELY when resolving `<cf_name>` tags.
    /// Lucee's server-level `customTagDeepSearch`; OFF by default there and
    /// here, because a stray `.cfm` anywhere under a tag path would otherwise
    /// become a resolvable custom tag. Lucee-based projects that organise tags
    /// in subdirectories switch it on (per-application `this.customTagDeepSearch`
    /// also works in RustCFML — a superset; Lucee 7 ignores that spelling).
    #[serde(rename = "customTagDeepSearch")]
    pub custom_tag_deep_search: bool,
    #[serde(rename = "mailServers")]
    pub mail_servers: Vec<MailServerCfg>,
    pub caches: IndexMap<String, CacheCfg>,
    /// The node-to-node cluster on its own: gossip membership plus application
    /// messaging (`cbjgroups`), without clustering sessions. Same keys as a
    /// `provider: "cluster"` cache's properties (`listenAddr`, `advertiseAddr`,
    /// `nodeName`, `discovery`). When sessions ALSO use a cluster cache, both
    /// share this one node.
    pub cluster: Option<CacheProperties>,
    #[serde(rename = "sessionStorage")]
    pub session_storage: String,
    pub session: SessionCfg,
    /// Upload temp-file reaper (serve mode) — see [`UploadsCfg`].
    pub uploads: UploadsCfg,
    pub logging: LoggingCfg,
    /// Dynamic native extensions (`.rcx`) — see `docs/extensions.md`.
    ///
    /// Lucee's `.cfconfig.json` uses this same key for its **`.lex` extension
    /// list**, which is an ARRAY. A Lucee/CommandBox export must keep parsing,
    /// so the field accepts either shape and only the object form configures
    /// RustCFML (see [`ExtensionsSection`]).
    #[serde(default)]
    pub extensions: ExtensionsSection,
    pub debugging: DebuggingCfg,
    /// RustCFML-native observability subsystems (sampling profiler, OpenTelemetry,
    /// DAP debugger). Distinct from `debugging`, which is the Lucee-compatible
    /// classic footer. See `docs/observability-*.md`.
    pub observability: ObservabilityCfg,
    /// Code and branch coverage (`docs/coverage.md`). Off by default: with it off
    /// nothing is instrumented and the lucee-coverage provider API does not exist.
    pub coverage: CoverageCfg,
    pub security: SecurityCfg,
    /// Defaults for `markdown()`, `htmlToMarkdown()` and `MarkdownDocument()`.
    /// A per-call options struct overrides them key by key. See `docs/markdown.md`.
    pub markdown: MarkdownCfg,
    /// Model Context Protocol — the server this app exposes. See `docs/mcp.md`.
    pub mcp: McpCfg,
    /// Remote MCP servers this app can connect to with `mcpClient( name )`.
    /// Deliberately the same shape an editor's client config uses, so a block
    /// can be pasted across without translation.
    #[serde(rename = "mcpServers")]
    pub mcp_servers: IndexMap<String, McpServerRef>,
    #[serde(rename = "urlRewriting")]
    pub url_rewriting: UrlRewritingCfg,

    /// Set by the loader; not part of the JSON schema. `None` when the config
    /// was synthesised from defaults (no file found) or parsed from a string.
    #[serde(skip)]
    pub source_path: Option<PathBuf>,
}

/// Deserialize a mappings map whose values are either a plain string path or
/// the cfconfig object form `{ "physical": "/path", "primary": "physical" }`.
/// (CommandBox/cfconfig writes the object form; RustCFML's own files use the
/// string form.) Either way the resolved value is the physical directory.
fn de_mappings<'de, D>(d: D) -> Result<IndexMap<String, String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum MapVal {
        Path(String),
        Detailed {
            #[serde(default)]
            physical: String,
        },
    }
    let raw: IndexMap<String, MapVal> = IndexMap::deserialize(d)?;
    Ok(raw
        .into_iter()
        .map(|(k, v)| {
            (
                k,
                match v {
                    MapVal::Path(s) => s,
                    MapVal::Detailed { physical } => physical,
                },
            )
        })
        .collect())
}

/// Lenient boolean deserializer. Lucee/CommandBox `.cfconfig.json` exports write
/// booleans as *strings* ("true"/"false"/"yes"/"no"/"1"/"0") throughout, so a
/// strict `bool` field would reject an otherwise-valid Lucee config. Accepts a
/// real JSON boolean, a numeric 0/1, or any of the common string spellings
/// (case-insensitive). Anything else falls back to `false`.
fn de_lenient_bool<'de, D>(d: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum BoolLike {
        Bool(bool),
        Int(i64),
        Str(String),
    }
    Ok(match BoolLike::deserialize(d)? {
        BoolLike::Bool(b) => b,
        BoolLike::Int(n) => n != 0,
        BoolLike::Str(s) => matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "true" | "yes" | "1" | "on"
        ),
    })
}

/// Lenient numeric deserializer. Like [`de_lenient_bool`], Lucee/CommandBox
/// `.cfconfig.json` exports write numbers as *strings* (`"100"`, `"3306"`), so
/// a strict integer field would reject an otherwise-valid Lucee config. Accepts
/// a native JSON number or a numeric string; an empty/blank string yields the
/// type's default (e.g. `0`).
fn de_lenient_num<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: std::str::FromStr + serde::Deserialize<'de> + Default,
    <T as std::str::FromStr>::Err: std::fmt::Display,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NumLike<U> {
        Native(U),
        Str(String),
    }
    match NumLike::<T>::deserialize(d)? {
        NumLike::Native(n) => Ok(n),
        NumLike::Str(s) => {
            let t = s.trim();
            if t.is_empty() {
                return Ok(T::default());
            }
            t.parse::<T>().map_err(serde::de::Error::custom)
        }
    }
}

// ─────────────────────────────────────────────
// Server
// ─────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct ServerCfg {
    pub host: String,
    // NOTE: the listening port is intentionally NOT a cfconfig setting. The port
    // is a server/environment concern, set via `--port` (or its default). cfconfig
    // is application-level config; a per-app `.cfconfig.json` must never be able to
    // change the port. A stray `"port"` key in a config file is silently ignored.
    pub webroot: String,
    #[serde(rename = "welcomeFiles")]
    pub welcome_files: Vec<String>,
    #[serde(rename = "cfmlExtensions")]
    pub cfml_extensions: Vec<String>,
    /// How many requests may run at once through the CFML/static handler.
    /// Over the cap a request waits briefly for a slot and is then shed with
    /// `503` + `Retry-After: 1` rather than queued without bound. `0` =
    /// 4 × the machine's available CPU cores. WebSocket connections and
    /// `cfthread` bodies are not requests and are not counted.
    #[serde(rename = "maxConcurrentRequests")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub max_concurrent_requests: u32,
    /// Browser origins (globs, e.g. `https://*.example.com`) allowed to open a
    /// WebSocket or socket.io connection besides the server's own origin and
    /// localhost. A connection carries the visitor's session cookie, so a
    /// foreign page must not be able to open one (cross-site WebSocket
    /// hijacking). Clients that send no `Origin` (non-browser) are unaffected.
    #[serde(rename = "websocketAllowedOrigins")]
    pub websocket_allowed_origins: Vec<String>,
    /// Addresses or CIDR ranges allowed to reach the engine's own admin
    /// endpoints (`/__rustcfml/profiler`, the Prometheus metrics path). They
    /// expose template paths, timings and request names, and used to answer
    /// anyone. Loopback by default; add a scraper's address to serve metrics
    /// to it. A request a proxy forwarded (`X-Forwarded-For` etc.) is refused,
    /// since behind a same-host proxy every client is 127.0.0.1. Empty =
    /// anywhere (only sensible when something else authenticates the path).
    #[serde(rename = "adminAllowedIPs")]
    pub admin_allowed_ips: Vec<String>,
    /// Peers (addresses or CIDR ranges) whose `X-Forwarded-Proto` is
    /// believed. The header decides `cgi.https` and the auto-`Secure` cookie
    /// flag; from anyone else it is dropped, so a client cannot claim HTTPS
    /// for itself. Default: loopback and the private ranges, where a
    /// TLS-terminating proxy normally sits. `[]` = trust nobody.
    #[serde(rename = "trustedProxies")]
    pub trusted_proxies: Vec<String>,
    /// Host names this server answers to (`Host` header, port ignored,
    /// case-insensitive; `*.example.com` matches subdomains). Any other host
    /// gets 400, so a forged `Host` cannot poison absolute URLs an application
    /// builds from `cgi.server_name` (password-reset links, redirects). Empty
    /// = any host (the default).
    #[serde(rename = "allowedHosts")]
    pub allowed_hosts: Vec<String>,
    /// Most WebSocket connections (raw `/ws/` channels) open at once,
    /// server-wide. Over the cap an upgrade is refused with 503. `0` = no cap.
    #[serde(rename = "maxWebSocketConnections")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub max_websocket_connections: u32,
    /// Most WebSocket connections one client address may hold. `0` = no cap.
    #[serde(rename = "maxWebSocketConnectionsPerIP")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub max_websocket_connections_per_ip: u32,
    /// Largest WebSocket message (and frame) accepted, in bytes. The
    /// transport's own default was 64 MiB per message.
    /// Also stop a request that overruns `requestTimeout` while it is in a
    /// CPU-bound loop (checked at loop back-edges). Off by default: Lucee only
    /// interrupts at blocking calls, so a spinning loop runs to completion
    /// there. Turn on to stop a runaway or hostile loop from holding a worker.
    #[serde(rename = "requestTimeoutStopsLoops")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub request_timeout_stops_loops: bool,
    #[serde(rename = "maxWebSocketMessageSize")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub max_websocket_message_size: u64,
    /// Bytes. `0` = unlimited. Defaults to 200 MB to match the Lucee/CommandBox
    /// reference (its default post-entity limit), which real uploaders assume:
    /// Preside's chunked asset uploader slices at exactly 10 MiB per request, so
    /// the old 10 MB default rejected every full chunk by a few hundred bytes of
    /// multipart envelope. Exceeding this now returns 413 rather than silently
    /// emptying the body.
    #[serde(rename = "maxRequestBodySize")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub max_request_body_size: u64,
    /// Parts per `multipart/form-data` body. `0` = unlimited. The body-size cap
    /// alone lets one request carry hundreds of thousands of near-empty parts,
    /// each of which costs a form key or an upload temp file, so the part
    /// count is capped on its own; 1000 is far above any real form. Exceeding
    /// this returns 413, as the body-size cap does.
    #[serde(rename = "maxMultipartParts")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub max_multipart_parts: u32,
    /// Seconds. `0` = no timeout.
    #[serde(rename = "requestTimeout")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub request_timeout: u32,
    /// Seconds a connection may take to deliver a complete request header
    /// block before the server closes it. `0` = no limit. Bounds the
    /// slowloris shape (a header line trickled in forever); a client that
    /// has not finished its headers has nothing a `408` could be sent to, so
    /// the connection is simply closed.
    #[serde(rename = "headerReadTimeout")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub header_read_timeout: u32,
    /// Seconds a request may take to deliver its whole body, measured from
    /// the moment the server starts reading it. `0` = no limit. Covers both
    /// the streamed multipart path and the buffered body: a body that stops
    /// short of its `Content-Length` is answered `408` and the connection
    /// closed. Also the slack added to `requestTimeout` for the whole-request
    /// deadline: a request can never outlive `requestTimeout +
    /// bodyReadTimeout` once `requestTimeout` is set.
    #[serde(rename = "bodyReadTimeout")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub body_read_timeout: u32,
    #[serde(deserialize_with = "de_lenient_bool")]
    pub http2: bool,
    /// Front-controller fallback: run a configured template for URLs that
    /// resolve to no file, instead of returning 404.
    pub fallback: FallbackCfg,
}

impl Default for ServerCfg {
    fn default() -> Self {
        Self {
            // All interfaces. This documents what the server has always
            // actually done — the listener hardcoded `0.0.0.0` and never read
            // this key, so a `127.0.0.1` default here was a promise the engine
            // did not keep. The key IS now honoured (see the TCP listener in
            // `rustcfml-cli`), so set it to "127.0.0.1" to restrict the server
            // to this machine.
            host: "0.0.0.0".into(),
            webroot: String::new(),
            welcome_files: vec!["index.cfm".into(), "index.htm".into(), "index.html".into()],
            cfml_extensions: vec!["cfm".into(), "cfc".into()],
            max_concurrent_requests: 0,
            websocket_allowed_origins: Vec::new(),
            admin_allowed_ips: vec!["127.0.0.1".into(), "::1".into()],
            trusted_proxies: vec![
                "127.0.0.1".into(),
                "::1".into(),
                "10.0.0.0/8".into(),
                "172.16.0.0/12".into(),
                "192.168.0.0/16".into(),
                "fc00::/7".into(),
            ],
            allowed_hosts: Vec::new(),
            max_websocket_connections: 10_000,
            max_websocket_connections_per_ip: 256,
            max_websocket_message_size: 4 * 1024 * 1024,
            request_timeout_stops_loops: false,
            max_request_body_size: 200 * 1024 * 1024,
            max_multipart_parts: 1000,
            request_timeout: 0,
            header_read_timeout: 30,
            body_read_timeout: 60,
            http2: false,
            fallback: FallbackCfg::default(),
        }
    }
}

/// Front-controller fallback routing. When `template` is non-empty, any URL
/// that resolves to no file (would otherwise 404) is dispatched to that
/// web-root-relative CFML template, with the original path exposed in the URL
/// scope under `route_param` and the original query string preserved.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct FallbackCfg {
    /// Web-root-relative CFML template to run for unresolved URLs. Empty = off.
    pub template: String,
    /// URL var name that receives the original (unresolved) path.
    #[serde(rename = "routeParam")]
    pub route_param: String,
}

impl Default for FallbackCfg {
    fn default() -> Self {
        Self {
            template: String::new(),
            route_param: "route".into(),
        }
    }
}

// ─────────────────────────────────────────────
// Runtime
// ─────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct RuntimeCfg {
    #[serde(rename = "nullSupport")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub null_support: bool,
    #[serde(rename = "dotNotationUpperCase")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub dot_notation_upper_case: bool,
    pub locale: String,
    pub timezone: String,
    /// Sub-second precision new dates keep: `millisecond` (default, Lucee's),
    /// `microsecond` or `nanosecond` (GH #479). `this.datePrecision` overrides.
    #[serde(rename = "datePrecision")]
    pub date_precision: String,
    #[serde(rename = "whitespaceCompressionEnabled")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub whitespace_compression_enabled: bool,
    #[serde(rename = "trustedCache")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub trusted_cache: bool,
    /// When true (**the default**), `server.coldfusion.productname` reports
    /// `"Lucee"`. RustCFML targets the Lucee dialect and advertises
    /// `server.lucee`, and frameworks (ColdBox's mapping-helper selection,
    /// Wheels' engine gate, Preside) branch specifically on `productname` /
    /// the Lucee identity — so RustCFML identifies as Lucee out of the box and
    /// those Lucee code paths are taken with zero configuration. Set
    /// `reportAsLucee: false` to **opt out** and report `"RustCFML"` instead.
    /// `server.lucee.versionName` stays `"RustCFML"` regardless, so engine
    /// self-identification (`isRustCFML()`-style checks) is unaffected either way.
    #[serde(rename = "reportAsLucee")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub report_as_lucee: bool,
    /// `"days,hours,minutes,seconds"`.
    /// How long a resolved file-existence answer (`fileExists`,
    /// `directoryExists`, and the engine's own template/helper probing) may be
    /// reused: `"application"` (**the default**) or `"request"`.
    ///
    /// Sized on live Preside: 15 of every 16 warm existence probes re-ask a
    /// question already answered, and 14 of those 15 repeats cross a request
    /// boundary — so `"request"` leaves nearly all of it on the table. It exists
    /// because `"application"` carries a staleness trade-off that `"request"`
    /// does not: an answer can survive a change made by a *different process*
    /// (RustCFML's own writes always invalidate). Only ever consulted in
    /// `--production`; dev serve mode and the CLI are always request-scoped, so a
    /// file created or deleted outside the engine is picked up on the next
    /// request. Application-lifetime caching was closed in v0.598.0.
    #[serde(rename = "existenceCacheScope")]
    pub existence_cache_scope: String,
    /// How many distinct compiled regex patterns the engine keeps hot
    /// (**default 1024**). Every regex BIF (`reFind`, `reReplace`, `reMatch`,
    /// …) compiles its pattern once and reuses it from this cache; a pattern
    /// set larger than the cache recompiles on every call (~60 µs instead of
    /// ~0.6 µs). Raise it for an application whose working set is bigger — a
    /// router that tests every route pattern in order needs one entry per
    /// route (GH #462). Each entry can hold a few hundred KB in the worst
    /// case, so this is a memory ceiling as much as a speed knob.
    #[serde(rename = "regexCacheSize")]
    pub regex_cache_size: usize,
    #[serde(rename = "applicationTimeout")]
    pub application_timeout: String,
    #[serde(rename = "sessionTimeout")]
    pub session_timeout: String,
    #[serde(rename = "clientTimeout")]
    pub client_timeout: String,
}

impl Default for RuntimeCfg {
    fn default() -> Self {
        Self {
            null_support: false,
            dot_notation_upper_case: true,
            locale: String::new(),
            timezone: String::new(),
            date_precision: String::new(),
            whitespace_compression_enabled: false,
            trusted_cache: false,
            // Report as Lucee by default (opt out with `reportAsLucee: false`).
            report_as_lucee: true,
            existence_cache_scope: "application".into(),
            regex_cache_size: 1024,
            application_timeout: "1,0,0,0".into(),
            session_timeout: "0,0,30,0".into(),
            client_timeout: "7,0,0,0".into(),
        }
    }
}

impl RuntimeCfg {
    /// Convert a `"d,h,m,s"` timeout string to total seconds. Returns `None`
    /// on parse failure so callers can fall back to a hard-coded default.
    pub fn parse_timeout_seconds(spec: &str) -> Option<u64> {
        let mut parts = spec.split(',').map(str::trim).map(str::parse::<u64>);
        let d = parts.next()?.ok()?;
        let h = parts.next()?.ok()?;
        let m = parts.next()?.ok()?;
        let s = parts.next()?.ok()?;
        Some(d * 86_400 + h * 3_600 + m * 60 + s)
    }
}

// ─────────────────────────────────────────────
// Session reaper
// ─────────────────────────────────────────────

/// Background session-expiry reaper settings (serve mode only). The reaper
/// drains expired sessions off the request path on a timer, so a normal
/// request pays ~zero expiry cost and idle servers still evict expired data.
/// `onSessionEnd` itself fires opportunistically on the next request for the
/// owning application (cleanup-only delivery — see docs/known-issues.md).
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct SessionCfg {
    /// Reaper tick in seconds. `0` disables the background reaper entirely
    /// (read-path exactness + native store TTL still apply).
    #[serde(rename = "reapIntervalSecs")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub reap_interval_secs: u64,
    /// When true, sleep until the next session's expiry instant (capped at
    /// `reapIntervalSecs`) instead of waking on the fixed interval. Only stores
    /// that can compute the next expiry cheaply benefit; others fall back to
    /// the fixed tick.
    #[serde(rename = "reapAdaptive")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub reap_adaptive: bool,
    /// Maximum number of pending `onSessionEnd` deliveries buffered per
    /// application between requests. Beyond this the oldest are dropped (with a
    /// log line) so a never-revisited application cannot leak memory.
    #[serde(rename = "reapBatchMax")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub reap_batch_max: usize,
}

impl Default for SessionCfg {
    fn default() -> Self {
        Self {
            reap_interval_secs: 60,
            reap_adaptive: false,
            reap_batch_max: 1000,
        }
    }
}

// ─────────────────────────────────────────────
// Upload temp-file reaper
// ─────────────────────────────────────────────

/// Background sweep of uploaded-file temp files (serve mode only, GH #386).
///
/// A request's upload temp files are deleted when it ends. The exception is a
/// request that started background work (`cfthread`, `runAsync`, an executor
/// task), which may still be reading `tempFilePath`: its files are left for
/// this reaper, which deletes this process's files older than `maxAgeSecs`,
/// and files left by a process that is no longer running whatever their age.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct UploadsCfg {
    /// Reaper tick in seconds. `0` disables the reaper (request-end deletion
    /// and exit cleanup still apply).
    #[serde(rename = "reapIntervalSecs")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub reap_interval_secs: u64,
    /// Age in seconds after which one of this process's upload temp files is
    /// deleted. `0` disables the age rule; dead-process files are still swept.
    #[serde(rename = "maxAgeSecs")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub max_age_secs: u64,
}

impl Default for UploadsCfg {
    fn default() -> Self {
        Self {
            reap_interval_secs: 300,
            max_age_secs: 3600,
        }
    }
}

// ─────────────────────────────────────────────
// Datasources
// ─────────────────────────────────────────────

#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct DatasourceCfg {
    /// Native driver id (`mysql`, `postgresql`, `mssql`, `sqlite`, …). Also
    /// accepts the Lucee/ACF `type` and `dbdriver` keys as aliases, so a
    /// standard `this.datasources` / `.cfconfig.json` entry declared the Lucee
    /// way (`{ type: "MySQL", … }`) resolves to the right driver.
    #[serde(alias = "type", alias = "dbdriver")]
    pub driver: String,
    /// JDBC driver class name (e.g. `com.mysql.cj.jdbc.Driver`). Used as a
    /// fallback when `driver`/`type` is absent.
    #[serde(default)]
    pub class: String,
    pub host: String,
    pub port: String,
    pub database: String,
    pub username: String,
    pub password: String,
    #[serde(rename = "connectionString")]
    pub connection_string: String,
    #[serde(rename = "connectionLimit")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub connection_limit: i32,
    #[serde(rename = "connectionTimeout")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub connection_timeout: u32,
    #[serde(rename = "idleTimeout")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub idle_timeout: u32,
    pub timezone: String,
    #[serde(deserialize_with = "de_lenient_bool")]
    pub default: bool,
}

/// Percent-encode a URL userinfo component (user or password): everything but
/// RFC 3986 unreserved characters.
fn percent_encode_userinfo(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Insert `creds` (`user:pass@`, already encoded, or empty) after the `://` of a
/// connection URL whose authority has no credentials. URLs without `://` (a
/// SQLite path, `jdbc:sqlite:`) and URLs that already name a user are returned
/// unchanged.
fn with_url_credentials(url: &str, creds: &str) -> String {
    if creds.is_empty() || url.to_ascii_lowercase().contains("sqlite") {
        return url.to_string();
    }
    let Some(i) = url.find("://") else { return url.to_string() };
    let rest = &url[i + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if rest[..authority_end].contains('@') {
        return url.to_string();
    }
    format!("{}{}{}", &url[..i + 3], creds, rest)
}

/// Translate a SQL Server JDBC URL into the `mssql://` form the native driver
/// reads, or `None` when `cs` is not one. Handles both drivers Lucee/ACF/BoxLang
/// apps declare:
///
/// - Microsoft: `jdbc:sqlserver://host[\instance][:port][;databaseName=db][;prop=v]…`
/// - jTDS:      `jdbc:jtds:sqlserver://host[:port][/db][;prop=v]…`
///
/// Credentials come from the datasource's `username`/`password` (how Lucee
/// passes them), else from `user`/`password` properties in the URL. `encrypt`
/// and `trustServerCertificate` carry over; other properties (timeouts, pool
/// hints, `applicationIntent`, …) have no native equivalent and are dropped.
pub fn jdbc_sqlserver_url(cs: &str, username: &str, password: &str) -> Option<String> {
    const MICROSOFT: &str = "jdbc:sqlserver://";
    const JTDS: &str = "jdbc:jtds:sqlserver://";
    const DEFAULT_PORT: &str = "1433";
    const DEFAULT_DATABASE: &str = "master";
    let (rest, jtds) = if let Some(rest) = strip_prefix_ignore_case(cs, MICROSOFT) {
        (rest, false)
    } else {
        (strip_prefix_ignore_case(cs, JTDS)?, true)
    };
    let mut parts = rest.split(';');
    let server = parts.next().unwrap_or_default();
    let mut props: Vec<(String, String)> = Vec::new();
    for p in parts {
        if let Some((k, v)) = p.split_once('=') {
            props.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let prop = |name: &str| props.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    // jTDS puts the database in the path; Microsoft in `databaseName`.
    let (server, path_db) = match (jtds, server.split_once('/')) {
        (true, Some((s, db))) => (s, Some(db.to_string())),
        _ => (server, None),
    };
    // `host\instance[:port]` names an instance. An explicit port wins, as in
    // the JDBC driver. Without one, the JDBC driver asks the SQL Browser
    // service for the instance's port; the native driver cannot, so the
    // instance name is carried through and refused at connect time with that
    // explanation, rather than silently connecting to the default instance.
    let (server, instance) = match server.split_once('\\') {
        Some((h, rest)) => match rest.split_once(':') {
            Some((inst, p)) => (format!("{h}:{p}"), Some(inst.to_string())),
            None => (h.to_string(), Some(rest.to_string())),
        },
        None => (server.to_string(), None),
    };
    let explicit_port = server.contains(':');
    let (host, port) = server.split_once(':').unwrap_or((server.as_str(), DEFAULT_PORT));
    let database = prop("databasename")
        .or_else(|| prop("database"))
        .or(path_db)
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| DEFAULT_DATABASE.to_string());
    let user = if username.is_empty() { prop("user").unwrap_or_default() } else { username.to_string() };
    let pass = if password.is_empty() { prop("password").unwrap_or_default() } else { password.to_string() };
    let mut query: Vec<String> = Vec::new();
    if jtds {
        // jTDS encrypts only when asked (`ssl=`), and never validates unless
        // told to authenticate: off (the default) and `request` → the login
        // only; `require` → encrypted, certificate not checked;
        // `authenticate` → encrypted and validated.
        match prop("ssl").map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("require") => query.push("trustServerCertificate=true".into()),
            Some("authenticate") => {}
            _ => query.push("encrypt=false".into()),
        }
    } else {
        for key in ["encrypt", "trustservercertificate"] {
            if let Some(v) = prop(key) {
                let name = if key == "encrypt" { "encrypt" } else { "trustServerCertificate" };
                query.push(format!("{name}={v}"));
            }
        }
    }
    if let Some(inst) = instance.filter(|i| !i.is_empty() && !explicit_port) {
        query.push(format!("instanceName={inst}"));
    }
    let query = if query.is_empty() { String::new() } else { format!("?{}", query.join("&")) };
    // The URL's credentials are percent-decoded when parsed, so encode them.
    Some(format!(
        "mssql://{}:{}@{}:{}/{}{}",
        percent_encode_userinfo(&user),
        percent_encode_userinfo(&pass),
        host,
        port,
        database,
        query
    ))
}

/// `s` without `prefix`, compared ASCII case-insensitively.
fn strip_prefix_ignore_case<'s>(s: &'s str, prefix: &str) -> Option<&'s str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &s[prefix.len()..])
}

impl DatasourceCfg {
    /// Build from a CFML datasource struct (`this.datasources` entry or an
    /// inline `datasource={...}`), read through a case-insensitive `get` that
    /// returns "" for a missing key. `driver` is RustCFML's own key; `type` and
    /// `dbdriver` are the Lucee/ACF spellings.
    pub fn from_cfml_struct(get: impl Fn(&str) -> String) -> Self {
        let mut ds = DatasourceCfg::default();
        ds.driver = [get("driver"), get("type"), get("dbdriver")]
            .into_iter()
            .find(|d| !d.is_empty())
            .unwrap_or_default();
        ds.class = get("class");
        ds.host = get("host");
        ds.port = get("port");
        ds.database = get("database");
        ds.username = get("username");
        ds.password = get("password");
        ds.connection_string = get("connectionString");
        ds
    }

    /// Build a connection string that the cfml-stdlib query driver layer can
    /// consume. Honors `connectionString` verbatim when provided; otherwise
    /// synthesises a URL from `driver` + host/port/database/credentials.
    /// Returns `None` for an unsupported / unrecognised driver.
    pub fn connection_url(&self) -> Option<String> {
        let driver = self.canonical_driver();
        // Every network driver's URL is percent-decoded when parsed (the SQL
        // Server one by the stdlib), so a credential containing `@`, `:`, `/`,
        // `?`, `#` or `%` must be encoded.
        let encode = matches!(
            driver.as_str(),
            "mysql" | "mariadb" | "postgresql" | "postgres" | "mssql" | "sqlserver"
        );
        let enc = |v: &str| if encode { percent_encode_userinfo(v) } else { v.to_string() };
        let creds = if self.username.is_empty() && self.password.is_empty() {
            String::new()
        } else if self.password.is_empty() {
            format!("{}@", enc(&self.username))
        } else {
            format!("{}:{}@", enc(&self.username), enc(&self.password))
        };
        if !self.connection_string.is_empty() {
            // SQL Server JDBC URLs (Microsoft's and jTDS) use a `;`-delimited
            // syntax the native driver does not read: translate them.
            if let Some(url) = jdbc_sqlserver_url(&self.connection_string, &self.username, &self.password) {
                return Some(url);
            }
            // Lucee authenticates a JDBC `connectionString` with the separate
            // `username`/`password` keys. Put them into a URL that carries no
            // credentials of its own; one that does is left alone.
            return Some(with_url_credentials(&self.connection_string, &creds));
        }
        let port = if self.port.is_empty() {
            String::new()
        } else {
            format!(":{}", self.port)
        };
        match driver.as_str() {
            "mysql" | "mariadb" => {
                // Lucee's pool keys travel on the URL; the stdlib strips them
                // before the driver sees it. `idleTimeout` is minutes there.
                let mut params: Vec<String> = Vec::new();
                if self.connection_limit > 0 {
                    params.push(format!("pool_max={}", self.connection_limit));
                }
                if self.idle_timeout > 0 {
                    params.push(format!("idle_timeout={}", u64::from(self.idle_timeout) * 60));
                }
                let query = if params.is_empty() { String::new() } else { format!("?{}", params.join("&")) };
                Some(format!("mysql://{}{}{}/{}{}", creds, self.host, port, self.database, query))
            }
            "postgresql" | "postgres" => Some(format!(
                "postgresql://{}{}{}/{}",
                creds, self.host, port, self.database
            )),
            "mssql" | "sqlserver" => Some(format!(
                "mssql://{}{}{}/{}",
                creds, self.host, port, self.database
            )),
            "sqlite" => Some(format!("sqlite://{}", self.database)),
            _ => None,
        }
    }

    /// Like [`connection_url`](Self::connection_url) but resolves a RELATIVE
    /// SQLite file path against `base_dir` (the directory of the `.cfconfig.json`
    /// that declared this datasource). Without this a relative `database`/
    /// `connectionString` path is handed to SQLite verbatim and resolved against
    /// the process working directory — which on a desktop launch is typically
    /// the user's home, so the DB silently lands in the wrong place. Absolute
    /// paths, `:memory:`, and non-SQLite drivers are returned unchanged.
    pub fn connection_url_anchored(&self, base_dir: Option<&std::path::Path>) -> Option<String> {
        let url = self.connection_url()?;
        let Some(base) = base_dir else { return Some(url) };
        if self.canonical_driver() != "sqlite" {
            return Some(url);
        }
        // Peel the SQLite path out of whichever URL form connection_url produced.
        let (prefix, raw) = if let Some(p) = url.strip_prefix("sqlite://") {
            ("sqlite://", p)
        } else if let Some(p) = url.strip_prefix("jdbc:sqlite:") {
            ("jdbc:sqlite:", p)
        } else if !url.contains("://") && !url.starts_with("jdbc:") {
            ("", url.as_str()) // bare path (parse_datasource routes it to SQLite)
        } else {
            return Some(url);
        };
        let path = std::path::Path::new(raw);
        // Leave in-memory / already-absolute / empty targets alone.
        if raw.is_empty() || raw.starts_with(':') || raw.contains("mode=memory") || path.is_absolute()
        {
            return Some(url);
        }
        let abs = base.join(path);
        Some(format!("{}{}", prefix, abs.display()))
    }

    /// Resolve the canonical lowercase driver id from the `driver` key (also
    /// aliased from Lucee's `type`/`dbdriver`) or, failing that, a JDBC `class`
    /// name. Lucee/ACF apps declare drivers as `type:"MySQL"` or via the JDBC
    /// driver class; both normalise to the same ids the URL builder understands.
    /// Is this driver one the engine itself implements?
    ///
    /// An extension-supplied kind must be routed to its extension BEFORE the
    /// connection-string shortcut in [`Self::connection_url`], which returns a
    /// URL for ANY datasource that declares one and so would hand `driver =
    /// "duckdb"` to the bundled drivers. There the URL is unrecognised, falls
    /// through the catch-all, and is opened as a SQLite file literally named
    /// after the connection string — a datasource that appears to work (the
    /// engine answers `select 1`) and is the wrong database.
    pub fn is_bundled_driver(&self) -> bool {
        matches!(
            self.canonical_driver().as_str(),
            "mysql" | "mariadb" | "postgresql" | "postgres" | "mssql" | "sqlserver" | "sqlite"
        )
    }

    pub fn canonical_driver(&self) -> String {
        let raw = if !self.driver.is_empty() {
            &self.driver
        } else {
            &self.class
        };
        let lc = raw.trim().to_ascii_lowercase();
        match lc.as_str() {
            // JDBC driver class names (cfconfig `class` / Lucee `class`).
            "com.mysql.cj.jdbc.driver" | "com.mysql.jdbc.driver" => "mysql".to_string(),
            "org.mariadb.jdbc.driver" => "mariadb".to_string(),
            "org.postgresql.driver" => "postgresql".to_string(),
            "com.microsoft.sqlserver.jdbc.sqlserverdriver"
            | "net.sourceforge.jtds.jdbc.driver" => "mssql".to_string(),
            "org.sqlite.jdbc" => "sqlite".to_string(),
            // Otherwise treat it as a driver id / Lucee `type` (e.g. "MySQL",
            // "PostgreSQL", "MSSQL") — the URL builder match handles the rest.
            other => other.to_string(),
        }
    }
}

// ─────────────────────────────────────────────
// Mail
// ─────────────────────────────────────────────

#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct MailServerCfg {
    pub smtp: String,
    #[serde(deserialize_with = "de_lenient_num")]
    pub port: u16,
    pub username: String,
    pub password: String,
    #[serde(deserialize_with = "de_lenient_bool")]
    pub tls: bool,
    #[serde(deserialize_with = "de_lenient_bool")]
    pub ssl: bool,
    #[serde(deserialize_with = "de_lenient_num")]
    pub timeout: u32,
}

// ─────────────────────────────────────────────
// Caches
// ─────────────────────────────────────────────

#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct CacheCfg {
    /// RustCFML / BoxLang-style provider name: "memory", "memcached", "cluster".
    pub provider: String,
    /// Lucee-style Java class name (e.g. "org.lucee.extension.io.cache.memcache.MemCacheRaw").
    /// When non-empty and `provider` is empty, the class is mapped to the equivalent provider.
    pub class: String,
    /// Must be `true` for the cache to be eligible for session/client storage.
    /// Lucee requires this flag explicitly; RustCFML emits a warning when it is
    /// absent but does not refuse to use the cache.
    #[serde(deserialize_with = "de_lenient_bool")]
    pub storage: bool,
    /// Lucee-style flat property map (all values are strings). Used when a
    /// `.cfconfig.json` was exported from Lucee — the Memcached extension stores
    /// connection details here rather than in `properties`.
    pub custom: IndexMap<String, String>,
    pub properties: CacheProperties,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct CacheProperties {
    // Generic cache settings
    #[serde(rename = "maxObjects")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub max_objects: u64,
    #[serde(rename = "defaultTimeout")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub default_timeout: u64,
    #[serde(rename = "evictionPolicy")]
    pub eviction_policy: String,

    // memcached provider
    /// Memcached server addresses, e.g. ["localhost:11211"]
    pub servers: Vec<String>,
    /// Key prefix prepended to every session ID stored in Memcached.
    /// Defaults to "rustcfml:sess:".
    #[serde(rename = "keyPrefix")]
    pub key_prefix: String,

    // datasource provider (SQL-backed session storage)
    /// Name of a configured datasource (see top-level `datasources`) that backs
    /// session storage. Resolved through the same registry cfquery/queryExecute
    /// use. When `sessionStorage` names a datasource directly (no cache entry),
    /// this is filled in automatically.
    pub datasource: String,
    /// Table name for the datasource provider. Defaults to "cf_session_data".
    /// Auto-created (`CREATE TABLE IF NOT EXISTS`) on first use.
    pub table: String,

    // cluster provider (memberlist + CRDT)
    /// UDP/QUIC address this node binds for cluster gossip. Default "0.0.0.0:7946".
    #[serde(rename = "listenAddr")]
    pub listen_addr: String,
    /// Public address advertised to other cluster members (required when
    /// `listenAddr` binds 0.0.0.0). Leave empty to use `listenAddr`.
    #[serde(rename = "advertiseAddr")]
    pub advertise_addr: String,
    /// Seed node addresses used to bootstrap cluster membership.
    /// Legacy: when `discovery` is not specified but `seeds` is non-empty,
    /// behaves as `discovery.method = "static"`.
    pub seeds: Vec<String>,
    /// Stable human-readable node name. Defaults to hostname:listenPort.
    #[serde(rename = "nodeName")]
    pub node_name: String,
    /// Shared cluster key: base64 of 16, 24 or 32 random bytes (AES-128/192/
    /// 256-GCM). Every member must have the same key. Gossip, state sync and
    /// application messages are encrypted and authenticated with it; a peer
    /// without it can neither read the session documents nor inject any.
    /// REQUIRED unless `listenAddr` is a loopback address — without it the
    /// cluster refuses to start. Generate one with `openssl rand -base64 32`.
    #[serde(rename = "secretKey")]
    pub secret_key: String,
    /// Peer discovery strategy. When absent, falls back to static seeds
    /// (see `seeds`) for backwards compatibility.
    pub discovery: Discovery,
}

/// Cluster-peer discovery configuration.
///
/// `method` selects one of:
/// - `"static"`  — use `seeds` from the parent properties (or `seeds` here)
/// - `"dns"`     — resolve `name` to A/AAAA records every `interval`
/// - `"multicast"` — broadcast self on `group:port` every `interval`
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Discovery {
    /// "static" | "dns" | "multicast". Empty falls back to "static".
    pub method: String,

    // dns + static
    /// DNS name to resolve, or for static an inline seed list (via `seeds`).
    pub name: String,
    /// Port to attach to addresses returned by DNS resolution.
    /// Defaults to the cluster listen port.
    #[serde(deserialize_with = "de_lenient_num")]
    pub port: u16,
    /// Optional explicit seed list (overrides parent `seeds` when set).
    pub seeds: Vec<String>,

    // multicast
    /// IPv4 multicast group, e.g. "239.255.42.42". Admin-scoped (239/8) recommended.
    pub group: String,

    // kubernetes
    /// Namespace whose pods to list. Defaults to the pod's own namespace (the
    /// service-account `namespace` file).
    pub namespace: String,
    /// Kubernetes label selector for the peer pods, e.g. `app=myproject`.
    #[serde(rename = "labelSelector")]
    pub label_selector: String,
    /// API server base URL. Defaults to the in-cluster service
    /// (`https://$KUBERNETES_SERVICE_HOST:$KUBERNETES_SERVICE_PORT`).
    #[serde(rename = "apiServer")]
    pub api_server: String,

    // shared
    /// Refresh interval in seconds. Default 10s for dns, 5s for multicast.
    #[serde(rename = "intervalSecs")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub interval_secs: u64,
}

impl Default for Discovery {
    fn default() -> Self {
        Self {
            method: String::new(),
            name: String::new(),
            port: 0,
            seeds: Vec::new(),
            group: "239.255.42.42".into(),
            namespace: String::new(),
            label_selector: String::new(),
            api_server: String::new(),
            interval_secs: 0,
        }
    }
}

impl Default for CacheProperties {
    fn default() -> Self {
        Self {
            max_objects: 1000,
            default_timeout: 3600,
            eviction_policy: "LRU".into(),
            servers: Vec::new(),
            key_prefix: "rustcfml:sess:".into(),
            datasource: String::new(),
            table: String::new(),
            listen_addr: "0.0.0.0:7946".into(),
            advertise_addr: String::new(),
            seeds: Vec::new(),
            node_name: String::new(),
            secret_key: String::new(),
            discovery: Discovery::default(),
        }
    }
}

// ─────────────────────────────────────────────
// Logging
// ─────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct LoggingCfg {
    /// Where `<cflog file="x">` / `writeLog()` write `x.log`, and where the
    /// engine's own logs go. Empty = `<webroot>/logs` in serve mode, `./logs`
    /// under the CLI (Lucee's equivalent is the server context's `logs/`).
    #[serde(rename = "logsDirectory")]
    pub logs_directory: String,
    /// Level filter for the **engine's** own (Rust) log output.
    pub level: String,
    pub format: String,
    /// Per-logger overrides. Applies both to engine log targets and to CFML log
    /// names — `{"loggers": {"myapp": {"level": "warn"}}}` silences
    /// `<cflog file="myapp" type="information">`. `off`/`none` mutes entirely.
    pub loggers: IndexMap<String, LoggerCfg>,
    /// Default threshold for CFML log names with no `loggers` entry. Empty =
    /// `trace`, i.e. log everything — which is what Lucee does for an ad-hoc
    /// `file=` logger it has no configuration for.
    #[serde(rename = "cfmlLevel")]
    pub cfml_level: String,
    /// Rotate a log file once it would exceed this many bytes (0 = never).
    /// Default 10485760, matching log4j2's rolling-appender default.
    #[serde(rename = "maxFileSize")]
    pub max_file_size: u64,
    /// Rotated generations to keep (`myapp.1.log` … `myapp.N.log`). Default 10.
    #[serde(rename = "maxFiles")]
    pub max_files: u32,
    /// Also echo every CFML log line to stderr. Default false (Lucee does not
    /// echo to the console); `true` restores the pre-file-logging behaviour.
    #[serde(rename = "echoToStderr")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub echo_to_stderr: bool,
    /// Flush after each line — log4j2's `immediateFlush`, default `true`, and
    /// what makes `tail -f` on a log file work. `false` batches lines until the
    /// request ends: cheaper for a chatty logger, but a line stays invisible
    /// until its request completes.
    #[serde(rename = "flushEachLine")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub flush_each_line: bool,
}

impl Default for LoggingCfg {
    fn default() -> Self {
        Self {
            logs_directory: String::new(),
            level: "warn".into(),
            format: "text".into(),
            loggers: IndexMap::new(),
            cfml_level: String::new(),
            max_file_size: 10 * 1024 * 1024,
            max_files: 10,
            echo_to_stderr: false,
            flush_each_line: true,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct LoggerCfg {
    pub level: String,
    pub appender: String,
}

// ─────────────────────────────────────────────
// Debugging
// ─────────────────────────────────────────────

/// Classic CF debug output (the footer/panel). Modelled on Lucee 6/7's
/// `debugging` block so a `.cfconfig.json` authored for Lucee is drop-in
/// compatible, with two RustCFML enhancements: a fully configurable URL trigger
/// (param name *and* value) and reverse-proxy-aware client-IP resolution.
///
/// `enabled` is the master switch (off by default). The footer renders only
/// when all four activation gates pass: enabled, viewer-allowed (IP whitelist
/// OR URL trigger), not suppressed by `<cfsetting showDebugOutput="false">`,
/// and the response is renderable HTML. See `docs/observability-*.md`.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct DebuggingCfg {
    /// Master switch (Lucee `debuggingEnabled`). Set `true` and restrict
    /// `showFromIPs` to run live in production with no leakage to other visitors.
    #[serde(deserialize_with = "de_lenient_bool")]
    pub enabled: bool,
    /// The security gate: only these client IPs (and the URL trigger) see the
    /// footer. Honoured in production too. Exact-match for stage 1; CIDR ranges
    /// are a documented follow-up.
    #[serde(rename = "showFromIPs", alias = "showfromips")]
    pub show_from_ips: Vec<String>,
    /// Reverse-proxy client-IP resolution. `false` (default) uses the socket
    /// peer; `true` trusts `X-Forwarded-For` / `X-Real-IP` (the documented
    /// foot-gun — only safe when your edge overwrites the header on ingress).
    #[serde(rename = "trustForwardedFor")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub trust_forwarded_for: bool,
    /// RustCFML enhancement — a configurable URL trigger (Lucee core matches by
    /// IP only). Both the param NAME and required value are configurable, so a
    /// secret `?myhiddenvar=s3cr3t` can gate the footer (security-by-obscurity).
    #[serde(rename = "urlTrigger")]
    pub url_trigger: UrlTriggerCfg,
    /// `modern` (default) | `classic` | `simple` | `comment` | `none`.
    pub template: String,
    /// Slow-row red-highlight threshold in ms (Adobe/Lucee universal default 250).
    #[serde(rename = "highlightMs")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub highlight_ms: u64,
    /// Rolling per-section row cap (≈ Lucee `debugMaxRecordsLogged`).
    #[serde(rename = "maxRecords")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub max_records: usize,
    /// The seven Lucee section toggles + the scope-dump selection.
    pub fields: DebugFieldsCfg,

    // ── Error-page settings (pre-existing; unrelated to the footer) ──
    #[serde(rename = "errorTemplate")]
    pub error_template: String,
    #[serde(rename = "errorStatusCode")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub error_status_code: bool,
    #[serde(rename = "showExecutionTime")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub show_execution_time: bool,
}

impl Default for DebuggingCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            show_from_ips: vec!["127.0.0.1".into(), "::1".into()],
            trust_forwarded_for: false,
            url_trigger: UrlTriggerCfg::default(),
            template: "modern".into(),
            highlight_ms: 250,
            max_records: 10,
            fields: DebugFieldsCfg::default(),
            error_template: String::new(),
            error_status_code: true,
            show_execution_time: false,
        }
    }
}

/// Configurable URL trigger for the debug footer (RustCFML enhancement).
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct UrlTriggerCfg {
    #[serde(deserialize_with = "de_lenient_bool")]
    pub enabled: bool,
    /// The URL/form variable NAME (default `debug`). Rename for obscurity.
    pub param: String,
    /// Required value (default `true`). Set an unguessable secret to gate by it;
    /// empty = presence-only (refused when `production_mode` is on).
    pub value: String,
}

impl Default for UrlTriggerCfg {
    /// OFF by default. It used to be on with the guessable `?debug=true`, and
    /// gate 2 is "IP allowed OR trigger matched" — so on any server with
    /// `debugging.enabled`, every visitor could open the footer (template
    /// paths, scopes, SQL) whatever `showFromIPs` said. Turning it on is now a
    /// deliberate act, and production additionally refuses the default value.
    fn default() -> Self {
        Self {
            enabled: false,
            param: "debug".into(),
            value: "true".into(),
        }
    }
}

/// Lucee's seven section toggles plus the scope-dump selection.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct DebugFieldsCfg {
    #[serde(deserialize_with = "de_lenient_bool")]
    pub database: bool,
    #[serde(deserialize_with = "de_lenient_bool")]
    pub exception: bool,
    #[serde(deserialize_with = "de_lenient_bool")]
    pub tracing: bool,
    #[serde(deserialize_with = "de_lenient_bool")]
    pub timer: bool,
    #[serde(rename = "implicitAccess")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub implicit_access: bool,
    #[serde(rename = "queryUsage")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub query_usage: bool,
    #[serde(deserialize_with = "de_lenient_bool")]
    pub dump: bool,
    /// Which scopes the scope-dump renders. Never `variables`/`local`.
    pub scopes: Vec<String>,
}

impl Default for DebugFieldsCfg {
    fn default() -> Self {
        Self {
            database: true,
            exception: true,
            tracing: true,
            timer: true,
            implicit_access: false,
            query_usage: false,
            dump: true,
            scopes: vec!["url".into(), "form".into(), "cgi".into()],
        }
    }
}

// ─────────────────────────────────────────────
// Observability (profiler / OTel / DAP) — RustCFML-native
// ─────────────────────────────────────────────

/// The RustCFML-native observability subsystems. `enabled` is the master switch;
/// each subsystem also has its own `enabled` flag so they can be armed
/// independently. All default off — zero cost until explicitly turned on.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct ObservabilityCfg {
    /// Master switch for the observability subsystems (default off).
    #[serde(deserialize_with = "de_lenient_bool")]
    pub enabled: bool,
    /// Threshold-gated cooperative sampling profiler (Phase 2).
    pub profiler: ProfilerCfg,
    /// OpenTelemetry traces + RED metrics (Phase 3).
    pub otel: OtelCfg,
    /// Prometheus RED metrics on their own — no tracer, no collector.
    pub metrics: MetricsCfg,
}

impl Default for ObservabilityCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            profiler: ProfilerCfg::default(),
            otel: OtelCfg::default(),
            metrics: MetricsCfg::default(),
        }
    }
}

/// `observability.metrics` — the Prometheus RED metrics (request rate, errors,
/// duration; DB query count and duration) WITHOUT OpenTelemetry tracing: no
/// tracer, no OTLP exporter, no per-function span hook. Off by default. (With
/// `otel.enabled`, metrics are also on, governed by `otel.metrics`; this block's
/// path wins when both are set.)
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct MetricsCfg {
    #[serde(deserialize_with = "de_lenient_bool")]
    pub enabled: bool,
    /// Path Prometheus scrapes for the text exposition.
    #[serde(rename = "prometheusPath")]
    pub prometheus_path: String,
    /// Also emit the engine's memory, collector time and CPU load under the
    /// names the Prometheus JMX exporter gives the JVM's
    /// (`java_lang_Memory_HeapMemoryUsage_used`,
    /// `java_lang_GarbageCollector_CollectionTime`,
    /// `java_lang_OperatingSystem_ProcessCpuLoad`), so a dashboard built for a
    /// Lucee container keeps working unchanged. Off by default.
    #[serde(rename = "jvmCompatibility", deserialize_with = "de_lenient_bool")]
    pub jvm_compatibility: bool,
}

impl Default for MetricsCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            prometheus_path: "/__rustcfml/metrics".into(),
            jvm_compatibility: false,
        }
    }
}

/// OpenTelemetry configuration. Distributed traces export over OTLP (HTTP/
/// protobuf); RED metrics are exposed on a native Prometheus scrape endpoint.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct OtelCfg {
    /// Arm OpenTelemetry (default off).
    #[serde(deserialize_with = "de_lenient_bool")]
    pub enabled: bool,
    /// OTLP collector base endpoint (HTTP). The signal path (`/v1/traces`) is
    /// appended by the exporter. Default the OTLP/HTTP port 4318 on localhost.
    pub endpoint: String,
    /// `http/protobuf` (default) or `http/json`.
    pub protocol: String,
    /// `service.name` resource attribute.
    #[serde(rename = "serviceName")]
    pub service_name: String,
    /// Head sampling ratio (0.0–1.0). Applied as `ParentBased(TraceIdRatioBased)`
    /// so a sampled inbound `traceparent` is always continued.
    #[serde(rename = "sampleRatio")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub sample_ratio: f64,
    /// Only user functions at or below this call depth get a span (bounds
    /// spans-per-request). Queries and the request root are always spanned.
    #[serde(rename = "spanDepthCap")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub span_depth_cap: usize,
    /// Component/method name globs that may be spanned (`*` = all within the cap).
    #[serde(rename = "spanAllowList")]
    pub span_allow_list: Vec<String>,
    /// OTLP export timeout (ms).
    #[serde(rename = "timeoutMs")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub timeout_ms: u64,
    /// RED metrics settings.
    pub metrics: OtelMetricsCfg,
    /// Put each query's SQL text on its span (`db.query.text`). SQL built by
    /// `#…#` interpolation carries its literal values — personal data,
    /// tokens — into the trace backend; turn this off to send only the
    /// operation, datasource and row count.
    #[serde(rename = "captureSql")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub capture_sql: bool,
}

impl Default for OtelCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: "http://localhost:4318".into(),
            protocol: "http/protobuf".into(),
            service_name: "rustcfml".into(),
            sample_ratio: 0.05,
            span_depth_cap: 3,
            span_allow_list: vec!["*".into()],
            timeout_ms: 30000,
            metrics: OtelMetricsCfg::default(),
            capture_sql: true,
        }
    }
}

/// RED metrics export. Metrics are exposed on a native Prometheus scrape
/// endpoint (the `opentelemetry-prometheus` bridge lags the core line, so the
/// standalone `prometheus` crate backs this instead — OTLP metric *push* is a
/// documented follow-up; traces still push over OTLP).
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct OtelMetricsCfg {
    #[serde(deserialize_with = "de_lenient_bool")]
    pub enabled: bool,
    /// Path Prometheus scrapes for the RED metrics text exposition.
    #[serde(rename = "prometheusPath")]
    pub prometheus_path: String,
}

impl Default for OtelMetricsCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            prometheus_path: "/__rustcfml/metrics".into(),
        }
    }
}

/// Threshold-gated cooperative sampling profiler. When a request runs longer
/// than `thresholdMs`, a watchdog thread asks the request's own VM to snapshot
/// its CFML call stack every `intervalMs`, up to `maxSamples`. Fast requests
/// pay nothing (one relaxed atomic load per source line, always false).
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct ProfilerCfg {
    /// Arm the profiler (default off). When off, the VM never installs a profile
    /// handle and the per-line check compiles to a `None` branch.
    #[serde(deserialize_with = "de_lenient_bool")]
    pub enabled: bool,
    /// Only requests slower than this begin sampling (ms).
    #[serde(rename = "thresholdMs")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub threshold_ms: u64,
    /// Sampling cadence once armed (ms).
    #[serde(rename = "intervalMs")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub interval_ms: u64,
    /// Hard cap on samples per request (bounds memory on a runaway request).
    #[serde(rename = "maxSamples")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub max_samples: u32,
    /// How often the watchdog scans in-flight requests (ms).
    #[serde(rename = "watchdogTickMs")]
    #[serde(deserialize_with = "de_lenient_num")]
    pub watchdog_tick_ms: u64,
}

impl Default for ProfilerCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_ms: 3000,
            interval_ms: 200,
            max_samples: 500,
            watchdog_tick_ms: 50,
        }
    }
}

// ─────────────────────────────────────────────
// Coverage
// ─────────────────────────────────────────────

/// `coverage` — `{ "enabled": true }` instruments every file the process
/// compiles and exposes the lucee-coverage provider (`Coverage.start()` /
/// `stop()` and the `/luceecoverage` component TestBox drives). The
/// `RUSTCFML_COVERAGE` environment variable also enables it, and names a report.
#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct CoverageCfg {
    #[serde(deserialize_with = "de_lenient_bool")]
    pub enabled: bool,
}

// ─────────────────────────────────────────────
// Security
// ─────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct SecurityCfg {
    #[serde(deserialize_with = "de_lenient_bool")]
    pub sandbox: bool,
    #[serde(rename = "disallowedFunctions")]
    pub disallowed_functions: Vec<String>,
    #[serde(rename = "disallowedImports")]
    pub disallowed_imports: Vec<String>,
    /// Extensions (`.rcx`, native code) a sandboxed process may still load, by
    /// declared name. With `sandbox` on and nothing listed here, no extension
    /// loads. Server-level only: extensions load once per process.
    #[serde(rename = "sandboxAllowExtensions")]
    pub sandbox_allow_extensions: Vec<String>,
    #[serde(rename = "blockedPaths")]
    pub blocked_paths: Vec<String>,
    #[serde(rename = "csrfEnabled")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub csrf_enabled: bool,
    #[serde(rename = "secureJSON")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub secure_json: bool,
    #[serde(rename = "secureJSONPrefix")]
    pub secure_json_prefix: String,
    /// Give the session a new id when `<cfloginuser>` authenticates it (the
    /// `sessionRotate()` an application would otherwise call itself). Off by
    /// default, as on Lucee.
    #[serde(rename = "rotateSessionOnLogin")]
    #[serde(deserialize_with = "de_lenient_bool")]
    pub rotate_session_on_login: bool,
}

impl Default for SecurityCfg {
    fn default() -> Self {
        Self {
            sandbox: false,
            disallowed_functions: Vec::new(),
            disallowed_imports: Vec::new(),
            sandbox_allow_extensions: Vec::new(),
            blocked_paths: vec![
                "*.cfm.bak".into(),
                "*.cfm~".into(),
                "Application.cfc".into(),
                "*.config.cfm".into(),
            ],
            csrf_enabled: true,
            secure_json: false,
            secure_json_prefix: "//".into(),
            rotate_session_on_login: false,
        }
    }
}

// ─────────────────────────────────────────────
// URL rewriting
// ─────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct UrlRewritingCfg {
    #[serde(rename = "configFile")]
    pub config_file: String,
    #[serde(deserialize_with = "de_lenient_bool")]
    pub enabled: bool,
}

impl Default for UrlRewritingCfg {
    fn default() -> Self {
        Self {
            config_file: "urlrewrite.xml".into(),
            enabled: true,
        }
    }
}

// ─────────────────────────────────────────────
// Env expansion
// ─────────────────────────────────────────────

impl RustCfmlConfig {
    /// Walk every string field and expand `${VAR:default}` placeholders
    /// in place. Called automatically after parse.
    pub fn expand_env(&mut self) {
        // server
        expand(&mut self.server.host);
        expand(&mut self.server.webroot);
        for s in &mut self.server.welcome_files {
            expand(s);
        }
        for s in &mut self.server.cfml_extensions {
            expand(s);
        }
        // runtime
        expand(&mut self.runtime.locale);
        expand(&mut self.runtime.timezone);
        expand(&mut self.runtime.application_timeout);
        expand(&mut self.runtime.session_timeout);
        expand(&mut self.runtime.client_timeout);
        // datasources
        for ds in self.datasources.values_mut() {
            expand(&mut ds.driver);
            expand(&mut ds.host);
            expand(&mut ds.port);
            expand(&mut ds.database);
            expand(&mut ds.username);
            expand(&mut ds.password);
            expand(&mut ds.connection_string);
            expand(&mut ds.timezone);
        }
        // mappings: keys are virtual paths (rarely templated), values are physical
        let new_mappings: IndexMap<String, String> = self
            .mappings
            .iter()
            .map(|(k, v)| (k.clone(), expand_env_vars(v)))
            .collect();
        self.mappings = new_mappings;
        // custom tag paths
        for s in &mut self.custom_tag_paths {
            expand(s);
        }
        // mail
        for m in &mut self.mail_servers {
            expand(&mut m.smtp);
            expand(&mut m.username);
            expand(&mut m.password);
        }
        // caches
        for c in self.caches.values_mut() {
            expand(&mut c.provider);
            expand(&mut c.class);
            for v in c.custom.values_mut() {
                expand(v);
            }
            expand(&mut c.properties.eviction_policy);
        }
        expand(&mut self.session_storage);
        // Cluster addressing is where `${POD_IP}` / `${KUBE_NAMESPACE}` belong.
        let cluster_props = self
            .caches
            .values_mut()
            .map(|c| &mut c.properties)
            .chain(self.cluster.as_mut());
        for p in cluster_props {
            expand(&mut p.listen_addr);
            expand(&mut p.advertise_addr);
            expand(&mut p.node_name);
            expand(&mut p.secret_key);
            for seed in p.seeds.iter_mut() {
                expand(seed);
            }
            let d = &mut p.discovery;
            expand(&mut d.method);
            expand(&mut d.name);
            expand(&mut d.group);
            expand(&mut d.namespace);
            expand(&mut d.label_selector);
            expand(&mut d.api_server);
            for seed in d.seeds.iter_mut() {
                expand(seed);
            }
        }
        // logging
        expand(&mut self.logging.logs_directory);
        expand(&mut self.logging.level);
        expand(&mut self.logging.format);
        expand(&mut self.logging.cfml_level);
        for l in self.logging.loggers.values_mut() {
            expand(&mut l.level);
            expand(&mut l.appender);
        }
        // debugging
        expand(&mut self.debugging.error_template);
        expand(&mut self.debugging.template);
        expand(&mut self.debugging.url_trigger.param);
        expand(&mut self.debugging.url_trigger.value);
        for s in &mut self.debugging.show_from_ips {
            expand(s);
        }
        // security
        for s in &mut self.security.disallowed_functions {
            expand(s);
        }
        for s in &mut self.security.disallowed_imports {
            expand(s);
        }
        for s in &mut self.security.blocked_paths {
            expand(s);
        }
        expand(&mut self.security.secure_json_prefix);
        // url rewriting
        expand(&mut self.url_rewriting.config_file);
    }
}

fn expand(s: &mut String) {
    if s.contains("${") {
        *s = expand_env_vars(s);
    }
}

// ─────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────

/// MCP server settings (`"mcp"` in `.cfconfig.json`).
///
/// The defaults are deliberately closed: an MCP endpoint is a remote-control
/// surface for the application, so it answers only to this machine until told
/// otherwise, and `secured` handlers stay unreachable until tokens exist to
/// authenticate against.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct McpCfg {
    #[serde(deserialize_with = "de_lenient_bool")]
    pub enabled: bool,
    /// Bearer tokens that may call this server. Accepts a bare string, an
    /// array of strings, or an array of objects carrying roles and per-token
    /// tool filters — the shapes an existing `bx-mcp` config uses.
    #[serde(rename = "authToken", alias = "authTokens", deserialize_with = "de_mcp_tokens")]
    pub auth_tokens: Vec<McpToken>,
    /// Callers allowed by address. Individual addresses or CIDR ranges; an
    /// empty list means "any address", which is only sensible behind a proxy
    /// that authenticates for you.
    #[serde(rename = "allowedIPs")]
    pub allowed_ips: Vec<String>,
    /// Browser origins allowed to reach the endpoint. Localhost is always
    /// permitted (a request from the same machine is not the DNS-rebinding
    /// threat the check exists for); anything else must be listed.
    #[serde(rename = "corsAllowedOrigins")]
    pub cors_allowed_origins: Vec<String>,
    /// Glob allow-list applied to tool names for every caller. `["*"]` = all.
    #[serde(rename = "includedTools")]
    pub included_tools: Vec<String>,
    /// Glob deny-list, applied after the allow-list.
    #[serde(rename = "excludedTools")]
    pub excluded_tools: Vec<String>,
    /// Roles granted to a caller on the **stdio** transport, which has no
    /// tokens: the client is a subprocess the user launched themselves. Empty
    /// by default — such a caller is authenticated (so a bare `secured` works)
    /// but holds no named role, so `secured="admin"` still has to be granted
    /// deliberately rather than by virtue of running the binary.
    #[serde(rename = "stdioRoles")]
    pub stdio_roles: Vec<String>,
    /// A CFC (dotted name relative to the web root, or a path) whose
    /// `authenticate( token, headers, transport )` resolves a bearer
    /// credential the static `authToken` list does not know. It returns the
    /// caller's identity struct, or null / throws to refuse. Static tokens are
    /// tried first.
    pub authenticate: String,
    /// stdio: the environment variable holding the credential this process
    /// presents, so a launched subprocess can be *someone* rather than only
    /// `stdioRoles`. Resolved once at startup, like an HTTP bearer token.
    #[serde(rename = "stdioTokenEnv")]
    pub stdio_token_env: String,
    /// Tool filters keyed by OAuth scope. A caller whose identity carries
    /// `scopes` sees the union of what its scopes include.
    pub scopes: IndexMap<String, McpScope>,
    /// OAuth 2.1 resource-server settings: when present, the engine serves
    /// `/.well-known/oauth-protected-resource` and points 401 challenges at it.
    pub oauth: McpOAuth,
}

/// Tool filters granted by one OAuth scope.
#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct McpScope {
    #[serde(rename = "includedTools")]
    pub included_tools: Vec<String>,
    #[serde(rename = "excludedTools")]
    pub excluded_tools: Vec<String>,
}

/// Protected-resource metadata (RFC 9728) for an MCP endpoint.
#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct McpOAuth {
    /// The resource identifier. Derived from the request's host and path when
    /// empty.
    pub resource: String,
    /// Authorization servers a client may obtain tokens from. Configuring at
    /// least one is what switches the metadata endpoint on.
    #[serde(rename = "authorizationServers", alias = "authorization_servers")]
    pub authorization_servers: Vec<String>,
    #[serde(rename = "scopesSupported", alias = "scopes_supported")]
    pub scopes_supported: Vec<String>,
    /// Any further metadata fields, served as written.
    pub metadata: serde_json::Map<String, serde_json::Value>,
}

impl McpOAuth {
    /// True when the resource-server seams are switched on.
    pub fn enabled(&self) -> bool {
        !self.authorization_servers.is_empty()
    }
}

/// App-wide markdown defaults. Safe by default: raw HTML is dropped and
/// dangerous URL schemes are blanked unless `unsafe` is set. BoxLang's
/// `bx-markdown` passes raw HTML through; set `unsafe: true` to match it.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct MarkdownCfg {
    /// GitHub Flavored Markdown: tables, strikethrough, task lists, autolinks.
    #[serde(deserialize_with = "de_lenient_bool")]
    pub gfm: bool,
    #[serde(deserialize_with = "de_lenient_bool")]
    pub footnotes: bool,
    /// Recognise a leading `---` front matter block and keep it out of the body.
    #[serde(rename = "frontMatter", deserialize_with = "de_lenient_bool")]
    pub front_matter: bool,
    #[serde(rename = "unsafe", deserialize_with = "de_lenient_bool")]
    pub unsafe_html: bool,
    /// With `unsafe` off, show raw HTML as text instead of dropping it.
    #[serde(rename = "escapeHtml", deserialize_with = "de_lenient_bool")]
    pub escape_html: bool,
    /// Heading ids and anchor links (BoxLang `anchorLinks`).
    #[serde(deserialize_with = "de_lenient_bool")]
    pub anchors: bool,
    #[serde(rename = "hardBreaks", deserialize_with = "de_lenient_bool")]
    pub hard_breaks: bool,
    /// `class` attribute on rendered `<table>` elements (BoxLang uses `"table"`).
    #[serde(rename = "tableClass")]
    pub table_class: String,
}

impl Default for MarkdownCfg {
    fn default() -> Self {
        Self {
            gfm: true,
            footnotes: false,
            front_matter: true,
            unsafe_html: false,
            escape_html: false,
            anchors: false,
            hard_breaks: false,
            table_class: String::new(),
        }
    }
}

impl Default for McpCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            auth_tokens: Vec::new(),
            allowed_ips: vec!["127.0.0.1".into(), "::1".into()],
            cors_allowed_origins: Vec::new(),
            included_tools: vec!["*".into()],
            excluded_tools: Vec::new(),
            stdio_roles: Vec::new(),
            authenticate: String::new(),
            stdio_token_env: String::new(),
            scopes: IndexMap::new(),
            oauth: McpOAuth::default(),
        }
    }
}

/// One bearer token and what it may do.
#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct McpToken {
    pub token: String,
    /// Roles this token carries, matched by a handler's `secured="a,b"`.
    pub roles: Vec<String>,
    #[serde(rename = "includedTools")]
    pub included_tools: Vec<String>,
    #[serde(rename = "excludedTools")]
    pub excluded_tools: Vec<String>,
}

/// A remote MCP server declared under `mcpServers`.
#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct McpServerRef {
    /// stdio: the executable to launch.
    pub command: String,
    /// stdio: its arguments, as a client config writes them.
    pub args: Vec<String>,
    /// stdio: extra environment for the child.
    pub env: IndexMap<String, String>,
    /// http: the endpoint. Its presence is what selects the HTTP transport.
    pub url: String,
    /// http: headers sent with every request (an Authorization, typically).
    pub headers: IndexMap<String, String>,
    /// Seconds to wait for a response. `0` uses the default.
    #[serde(deserialize_with = "de_lenient_num")]
    pub timeout: u32,
}

/// Accept `"authToken": "secret"`, `["a", "b"]`, or the object form
/// `[{ "token": "a", "roles": ["admin"] }]`.
///
/// Being lenient here is worth the code: a token list is the one setting
/// somebody will paste from another engine's config, and rejecting the whole
/// file over its shape would lock them out of their own server.
fn de_mcp_tokens<'de, D>(d: D) -> Result<Vec<McpToken>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;
    let value = serde_json::Value::deserialize(d)?;
    let one = |s: &str| McpToken { token: s.to_string(), ..Default::default() };
    Ok(match value {
        serde_json::Value::Null => Vec::new(),
        serde_json::Value::String(s) if s.is_empty() => Vec::new(),
        serde_json::Value::String(s) => vec![one(&s)],
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    serde_json::Value::String(s) if !s.is_empty() => out.push(one(&s)),
                    serde_json::Value::String(_) => {}
                    other => out.push(
                        serde_json::from_value(other).map_err(D::Error::custom)?,
                    ),
                }
            }
            out
        }
        other => vec![serde_json::from_value(other).map_err(D::Error::custom)?],
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn sandbox_refuses_every_extension_that_is_not_allowed_by_name() {
        let mut cfg = ExtensionsCfg::default();
        assert!(cfg.allows("pdf"), "without sandbox mode nothing changes");
        cfg.sandbox = true;
        assert!(!cfg.allows("pdf"), "sandbox mode with an empty allow list loads none");
        cfg.sandbox_allow = vec!["PDF".into()];
        assert!(cfg.allows("pdf"), "the allow list matches by declared name, case-insensitively");
        assert!(!cfg.allows("chart"));
        cfg.disabled = vec!["pdf".into()];
        assert!(!cfg.allows("pdf"), "`disabled` still wins over the sandbox allow list");
        cfg.disabled.clear();
        cfg.enabled = vec!["chart".into()];
        assert!(!cfg.allows("pdf"), "`enabled` still narrows the allow list");
    }

    #[test]
    fn the_sandbox_allow_list_is_read_from_the_security_section() {
        let cfg: RustCfmlConfig =
            serde_json::from_str(r#"{"security": {"sandbox": true, "sandboxAllowExtensions": ["pdf"]}}"#).unwrap();
        assert!(cfg.security.sandbox);
        assert_eq!(cfg.security.sandbox_allow_extensions, vec!["pdf".to_string()]);
    }

    #[test]
    fn connection_string_takes_separate_credentials() {
        let mut ds = DatasourceCfg::default();
        ds.class = "com.mysql.cj.jdbc.Driver".into();
        ds.connection_string = "jdbc:mysql://db:3306/app?useSSL=false".into();
        ds.username = "root".into();
        ds.password = "p@ss:w/rd#1".into();
        assert_eq!(
            ds.connection_url().unwrap(),
            "jdbc:mysql://root:p%40ss%3Aw%2Frd%231@db:3306/app?useSSL=false"
        );
        // A URL that already names a user keeps its own credentials.
        ds.connection_string = "mysql://other:x@db/app".into();
        assert_eq!(ds.connection_url().unwrap(), "mysql://other:x@db/app");
        // No separate credentials: unchanged.
        ds.username.clear();
        ds.password.clear();
        ds.connection_string = "jdbc:mysql://db/app".into();
        assert_eq!(ds.connection_url().unwrap(), "jdbc:mysql://db/app");
        // SQLite paths never take credentials.
        ds.username = "u".into();
        ds.connection_string = "jdbc:sqlite:/tmp/a.db".into();
        assert_eq!(ds.connection_url().unwrap(), "jdbc:sqlite:/tmp/a.db");
    }

    #[test]
    fn synthesised_mysql_url_encodes_credentials() {
        let mut ds = DatasourceCfg::default();
        ds.driver = "mysql".into();
        ds.host = "h".into();
        ds.database = "d".into();
        ds.username = "u".into();
        ds.password = "a@b".into();
        assert_eq!(ds.connection_url().unwrap(), "mysql://u:a%40b@h/d");
    }

    use super::*;

    #[test]
    fn empty_object_uses_defaults() {
        let cfg: RustCfmlConfig = serde_json::from_str("{}").unwrap();
        // All interfaces — the listener has always bound 0.0.0.0. The old
        // "127.0.0.1" default described behaviour the engine never had, because
        // nothing read this key; now that the listener honours it, the default
        // states what actually happens.
        assert_eq!(cfg.server.host, "0.0.0.0");
        assert_eq!(cfg.runtime.session_timeout, "0,0,30,0");
        assert!(cfg.security.csrf_enabled);
        assert!(cfg.url_rewriting.enabled);
    }

    #[test]
    fn sqlite_relative_path_anchors_to_config_dir() {
        // A relative SQLite `database` path resolves against the config dir, not
        // the process cwd (GH-reported: DB silently landed in ~ on macOS).
        let json = r#"{ "datasources": { "app": { "driver": "sqlite", "database": "app.db" } } }"#;
        let cfg: RustCfmlConfig = serde_json::from_str(json).unwrap();
        let ds = cfg.datasources.get("app").unwrap();
        let base = std::path::Path::new("/srv/myapp/config");
        assert_eq!(
            ds.connection_url_anchored(Some(base)).unwrap(),
            "sqlite:///srv/myapp/config/app.db"
        );
        // With no base dir, the path is left as-is.
        assert_eq!(ds.connection_url_anchored(None).unwrap(), "sqlite://app.db");
    }

    #[test]
    fn sqlite_absolute_and_memory_paths_are_untouched() {
        let base = std::path::Path::new("/srv/myapp/config");
        let abs: RustCfmlConfig = serde_json::from_str(
            r#"{ "datasources": { "a": { "driver": "sqlite", "database": "/data/app.db" } } }"#,
        )
        .unwrap();
        assert_eq!(
            abs.datasources.get("a").unwrap().connection_url_anchored(Some(base)).unwrap(),
            "sqlite:///data/app.db"
        );
        let mem: RustCfmlConfig = serde_json::from_str(
            r#"{ "datasources": { "m": { "class": "org.sqlite.JDBC", "connectionString": "jdbc:sqlite::memory:" } } }"#,
        )
        .unwrap();
        assert_eq!(
            mem.datasources.get("m").unwrap().connection_url_anchored(Some(base)).unwrap(),
            "jdbc:sqlite::memory:"
        );
    }

    #[test]
    fn non_sqlite_driver_is_not_anchored() {
        let json = r#"{ "datasources": { "db": { "driver": "mysql", "host": "127.0.0.1", "port": "3306", "database": "app" } } }"#;
        let cfg: RustCfmlConfig = serde_json::from_str(json).unwrap();
        let base = std::path::Path::new("/srv/myapp/config");
        assert_eq!(
            cfg.datasources.get("db").unwrap().connection_url_anchored(Some(base)).unwrap(),
            "mysql://127.0.0.1:3306/app"
        );
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let json = r#"{
            "server": {"host": "0.0.0.0", "port": 9000, "luceeOnlyKey": 42},
            "extensions": [{"id": "lucee-thing"}],
            "adminPassword": "secret"
        }"#;
        let cfg: RustCfmlConfig = serde_json::from_str(json).unwrap();
        // `port` is intentionally not a schema field — it is silently ignored,
        // like any other unknown key.
        assert_eq!(cfg.server.host, "0.0.0.0"); // known key still parses
    }

    #[test]
    fn lucee_string_booleans_are_accepted() {
        // Lucee/CommandBox `.cfconfig.json` exports write booleans as strings.
        // A ColdBox HMVC template ships a cache block with `"storage":"true"` /
        // `"readOnly":"false"` — the strict `bool` field used to reject the file.
        let json = r#"{
            "caches": {
                "coldbox": { "storage": "true", "class": "lucee.runtime.cache.ram.RamCache" }
            },
            "security": { "csrfEnabled": "false" },
            "urlRewriting": { "enabled": "yes" }
        }"#;
        let cfg: RustCfmlConfig = serde_json::from_str(json).unwrap();
        assert!(cfg.caches.get("coldbox").expect("cache").storage);
        assert!(!cfg.security.csrf_enabled);
        assert!(cfg.url_rewriting.enabled);
    }

    #[test]
    fn lucee_string_numbers_are_accepted() {
        // Same export quirk for numeric fields: a datasource block written the
        // Lucee way carries `"connectionLimit":"100"` / `"port":"3306"` etc.
        let json = r#"{
            "datasources": {
                "myDSN": {
                    "driver": "mysql",
                    "port": "3306",
                    "connectionLimit": "100",
                    "connectionTimeout": "1",
                    "database": "mydb"
                }
            }
        }"#;
        let cfg: RustCfmlConfig = serde_json::from_str(json).unwrap();
        let ds = cfg.datasources.get("myDSN").expect("missing dsn");
        assert_eq!(ds.port, "3306");
        assert_eq!(ds.connection_limit, 100);
        assert_eq!(ds.connection_timeout, 1);
        // An empty numeric string falls back to the type default rather than erroring.
        let json2 = r#"{ "datasources": { "d": { "connectionTimeout": "" } } }"#;
        let cfg2: RustCfmlConfig = serde_json::from_str(json2).unwrap();
        assert_eq!(cfg2.datasources.get("d").unwrap().connection_timeout, 0);
    }

    #[test]
    fn datasource_parses() {
        let json = r#"{
            "datasources": {
                "myDSN": {
                    "driver": "mysql",
                    "host": "localhost",
                    "port": "3306",
                    "database": "mydb",
                    "default": true
                }
            }
        }"#;
        let cfg: RustCfmlConfig = serde_json::from_str(json).unwrap();
        let ds = cfg.datasources.get("myDSN").expect("missing dsn");
        assert_eq!(ds.driver, "mysql");
        assert!(ds.default);
    }

    #[test]
    fn datasource_lucee_type_key_is_accepted_as_driver_alias() {
        // GitHub #173: Lucee/ACF/Preside declare datasources with `type` rather
        // than RustCFML's `driver`. It must alias onto `driver`.
        let json = r#"{
            "datasources": {
                "ds": {
                    "type": "MySQL",
                    "host": "127.0.0.1",
                    "port": "3309",
                    "database": "preside_test",
                    "username": "root",
                    "password": "password"
                }
            }
        }"#;
        let cfg: RustCfmlConfig = serde_json::from_str(json).unwrap();
        let ds = cfg.datasources.get("ds").unwrap();
        assert_eq!(ds.driver, "MySQL");
        assert_eq!(ds.canonical_driver(), "mysql");
        assert_eq!(
            ds.connection_url().unwrap(),
            "mysql://root:password@127.0.0.1:3309/preside_test"
        );
    }

    #[test]
    fn datasource_dbdriver_alias_and_jdbc_class_normalise() {
        // `dbdriver` is another Lucee alias for the driver id.
        let mut ds = DatasourceCfg::default();
        ds.driver = "PostgreSQL".into();
        assert_eq!(ds.canonical_driver(), "postgresql");

        // A JDBC `class` name resolves when no driver/type is given.
        let json = r#"{
            "datasources": { "ds": { "class": "com.mysql.cj.jdbc.Driver", "database": "x" } }
        }"#;
        let cfg: RustCfmlConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.datasources.get("ds").unwrap().canonical_driver(), "mysql");
    }

    #[test]
    fn timeout_parser_handles_typical_inputs() {
        assert_eq!(RuntimeCfg::parse_timeout_seconds("0,0,30,0"), Some(1800));
        assert_eq!(RuntimeCfg::parse_timeout_seconds("1,0,0,0"), Some(86_400));
        assert_eq!(RuntimeCfg::parse_timeout_seconds("0, 1, 0, 0"), Some(3600));
        assert_eq!(RuntimeCfg::parse_timeout_seconds("bad"), None);
        assert_eq!(RuntimeCfg::parse_timeout_seconds("1,2,3"), None);
    }

    #[test]
    fn datasource_connection_url_mysql() {
        let mut ds = DatasourceCfg::default();
        ds.driver = "mysql".into();
        ds.host = "db.example.com".into();
        ds.port = "3306".into();
        ds.database = "app".into();
        ds.username = "u".into();
        ds.password = "p".into();
        assert_eq!(
            ds.connection_url().unwrap(),
            "mysql://u:p@db.example.com:3306/app"
        );
    }

    #[test]
    fn datasource_connection_url_sqlite_path() {
        let mut ds = DatasourceCfg::default();
        ds.driver = "sqlite".into();
        ds.database = "./data/dev.db".into();
        assert_eq!(ds.connection_url().unwrap(), "sqlite://./data/dev.db");
    }

    #[test]
    fn datasource_connection_url_passthrough() {
        let mut ds = DatasourceCfg::default();
        ds.driver = "mysql".into();
        ds.connection_string = "mysql://override/db".into();
        assert_eq!(ds.connection_url().unwrap(), "mysql://override/db");
    }

    #[test]
    fn datasource_connection_url_unknown_driver() {
        let mut ds = DatasourceCfg::default();
        ds.driver = "h2".into();
        assert!(ds.connection_url().is_none());
    }

    #[test]
    fn env_expansion_runs_after_parse() {
        std::env::set_var("RUSTCFML_TEST_HOST_VAL", "db.internal");
        std::env::set_var("RUSTCFML_TEST_USER_VAL", "app");
        let json = r#"{
            "datasources": {
                "x": {
                    "driver": "mysql",
                    "host": "${RUSTCFML_TEST_HOST_VAL}",
                    "database": "${RUSTCFML_MISSING_DB:fallback_db}",
                    "username": "${env.RUSTCFML_TEST_USER_VAL}"
                }
            }
        }"#;
        let mut cfg: RustCfmlConfig = serde_json::from_str(json).unwrap();
        cfg.expand_env();
        let ds = cfg.datasources.get("x").unwrap();
        assert_eq!(ds.host, "db.internal");
        assert_eq!(ds.database, "fallback_db");
        // Legacy `env.` prefix from pre-v0.548 configs still resolves.
        assert_eq!(ds.username, "app");
        std::env::remove_var("RUSTCFML_TEST_HOST_VAL");
        std::env::remove_var("RUSTCFML_TEST_USER_VAL");
    }

    #[test]
    fn an_extension_driver_is_not_a_bundled_one_however_it_is_configured() {
        // `connection_url` returns a URL for ANY datasource carrying a
        // `connectionString`, whatever its driver. The registration order in
        // `populate_datasource_registry` relies on this predicate to offer the
        // datasource to its extension FIRST — without it, a `duckdb`
        // datasource that declared a connection string was handed to the
        // bundled drivers, fell through their catch-all and was opened as a
        // SQLite file named after the connection string. It answered
        // `select 1` and was the wrong database.
        let mut ds = DatasourceCfg::default();
        ds.driver = "duckdb".into();
        ds.connection_string = "duckdb:/data/w.duckdb?threads=4".into();
        assert!(!ds.is_bundled_driver());
        assert!(
            ds.connection_url().is_some(),
            "the connection string still produces a URL — which is the trap"
        );

        // The bundled kinds keep their own route, so an extension cannot
        // quietly take over `mysql` by declaring that kind.
        for bundled in ["mysql", "MariaDB", "postgresql", "postgres", "mssql", "sqlserver", "sqlite"] {
            let mut b = DatasourceCfg::default();
            b.driver = bundled.into();
            assert!(b.is_bundled_driver(), "{bundled} should be bundled");
        }
        // Including when named by JDBC class rather than by id.
        let mut c = DatasourceCfg::default();
        c.class = "org.postgresql.Driver".into();
        assert!(c.is_bundled_driver());
    }
}

#[cfg(test)]
mod jdbc_sqlserver_tests {
    use super::{jdbc_sqlserver_url, DatasourceCfg};

    #[test]
    fn microsoft_url_with_datasource_credentials() {
        let cs = "jdbc:sqlserver://db.example.com:1433;applicationIntent=ReadWrite;databaseName=oldiesdb;loginTimeout=15;trustServerCertificate=true;encrypt=false;SelectMethod=direct";
        assert_eq!(
            jdbc_sqlserver_url(cs, "web", "s3cr#t").as_deref(),
            Some("mssql://web:s3cr%23t@db.example.com:1433/oldiesdb?encrypt=false&trustServerCertificate=true")
        );
    }

    #[test]
    fn jtds_url_with_path_database() {
        assert_eq!(
            jdbc_sqlserver_url("jdbc:jtds:sqlserver://10.0.0.1:1433/MAS_NEW;loginTimeout=15;socketTimeout=600", "sa", "pw").as_deref(),
            Some("mssql://sa:pw@10.0.0.1:1433/MAS_NEW?encrypt=false")
        );
    }

    #[test]
    fn defaults_instance_and_url_credentials() {
        assert_eq!(
            jdbc_sqlserver_url("jdbc:sqlserver://host\\SQLEXPRESS;user=u;password=p", "", "").as_deref(),
            Some("mssql://u:p@host:1433/master?instanceName=SQLEXPRESS")
        );
        // An explicit port wins over the instance name, as in the JDBC driver.
        assert_eq!(
            jdbc_sqlserver_url("jdbc:sqlserver://host\\SQLEXPRESS:1500;databaseName=d", "u", "p").as_deref(),
            Some("mssql://u:p@host:1500/d")
        );
        assert_eq!(jdbc_sqlserver_url("jdbc:mysql://h/db", "u", "p"), None);
    }

    #[test]
    fn jtds_ssl_modes() {
        let url = |ssl: &str| jdbc_sqlserver_url(&format!("jdbc:jtds:sqlserver://h/d;ssl={ssl}"), "u", "p");
        assert_eq!(url("request").as_deref(), Some("mssql://u:p@h:1433/d?encrypt=false"));
        assert_eq!(url("require").as_deref(), Some("mssql://u:p@h:1433/d?trustServerCertificate=true"));
        assert_eq!(url("authenticate").as_deref(), Some("mssql://u:p@h:1433/d"));
    }

    #[test]
    fn lucee_style_datasource_struct_resolves() {
        let ds = DatasourceCfg {
            class: "com.microsoft.sqlserver.jdbc.SQLServerDriver".into(),
            connection_string: "jdbc:sqlserver://h:1444;databaseName=d".into(),
            username: "u".into(),
            password: "p".into(),
            ..DatasourceCfg::default()
        };
        assert_eq!(ds.connection_url().as_deref(), Some("mssql://u:p@h:1444/d"));
    }
}
