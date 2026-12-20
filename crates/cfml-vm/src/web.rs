//! HTTP → CFML scope helpers shared between the CLI serve mode and
//! cloudflare-worker hosts.
//!
//! Everything here is pure data shuffling on top of the `Vfs` trait — no
//! sockets, no Tokio, no platform syscalls beyond `std::fs::write` for
//! multipart temp files (and that one is `cfg(not(target_arch = "wasm32"))`).

use cfml_common::dynamic::{CfmlValue, ValueMap};
use cfml_common::key::Key;
use cfml_common::vfs::Vfs;
use cfml_common::vm::{CfmlError, CfmlErrorType};
use indexmap::IndexMap;
use std::path::{Path, PathBuf};

/// The fixed key names `build_web_scopes` writes on every request, built (hashed
/// and interned) once. Inserting a `Key` moves it into the map; inserting a
/// `String` hashed it, took an interner shard lock and dropped the string, ~30
/// times per request.
struct WebKeys {
    cgi: Key,
    url: Key,
    form: Key,
    cookie: Key,
    request_method: Key,
    path_info: Key,
    script_name: Key,
    query_string: Key,
    remote_addr: Key,
    remote_host: Key,
    content_type: Key,
    server_name: Key,
    server_port: Key,
    https: Key,
    server_protocol: Key,
    server_port_secure: Key,
    request_url: Key,
    empty_default_marker: Key,
    headers: Key,
    content: Key,
    method: Key,
    protocol: Key,
}

static WEB_KEYS: std::sync::LazyLock<WebKeys> = std::sync::LazyLock::new(|| WebKeys {
    cgi: Key::new("cgi"),
    url: Key::new("url"),
    form: Key::new("form"),
    cookie: Key::new("cookie"),
    request_method: Key::new("request_method"),
    path_info: Key::new("path_info"),
    script_name: Key::new("script_name"),
    query_string: Key::new("query_string"),
    remote_addr: Key::new("remote_addr"),
    remote_host: Key::new("remote_host"),
    content_type: Key::new("content_type"),
    server_name: Key::new("server_name"),
    server_port: Key::new("server_port"),
    https: Key::new("https"),
    server_protocol: Key::new("server_protocol"),
    server_port_secure: Key::new("server_port_secure"),
    request_url: Key::new("request_url"),
    empty_default_marker: Key::new(cfml_common::dynamic::EMPTY_DEFAULT_SCOPE_MARKER),
    headers: Key::new("headers"),
    content: Key::new("content"),
    method: Key::new("method"),
    protocol: Key::new("protocol"),
});

/// `name.to_lowercase() == lower_name`, without allocating for the (always, on a
/// real connection) ASCII header name.
#[inline]
fn header_is(name: &str, lower_name: &str) -> bool {
    if name.is_ascii() {
        name.eq_ignore_ascii_case(lower_name)
    } else {
        name.to_lowercase() == lower_name
    }
}

/// Per-request registry of uploaded `multipart/form-data` file parts, keyed by
/// lower-cased field name. Multiple parts under one name are kept in arrival
/// order (GH #546, #547). `form.<field>` holds only the temp path string(s);
/// `FileUpload` / `FileUploadAll` / `cffile action="upload|uploadAll"` read the
/// full metadata from here.
pub type UploadRegistry = IndexMap<String, Vec<ValueMap>>;

/// Result of resolving a URL path to a file.
#[derive(Clone, Debug)]
pub struct ResolvedFile {
    pub file_path: PathBuf,
    /// The script portion of the URL (e.g. "/index.cfm")
    pub script_name: String,
    /// Extra path info after the script (e.g. "/hello/world")
    pub path_info: String,
}

/// True when a URL path can only name something at or below the document
/// root: no `..` segment (which would climb out of it), no NUL (which would
/// truncate the OS path), no backslash (a second separator on Windows that the
/// segment split below would not see). `.` segments and empty segments
/// (`//`) are harmless and left alone.
///
/// On Windows a `:` is refused too. `doc_root.join("C:/Windows/win.ini")`
/// REPLACES the base there (a drive-qualified path is absolute), so
/// `/C:/Windows/win.ini` would be served from outside the webroot, and
/// `index.cfm::$DATA` names an NTFS stream of a file whose source would then be
/// served as static content. A colon is an ordinary filename character on Unix
/// and stays allowed there.
pub fn url_path_is_contained(url_path: &str) -> bool {
    if url_path.contains('\0') || url_path.contains('\\') {
        return false;
    }
    if cfg!(windows) && url_path.contains(':') {
        return false;
    }
    !url_path.split('/').any(|seg| seg == "..")
}

/// Resolve a URL path to a file under `doc_root` using `vfs` for existence
/// checks.
///
/// `welcome_files` are the names tried when the URL resolves to a directory.
/// `cfml_extensions` are the file extensions treated as CFML for path-info
/// matching (e.g. `/foo.cfm/bar/baz`).
pub fn resolve_file(
    doc_root: &Path,
    url_path: &str,
    vfs: &dyn Vfs,
    welcome_files: &[String],
    cfml_extensions: &[String],
) -> Option<ResolvedFile> {
    // Never resolve outside `doc_root`. The URL was joined onto the root as
    // given, so `GET /../outside/secret.txt` (sent literally — curl
    // `--path-as-is`, or any raw client) served ANY readable non-CFML file on
    // the box, in dev and `--production` alike. A `..` segment, a NUL, or a
    // backslash segment separator has no legitimate meaning in a URL path, so
    // the request is simply "no such file" (404) rather than normalised.
    if !url_path_is_contained(url_path) {
        return None;
    }
    let relative = url_path.trim_start_matches('/');

    let try_welcome_in = |dir: &Path, rel: &str| -> Option<ResolvedFile> {
        for welcome in welcome_files {
            let candidate = dir.join(welcome);
            if vfs.is_file(&candidate.to_string_lossy()) {
                let script = if rel.is_empty() {
                    format!("/{}", welcome)
                } else {
                    format!("/{}/{}", rel, welcome)
                };
                return Some(ResolvedFile {
                    file_path: candidate,
                    script_name: script,
                    path_info: String::new(),
                });
            }
        }
        None
    };

    if !relative.is_empty() {
        let candidate = doc_root.join(relative);
        if vfs.is_file(&candidate.to_string_lossy()) {
            return Some(ResolvedFile {
                file_path: candidate,
                script_name: format!("/{}", relative),
                path_info: String::new(),
            });
        }
        if let Some(rf) = try_welcome_in(&doc_root.join(relative), relative) {
            return Some(rf);
        }
        // Path-info pattern: walk up segments looking for a CFML file.
        let mut parts: Vec<&str> = relative.split('/').collect();
        while parts.len() > 1 {
            parts.pop();
            let partial = parts.join("/");
            let candidate = doc_root.join(&partial);
            if vfs.is_file(&candidate.to_string_lossy())
                && candidate
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| {
                        cfml_extensions
                            .iter()
                            .any(|ext| ext.eq_ignore_ascii_case(e))
                    })
            {
                let script_name = format!("/{}", partial);
                let path_info = url_path[script_name.len()..].to_string();
                return Some(ResolvedFile {
                    file_path: candidate,
                    script_name,
                    path_info,
                });
            }
        }
    } else if let Some(rf) = try_welcome_in(doc_root, "") {
        return Some(rf);
    }

    None
}

/// How the host is handing us the request body.
///
/// A `multipart/form-data` upload must never be materialised in memory: a host
/// with a filesystem parses it off the wire and writes each file part straight
/// to a temp file, so by the time scopes are built there is no body left to
/// pass — only the form scope it produced. Hosts without a filesystem (wasm,
/// the Cloudflare worker) still buffer, which is why both shapes exist.
pub enum RequestBody<'a> {
    /// The whole body is in memory.
    Buffered(&'a [u8]),
    /// A multipart body the host already streamed and parsed; file parts are
    /// on disk. `form` holds temp-path strings; `uploads` holds the full
    /// metadata `FileUpload` needs (GH #546, #547); `names` is every field
    /// name as the request spelt it, for `form.fieldnames`.
    StreamedForm {
        form: ValueMap,
        uploads: UploadRegistry,
        names: Vec<String>,
    },
}

impl<'a> From<&'a [u8]> for RequestBody<'a> {
    fn from(bytes: &'a [u8]) -> Self {
        RequestBody::Buffered(bytes)
    }
}

/// Does this content type name something that should be exposed to CFML as
/// text rather than as a byte array?
///
/// Ported from Lucee's `HTTPUtil.isTextMimeType` so `getHttpRequestData().content`
/// agrees with the reference engine about which bodies are strings. Lucee's
/// rule is deliberately loose — anything merely *containing* "xml", "json",
/// "rss", "atom" or "text" counts, which catches `application/soap+xml`,
/// `application/vnd.api+json` and friends without enumerating them.
pub fn is_text_mime_type(mime: &str) -> bool {
    let m = mime.trim().to_lowercase();
    m.starts_with("text")
        || m.starts_with("application/xml")
        || m.starts_with("application/atom+xml")
        || m.starts_with("application/xhtml")
        || m.starts_with("application/json")
        || m.starts_with("application/cfml")
        || m.starts_with("message")
        || m.contains("xml")
        || m.contains("json")
        || m.contains("rss")
        || m.contains("atom")
        || m.contains("text")
}

/// Build the `getHttpRequestData().content` value for a non-form request body.
///
/// This used to be `String::from_utf8_lossy(body)` for EVERY body regardless of
/// content type, which was wrong twice over: it cost a second full-size copy of
/// the body on every request that had one, and for binary input it was a
/// *lossy* copy — each invalid byte became a 3-byte U+FFFD, so the result could
/// be three times the size of the body it corrupted, and no caller could
/// recover the bytes.
///
/// Lucee's rule (`ReqRspUtil.getRequestBody`) is the parity target: a body is
/// binary unless the content type is absent, a text mime type, or
/// form-urlencoded. A binary body is handed over as `CfmlValue::Binary` so it
/// survives intact.
fn request_body_content(content_type: &str, body: &[u8]) -> CfmlValue {
    if body.is_empty() {
        return CfmlValue::string(String::new());
    }
    let is_binary = !(content_type.is_empty() || is_text_mime_type(content_type));
    if is_binary {
        CfmlValue::binary(body.to_vec())
    } else {
        CfmlValue::string(String::from_utf8_lossy(body).to_string())
    }
}

/// `cgi.server_port` the way Lucee reports it: the servlet's `getServerPort()`,
/// which is the port in the `Host` header, or the scheme's default when the
/// header has none. Behind a proxy or gateway the port the engine listens on is
/// internal, and apps that build absolute URLs from `cgi.server_port` (Preside's
/// `getSiteUrl`, ColdBox's SES base URL) would put it in every link and redirect.
/// The listening port is used only when there is no `Host` header.
fn server_port_from_host(host_header: &str, is_https: bool, listen_port: u16) -> u16 {
    let host = host_header.trim();
    if host.is_empty() {
        return listen_port;
    }
    // `[::1]:8500` — the port follows the closing bracket of an IPv6 literal.
    let after_host = match host.strip_prefix('[') {
        Some(rest) => rest.split_once(']').map(|(_, tail)| tail).unwrap_or(""),
        None => host,
    };
    let explicit = after_host
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse::<u16>().ok())
        .filter(|_| host.starts_with('[') || host.matches(':').count() == 1);
    explicit.unwrap_or(if is_https { 443 } else { 80 })
}

/// Build CGI, URL, Form, and Cookie scopes from extracted HTTP request data.
///
/// Returns `(globals, http_request_data, upload_registry)` — globals contains
/// the four scopes keyed by their lowercase names; `http_request_data` is the
/// struct exposed to CFML as `getHttpRequestData()`; `upload_registry` holds
/// per-field uploaded-file metadata for `FileUpload` / `FileUploadAll`
/// (GH #546, #547).
pub fn build_web_scopes(
    method: &str,
    headers: &[(String, String)],
    body: RequestBody<'_>,
    script_name: &str,
    path_info: &str,
    query_string: &str,
    port: u16,
    remote_addr: &str,
) -> (ValueMap, CfmlValue, UploadRegistry) {
    let wk = &*WEB_KEYS;
    // url, form, cookie, cgi (the four scopes written below)
    let mut globals = ValueMap::with_capacity(4);

    // 13 fixed keys + content_type + one `http_*` per header; sized up front so the
    // map does not regrow (and rehash) four times while it fills.
    let mut cgi = ValueMap::with_capacity(14 + headers.len());
    cgi.insert(wk.request_method.clone(), CfmlValue::string(method.to_string()));
    // `cgi.path_info` is the extra path *after* the resolved script — empty when
    // the URL maps straight to a file with nothing trailing (`/index.cfm?x=1`),
    // matching Lucee/ACF. Do NOT coerce empty to "/": frameworks distinguish the
    // two (Taffy's `parseRequest` only falls back to its `?endpoint=` param when
    // `len(cgi.path_info) == 0`; Wheels' `$cgiScope` branches on `!Len(path_info)`).
    // Verified against Lucee 7.0.4: `/x.cfm?q=1` → "", `/x.cfm/a/b` → "/a/b".
    cgi.insert(wk.path_info.clone(), CfmlValue::string(path_info.to_string()));
    cgi.insert(wk.script_name.clone(), CfmlValue::string(script_name.to_string()));
    cgi.insert(wk.query_string.clone(), CfmlValue::string(query_string.to_string()));
    cgi.insert(wk.remote_addr.clone(), CfmlValue::string(remote_addr.to_string()));
    cgi.insert(wk.remote_host.clone(), CfmlValue::string(remote_addr.to_string()));

    let mut content_type = String::new();
    let mut server_name = "127.0.0.1".to_string();
    let mut host_header = String::new();
    // The CLI server is HTTP-only and sits behind a TLS-terminating proxy, so
    // the only honest "is this request secure" signal is `X-Forwarded-Proto`.
    let mut is_https = false;
    // One scratch buffer for every `http_<name>` key, instead of the three
    // allocations (lowercase, `replace`, `format!`) each header used to cost. An
    // ASCII header name (every name hyper accepts) is lowercased byte by byte;
    // the rare non-ASCII name keeps the original `to_lowercase()` result.
    let mut key_buf = String::with_capacity(48);
    for (name, value) in headers {
        if header_is(name, "content-type") {
            content_type = value.clone();
            cgi.insert(wk.content_type.clone(), CfmlValue::string(value.clone()));
        }
        if header_is(name, "host") {
            server_name = value.split(':').next().unwrap_or(value).to_string();
            host_header = value.clone();
        }
        if header_is(name, "x-forwarded-proto") && value.eq_ignore_ascii_case("https") {
            is_https = true;
        }
        key_buf.clear();
        key_buf.push_str("http_");
        if name.is_ascii() {
            for ch in name.chars() {
                key_buf.push(if ch == '-' { '_' } else { ch.to_ascii_lowercase() });
            }
        } else {
            key_buf.push_str(&name.to_lowercase().replace('-', "_"));
        }
        cgi.insert(Key::new(&key_buf), CfmlValue::string(value.clone()));
    }
    cgi.insert(wk.server_name.clone(), CfmlValue::string(server_name.clone()));
    cgi.insert(
        wk.server_port.clone(),
        CfmlValue::string(server_port_from_host(&host_header, is_https, port).to_string()),
    );
    // Mirror the secure-transport view into the standard CGI variable
    // (`on`/`off`), matching CFML convention. Previously absent entirely.
    cgi.insert(
        wk.https.clone(),
        CfmlValue::string(if is_https { "on" } else { "off" }.to_string()),
    );

    // Standard CGI variables that frameworks (Preside, ColdBox, FW/1) rely on.
    // `server_protocol`/`server_port_secure` were absent entirely; `request_url`
    // (the full URL of the current request) is what Preside's Bootstrap._getUrl
    // falls back to, so its absence aborted app bootstrap with an "undefined"
    // error on every request.
    let scheme = if is_https { "https" } else { "http" };
    cgi.insert(
        wk.server_protocol.clone(),
        CfmlValue::string("HTTP/1.1".to_string()),
    );
    cgi.insert(
        wk.server_port_secure.clone(),
        CfmlValue::string(if is_https { "1" } else { "0" }.to_string()),
    );
    let authority = if !host_header.is_empty() {
        host_header.clone()
    } else if port == 80 || port == 443 {
        server_name.clone()
    } else {
        format!("{}:{}", server_name, port)
    };
    let request_url = format!("{}://{}{}", scheme, authority, script_name);
    cgi.insert(wk.request_url.clone(), CfmlValue::string(request_url));

    // Tag cgi as a magic scope: reading an unset key returns "" (Lucee/ACF
    // parity), not null. Wheels' $cgiScope copies optional keys like
    // `http_x_requested_with` out of cgi unconditionally; without "" defaults
    // the copy stored null, which the null-delete guard then dropped.
    cgi.insert(wk.empty_default_marker.clone(), CfmlValue::Bool(true));

    // Read-only to CFML code: Lucee rejects a `cgi` write ("struct is readonly")
    // while leaving url/form/cookie writable. GitHub #372.
    globals.insert(wk.cgi.clone(), CfmlValue::read_only_strukt(cgi));

    let url_scope = parse_query_string(query_string);
    globals.insert(wk.url.clone(), CfmlValue::strukt(url_scope));

    // Populate the form scope from a form-encoded request body for ANY method
    // that carries one — PUT, PATCH and DELETE submit forms just like POST
    // (Lucee/ACF key off the content-type, not the method). GET and other
    // bodyless requests fall through to an empty form scope.
    //
    // `body_content` is what `getHttpRequestData().content` will expose. It is
    // NOT simply "the body as a string": see `request_body_content` for the
    // Lucee rules, and note that a host which streamed a multipart body never
    // had the bytes to begin with.
    let (form_scope, body_content, upload_registry, field_names) = match body {
        // The host parsed the multipart body off the wire itself and wrote the
        // file parts to disk, so nothing was ever materialised in memory.
        RequestBody::StreamedForm { form, uploads, names } => {
            (form, CfmlValue::string(String::new()), uploads, names)
        }
        RequestBody::Buffered(bytes) => {
            if content_type.starts_with("application/x-www-form-urlencoded") {
                let raw = String::from_utf8_lossy(bytes).to_string();
                let (form, names) = if raw.is_empty() {
                    (ValueMap::default(), Vec::new())
                } else {
                    (parse_query_string(&raw), query_string_field_names(&raw))
                };
                (form, CfmlValue::string(raw), UploadRegistry::new(), names)
            } else if content_type.starts_with("multipart/form-data") {
                // Buffered multipart: the wasm/worker hosts, which have no
                // filesystem to stream to. `content` stays empty either way —
                // Lucee's FormImpl.getInputStream() returns an empty stream for
                // multipart, so nothing downstream can expect the raw envelope.
                let (form, uploads, names) = parse_multipart_form(&content_type, bytes);
                (form, CfmlValue::string(String::new()), uploads, names)
            } else {
                (
                    ValueMap::default(),
                    request_body_content(&content_type, bytes),
                    UploadRegistry::new(),
                    Vec::new(),
                )
            }
        }
    };
    let mut form_scope = form_scope;
    add_form_fieldnames(&mut form_scope, &field_names);
    globals.insert(wk.form.clone(), CfmlValue::strukt(form_scope));

    let cookie_scope = {
        let mut cookies = ValueMap::default();
        for (name, value) in headers {
            if header_is(name, "cookie") {
                for cookie in value.split(';') {
                    let cookie = cookie.trim();
                    if let Some(eq) = cookie.find('=') {
                        let cname = cookie[..eq].trim().to_string();
                        let cvalue = cookie[eq + 1..].trim().to_string();
                        cookies.insert(cname, CfmlValue::string(cvalue));
                    }
                }
            }
        }
        cookies
    };
    // Marked so a long-form write (`cookie.x = {value=.., httpOnly=..}`) is
    // collapsed to its value on the way in, with the attributes kept for the
    // response render (GH #480).
    let cookie_scope = CfmlValue::strukt(cookie_scope);
    if let CfmlValue::Struct(ref cs) = cookie_scope {
        cs.mark_cookie_scope();
    }
    globals.insert(wk.cookie.clone(), cookie_scope);

    let mut headers_struct = ValueMap::with_capacity(headers.len());
    for (name, value) in headers {
        headers_struct.insert(name.as_str(), CfmlValue::string(value.clone()));
    }

    let mut http_request_data = ValueMap::with_capacity(4);
    http_request_data.insert(wk.headers.clone(), CfmlValue::strukt(headers_struct));
    http_request_data.insert(wk.content.clone(), body_content);
    http_request_data.insert(wk.method.clone(), CfmlValue::string(method.to_string()));
    http_request_data.insert(wk.protocol.clone(), CfmlValue::string("HTTP/1.1".to_string()));

    (
        globals,
        CfmlValue::strukt(http_request_data),
        upload_registry,
    )
}

/// Parse a query string like `name=World&id=1` into an ordered map.
pub fn parse_query_string(qs: &str) -> ValueMap {
    if qs.is_empty() {
        return ValueMap::default();
    }
    // Pre-size from the pair count, but never trust it far: `?&&&&…` has a million
    // separators and no pairs, and must not allocate a million slots.
    let pairs = qs.bytes().filter(|&b| b == b'&').count() + 1;
    let mut map = ValueMap::with_capacity(pairs.min(64));
    for pair in qs.split('&') {
        let mut parts = pair.splitn(2, '=');
        if let Some(key) = parts.next() {
            let value = parts.next().unwrap_or("");
            let key = url_decode(key);
            let value = url_decode(value);
            if !key.is_empty() {
                insert_query_value(&mut map, key.to_lowercase(), value);
            }
        }
    }
    map
}

/// Every field name in a urlencoded body, decoded as [`parse_query_string`]
/// decodes it and spelt as the request sent it, in order (repeats included).
fn query_string_field_names(qs: &str) -> Vec<String> {
    qs.split('&')
        .filter_map(|pair| pair.split('=').next())
        .map(url_decode)
        .filter(|key| !key.is_empty())
        .collect()
}

/// `form.fieldnames`: the submitted field names, each once, in the order they
/// first appeared, file fields included, spelt as the request first sent each
/// one. Lucee 7.1 gives `dup,MixedCase` for `dup=1&MixedCase=2&DUP=3`; Adobe
/// ColdFusion upper-cases them. `names` is every field name as sent, in order;
/// a field without one (nothing recorded it) falls back to its scope key.
/// Lucee and ACF set it on every request whose form scope has fields, and older
/// CFML loops over it to process a post. Left alone when the form posted a
/// field of that name itself.
fn add_form_fieldnames(form: &mut ValueMap, names: &[String]) {
    if form.is_empty() || form.contains_key("fieldnames") {
        return;
    }
    let mut spelling: std::collections::HashMap<String, &str> = std::collections::HashMap::new();
    for name in names {
        spelling.entry(name.to_lowercase()).or_insert(name.as_str());
    }
    let list: Vec<String> = form
        .keys()
        .map(|k| {
            let key = k.to_string();
            spelling.get(&key).map(|s| s.to_string()).unwrap_or(key)
        })
        .collect();
    form.insert("fieldnames".to_string(), CfmlValue::string(list.join(",")));
}

/// Add one submitted field to a url or form scope. A repeated name merges into
/// a comma-separated list in submission order, with empty values dropped from
/// the merge (`a=1&a=&a=3` gives "1,3"), as on Lucee/ACF. Shared by the
/// urlencoded and both multipart parsers, so a group of same-name checkboxes
/// comes out the same whichever encoding the form posted with.
pub fn insert_query_value(map: &mut ValueMap, key: String, value: String) {
    if value.is_empty() {
        // An empty value never contributes to a merge, but the key must still
        // exist (a lone `dup=` yields an empty string).
        map.entry(key)
            .or_insert_with(|| CfmlValue::string(String::new()));
        return;
    }
    if let Some(existing) = map.get_mut(&key) {
        if let CfmlValue::String(existing_value) = existing {
            if existing_value.is_empty() {
                *existing = CfmlValue::string(value);
            } else {
                let mut merged =
                    String::with_capacity(existing_value.len() + 1 + value.len());
                merged.push_str(existing_value);
                merged.push(',');
                merged.push_str(&value);
                *existing = CfmlValue::string(merged);
            }
            return;
        }
    }

    map.insert(key, CfmlValue::string(value));
}

/// HTTP "singleton" response headers: ones that must carry exactly one value
/// and therefore have to be *replaced*, not appended. `cfheader` can set any of
/// these; per HTTP semantics the last value wins. See issue #148.
pub const SINGLETON_RESPONSE_HEADERS: [&str; 3] =
    ["content-type", "content-length", "location"];

/// Validate an HTTP status code set from CFML (`cfheader statusCode=`,
/// `cflocation statusCode=`, `getPageContext().getResponse().setStatus()`).
///
/// Lucee passes the value straight to the servlet container, which rejects
/// anything the status line cannot carry; hyper's `StatusCode` only holds
/// 100..=999 and a value outside 100..=599 is not a defined HTTP status at
/// all. Without this check the server's response builder failed and the
/// worker PANICKED on `<cfheader statusCode="1000">`. Throws a CFML
/// `application` error naming the offending value instead.
pub fn validate_status_code(code: i64, tag: &str) -> Result<u16, CfmlError> {
    if (100..=599).contains(&code) {
        Ok(code as u16)
    } else {
        Err(CfmlError::new(
            format!(
                "{}: statusCode [{}] is not a valid HTTP status code (must be 100-599)",
                tag, code
            ),
            CfmlErrorType::Application,
        ))
    }
}

/// Validate a response header name set from CFML: non-empty and made only
/// of RFC 7230 `tchar`s (so no whitespace, no CR/LF, no `:`). Anything else
/// cannot be put on the wire and used to panic the server worker when the
/// response was built. Throws a CFML `application` error.
pub fn validate_header_name(name: &str, tag: &str) -> Result<(), CfmlError> {
    let is_tchar = |c: char| {
        c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
    };
    if name.is_empty() {
        return Err(CfmlError::new(
            format!("{}: header name must not be empty", tag),
            CfmlErrorType::Application,
        ));
    }
    if !name.chars().all(is_tchar) {
        return Err(CfmlError::new(
            format!(
                "{}: header name [{}] contains characters that are not allowed in an HTTP header name",
                tag,
                name.escape_default()
            ),
            CfmlErrorType::Application,
        ));
    }
    Ok(())
}

/// Validate a response header value set from CFML: no CR, LF, NUL or other
/// control characters (tab is allowed by RFC 7230). A CR/LF in a header
/// value is response splitting — `cfheader name="x" value="a#chr(13)##chr(10)#X-Injected: 1"`
/// — and it panicked the server worker. RustCFML REJECTS such a value with a
/// CFML `application` error rather than silently stripping the characters:
/// Lucee hands the value to the servlet container, and a value the container
/// cannot send should surface where it was set, not vanish.
pub fn validate_header_value(name: &str, value: &str, tag: &str) -> Result<(), CfmlError> {
    if let Some(c) = value.chars().find(|c| c.is_control() && *c != '\t') {
        let what = match c {
            '\r' => "a carriage return".to_string(),
            '\n' => "a line feed".to_string(),
            '\0' => "a NUL character".to_string(),
            other => format!("the control character U+{:04X}", other as u32),
        };
        return Err(CfmlError::new(
            format!(
                "{}: the value of header [{}] contains {}, which is not allowed in an HTTP header",
                tag, name, what
            ),
            CfmlErrorType::Application,
        ));
    }
    Ok(())
}

/// Validate a redirect target (`cflocation`, `sendRedirect`): it becomes the
/// `Location` header, so the same control-character rule applies.
pub fn validate_redirect_url(url: &str, tag: &str) -> Result<(), CfmlError> {
    validate_header_value("Location", url, tag)
}

/// Validate one `cfcookie` attribute (name, value, domain, path): none may
/// carry CR, LF, NUL or another control character — each is spliced into a
/// single `Set-Cookie` header line, and the cookie name additionally must not
/// contain the `;`/`=` separators that would change the cookie's meaning.
pub fn validate_cookie_attr(attr: &str, value: &str) -> Result<(), CfmlError> {
    if let Some(c) = value.chars().find(|c| c.is_control()) {
        return Err(CfmlError::new(
            format!(
                "cfcookie: the {} [{}] contains a control character (U+{:04X}), which is not allowed in a cookie",
                attr,
                value.escape_default(),
                c as u32
            ),
            CfmlErrorType::Application,
        ));
    }
    if attr == "name" {
        if value.is_empty() {
            return Err(CfmlError::new(
                "cfcookie: the cookie name must not be empty".to_string(),
                CfmlErrorType::Application,
            ));
        }
        if let Some(c) = value.chars().find(|c| matches!(c, ';' | '=' | ',' | ' ')) {
            return Err(CfmlError::new(
                format!(
                    "cfcookie: the name [{}] contains [{}], which is not allowed in a cookie name",
                    value, c
                ),
                CfmlErrorType::Application,
            ));
        }
    }
    Ok(())
}

/// Resolve serve-mode response headers, enforcing singleton-header semantics.
///
/// CFML exposes the response content type through two channels — `cfcontent`
/// (→ `response_content_type`) and `cfheader(name="Content-Type")` (→ a row in
/// `response_headers`). Naively the host would emit the engine default *and*
/// the cfheader value, producing two `Content-Type` headers (issue #148).
///
/// This returns the single effective `Content-Type` (an explicit `cfheader`
/// wins over a `cfcontent` type, which wins over the engine default) plus the
/// remaining headers to emit. `Content-Type` is stripped from that list (the
/// caller applies it as the singleton); every other singleton header is
/// de-duplicated so only its last occurrence survives, while non-singleton
/// headers (e.g. `Set-Cookie`) keep their full, ordered multiplicity.
pub fn resolve_response_headers(
    response_content_type: Option<&str>,
    response_headers: &[(String, String)],
) -> (String, Vec<(String, String)>) {
    let explicit_ct = response_headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.clone())
        .last();
    let content_type = explicit_ct
        .or_else(|| response_content_type.map(str::to_string))
        .unwrap_or_else(|| "text/html; charset=utf-8".to_string());

    let mut out: Vec<(String, String)> = Vec::with_capacity(response_headers.len());
    for (name, value) in response_headers {
        let lname = name.to_lowercase();
        if lname == "content-type" {
            // Applied separately as the singleton above.
            continue;
        }
        if SINGLETON_RESPONSE_HEADERS.contains(&lname.as_str()) {
            // Drop any earlier value so the last one wins (singleton replace).
            out.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        }
        out.push((name.clone(), value.clone()));
    }
    (content_type, out)
}

/// Minimal URL decoder: `+` → space, `%XX` → byte.
pub fn url_decode(s: &str) -> String {
    let mut result = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            result.push(b' ');
            i += 1;
        } else if bytes[i] == b'%'
            && i + 2 < bytes.len()
            // Two real hex digits: `from_str_radix` alone also accepts a sign,
            // so `%+1` decoded to byte 0x01 instead of staying literal.
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            let hex = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
            result.push(hex(bytes[i + 1]) << 4 | hex(bytes[i + 2]));
            i += 3;
        } else {
            result.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&result).to_string()
}

/// Parse a `multipart/form-data` body synchronously.
///
/// File uploads are written to the host's temp directory on native targets so
/// `cffile action="upload"` can move them later. On `wasm32-unknown-unknown`
/// there is no temp dir; we still expose the metadata but `tempFilePath` is
/// empty.
///
/// Returns `(form, upload_registry)`. `form.<field>` is the temp path string
/// (comma-joined when several parts share a name); the registry holds the full
/// metadata structs `FileUpload` / `FileUploadAll` need (GH #546, #547).
pub fn parse_multipart_sync(content_type: &str, body: &[u8]) -> (ValueMap, UploadRegistry) {
    let (form, uploads, _names) = parse_multipart_form(content_type, body);
    (form, uploads)
}

/// [`parse_multipart_sync`], plus every field name as the request spelt it,
/// in order, for `form.fieldnames` (see [`add_form_fieldnames`]).
pub fn parse_multipart_form(
    content_type: &str,
    body: &[u8],
) -> (ValueMap, UploadRegistry, Vec<String>) {
    let mut form = ValueMap::default();
    let mut uploads = UploadRegistry::new();
    let mut names = Vec::new();

    let boundary = content_type
        .split(';')
        .find_map(|part| {
            let trimmed = part.trim();
            if trimmed.to_lowercase().starts_with("boundary=") {
                Some(trimmed[9..].trim_matches('"').to_string())
            } else {
                None
            }
        });

    let boundary = match boundary {
        Some(b) => b,
        None => return (form, uploads, names),
    };

    let delimiter = format!("--{}", boundary).into_bytes();

    // IMPORTANT: split on the RAW bytes, not on a lossy UTF-8 view of the body.
    // File uploads are binary (a PNG starts with 0x89, which is not valid
    // UTF-8), so `String::from_utf8_lossy` would replace every non-UTF-8 byte
    // with U+FFFD and corrupt the uploaded file before it reaches disk —
    // yielding "unrecognised image format" and the like downstream.
    for raw_part in split_on_bytes(body, &delimiter) {
        // Strip the single CRLF the delimiter left at the front and the single
        // trailing CRLF that precedes the next delimiter. Only ONE each — the
        // body may legitimately end in 0x0D 0x0A bytes.
        let part = strip_one_trailing_crlf(strip_one_leading_crlf(raw_part));
        // The closing delimiter leaves a "--" (optionally followed by CRLF) part.
        if part.is_empty() || part == b"--" || part.starts_with(b"--") {
            continue;
        }

        let (header_end, body_start) = if let Some(pos) = find_subslice(part, b"\r\n\r\n") {
            (pos, pos + 4)
        } else if let Some(pos) = find_subslice(part, b"\n\n") {
            (pos, pos + 2)
        } else {
            continue;
        };

        // Headers are ASCII; a lossy string view here is safe and convenient.
        let header_section = String::from_utf8_lossy(&part[..header_end]);
        let part_body = &part[body_start..];

        let mut field_name = String::new();
        let mut file_name = None;
        let mut part_content_type = None;

        for line in header_section.lines() {
            let lower = line.to_lowercase();
            if lower.starts_with("content-disposition:") {
                if let Some(pos) = line.find("name=\"") {
                    let rest = &line[pos + 6..];
                    if let Some(end) = rest.find('"') {
                        field_name = rest[..end].to_string();
                    }
                }
                if let Some(pos) = line.find("filename=\"") {
                    let rest = &line[pos + 10..];
                    if let Some(end) = rest.find('"') {
                        file_name = Some(rest[..end].to_string());
                    }
                }
            } else if lower.starts_with("content-type:") {
                part_content_type = Some(line[13..].trim().to_string());
            }
        }

        if field_name.is_empty() {
            continue;
        }
        names.push(field_name.clone());

        // A file input left empty is no upload: nothing on disk, "" in form.
        if file_name.as_deref().is_some_and(is_empty_file_input) {
            insert_query_value(&mut form, field_name.to_lowercase(), String::new());
            continue;
        }

        if let Some(fname) = file_name {
            let client_file = sanitize_upload_filename(&fname);
            let (server_dir, temp_path, saved) = write_multipart_file(part_body);
            let info = uploaded_file_info(
                &client_file,
                part_content_type,
                server_dir,
                temp_path.clone(),
                part_body.len() as i64,
                saved,
            );
            record_uploaded_file(&mut form, &mut uploads, field_name.to_lowercase(), temp_path, info);
        } else {
            insert_query_value(
                &mut form,
                field_name.to_lowercase(),
                String::from_utf8_lossy(part_body).into_owned(),
            );
        }
    }

    (form, uploads, names)
}

/// Whether a multipart file part is a file input the user left empty.
///
/// A browser still sends such an input, as a part with `filename=""` and no
/// body. Lucee treats it as no upload at all: nothing is written to disk,
/// `form.<field>` is an empty string (or, when other parts share the name, just
/// their paths), `FileUpload` on the field throws and `FileUploadAll` leaves it
/// out. Code that checks `len( form.field )` or `fileExists( form.field )`
/// before calling `FileUpload` relies on that — Preside's upload preprocessor
/// does, and would otherwise save an empty file over a record's existing one.
/// Callers record such a part with [`insert_query_value`] and an empty value.
pub fn is_empty_file_input(file_name: &str) -> bool {
    file_name.trim().is_empty()
}

/// Record one uploaded file part into both the form scope (temp path string)
/// and the per-request upload registry (full metadata). Repeated names append
/// to both: form gets a comma-joined path list, the registry a Vec (GH #547).
pub fn record_uploaded_file(
    form: &mut ValueMap,
    registry: &mut UploadRegistry,
    field_name: String,
    temp_path: String,
    info: ValueMap,
) {
    registry.entry(field_name.clone()).or_default().push(info);
    insert_query_value(form, field_name, temp_path);
}

/// Find the first index of `needle` within `haystack` (byte-level `.find`).
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|w| w == needle)
}

/// Split `body` on every occurrence of `delimiter`, returning the byte slices
/// between delimiters (mirrors `str::split` semantics for `&[u8]`).
fn split_on_bytes<'a>(body: &'a [u8], delimiter: &[u8]) -> Vec<&'a [u8]> {
    let mut parts = Vec::new();
    let mut start = 0;
    while start <= body.len() {
        match find_subslice(&body[start..], delimiter) {
            Some(rel) => {
                let abs = start + rel;
                parts.push(&body[start..abs]);
                start = abs + delimiter.len();
            }
            None => {
                parts.push(&body[start..]);
                break;
            }
        }
    }
    parts
}

fn strip_one_leading_crlf(part: &[u8]) -> &[u8] {
    if let Some(rest) = part.strip_prefix(b"\r\n") {
        rest
    } else if let Some(rest) = part.strip_prefix(b"\n") {
        rest
    } else {
        part
    }
}

fn strip_one_trailing_crlf(part: &[u8]) -> &[u8] {
    if let Some(rest) = part.strip_suffix(b"\r\n") {
        rest
    } else if let Some(rest) = part.strip_suffix(b"\n") {
        rest
    } else {
        part
    }
}

/// Reduce a client-supplied upload filename to a bare, safe basename.
///
/// The name in `filename="..."` is attacker-controlled. It used to be
/// interpolated straight into the temp path (`cfupload_{fname}`), so
/// `filename="../../etc/thing"` wrote outside the temp directory entirely, and
/// `cffile action="upload"` still joins this value onto the destination
/// directory — the same escape one level further on.
///
/// Everything up to the last `/` or `\\` is dropped (a browser sends a bare
/// name; historically IE sent a full Windows path, which ACF/Lucee also strip),
/// and a name that reduces to nothing, `.` or `..` becomes `upload`.
///
/// Trailing dots and spaces are removed and `:` is replaced: Windows drops the
/// former when it creates the file and reads the latter as an NTFS stream, so
/// `shell.cfm.` and `shell.cfm::$DATA` both land on disk as `shell.cfm` while
/// their extension (`""`, `cfm::$data`) slipped past the blocked-extension
/// check. Normalising here makes the name that is checked the name that is
/// written, on every platform.
pub fn sanitize_upload_filename(raw: &str) -> String {
    let base = raw
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('\0')
        .trim_end_matches(['.', ' '])
        .replace(':', "_");
    if base.is_empty() || base == "." || base == ".." {
        return "upload".to_string();
    }
    base
}

/// Build the metadata struct describing one uploaded file.
///
/// Stored in the per-request [`UploadRegistry`] (not in `form.<field>` —
/// that holds the temp path string, matching Lucee/ACF; GH #546). Shared by
/// the buffered parser here and the CLI's streaming one so the two cannot
/// drift in what `FileUpload` / `FileUploadAll` see.
pub fn uploaded_file_info(
    client_file: &str,
    part_content_type: Option<String>,
    server_dir: String,
    temp_path: String,
    file_size: i64,
    file_was_saved: bool,
) -> ValueMap {
    let mut file_info = ValueMap::default();
    file_info.insert("serverFile".to_string(), CfmlValue::string(client_file.to_string()));
    file_info.insert("clientFile".to_string(), CfmlValue::string(client_file.to_string()));
    file_info.insert("serverDirectory".to_string(), CfmlValue::string(server_dir));
    file_info.insert("serverFileName".to_string(), CfmlValue::string(client_file.to_string()));
    file_info.insert("tempFilePath".to_string(), CfmlValue::string(temp_path));
    file_info.insert(
        "contentType".to_string(),
        CfmlValue::string(
            part_content_type.unwrap_or_else(|| "application/octet-stream".to_string()),
        ),
    );
    file_info.insert("fileSize".to_string(), CfmlValue::Int(file_size));
    // Honest, rather than hardcoded: a temp file the host could not create or
    // could not finish writing must not claim it was saved, or the receiving
    // template will happily move a truncated file into place.
    file_info.insert("fileWasSaved".to_string(), CfmlValue::Bool(file_was_saved));
    file_info
}

/// Reserve a temp path for one uploaded file part.
///
/// The name is derived from the process id and a counter, never from the
/// client-supplied filename: two concurrent requests both uploading
/// `avatar.png` used to be handed the same `cfupload_avatar.png` and clobber
/// each other's data. Lucee does the same thing (`tmp-<counter>.upload`); the
/// original name is preserved as metadata in `uploaded_file_info` instead.
#[cfg(not(target_arch = "wasm32"))]
pub fn next_upload_temp_path() -> (std::path::PathBuf, String, String) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let temp_dir = std::env::temp_dir();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_path = temp_dir.join(format!("cfupload_{}_{}.upload", std::process::id(), n));
    // Owned by the process until a request guard, the age reaper or process
    // exit deletes it — see `upload_temp` (GH #386).
    crate::upload_temp::register(&temp_path);
    (
        temp_path.clone(),
        temp_dir.to_string_lossy().to_string(),
        temp_path.to_string_lossy().to_string(),
    )
}

/// Create an upload temp file exclusively and readable by this user only.
/// The names are predictable (pid + counter) and live in the shared temp
/// directory, so a plain create would follow a symlink another local user
/// planted there, or write into a file they already hold open.
#[cfg(not(target_arch = "wasm32"))]
pub fn create_upload_temp_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)
}

#[cfg(not(target_arch = "wasm32"))]
fn write_multipart_file(bytes: &[u8]) -> (String, String, bool) {
    let (path, server_dir, temp_path) = next_upload_temp_path();
    let saved = match create_upload_temp_file(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, bytes))
    {
        Ok(()) => true,
        Err(e) => {
            log::error!("upload: could not write temp file {}: {e}", path.display());
            false
        }
    };
    (server_dir, temp_path, saved)
}

#[cfg(target_arch = "wasm32")]
fn write_multipart_file(_bytes: &[u8]) -> (String, String, bool) {
    // No filesystem on Workers — surface metadata only, and say so rather than
    // claiming a file was saved.
    (String::new(), String::new(), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn server_port_comes_from_the_host_header_like_lucee() {
        // Behind a gateway the Host has no port: report the scheme default,
        // never the engine's internal listening port.
        assert_eq!(server_port_from_host("example.test", false, 8500), 80);
        assert_eq!(server_port_from_host("example.test", true, 8500), 443);
        assert_eq!(server_port_from_host("example.test:8443", true, 8500), 8443);
        assert_eq!(server_port_from_host("127.0.0.1:8500", false, 8500), 8500);
        assert_eq!(server_port_from_host("[::1]:9000", false, 8500), 9000);
        assert_eq!(server_port_from_host("[::1]", false, 8500), 80);
        // No Host header at all (HTTP/1.0): fall back to the listening port.
        assert_eq!(server_port_from_host("", false, 8500), 8500);
    }

    #[test]
    fn form_fieldnames_lists_each_field_once_in_order() {
        let body = "b=1&a=2&b=3&c=";
        let mut form = parse_query_string(body);
        add_form_fieldnames(&mut form, &query_string_field_names(body));
        assert_eq!(form.get("fieldnames").map(|v| v.as_string()), Some("b,a,c".to_string()));

        // Spelt as first sent, as Lucee 7.1 does: a later spelling of the same
        // name changes nothing, and %-encoded names are decoded.
        let body = "dup=1&MixedCase=2&DUP=3&Sp%61ced+Out=4";
        let mut form = parse_query_string(body);
        add_form_fieldnames(&mut form, &query_string_field_names(body));
        assert_eq!(
            form.get("fieldnames").map(|v| v.as_string()),
            Some("dup,MixedCase,Spaced Out".to_string())
        );

        // No fields: no fieldnames key (a GET, or an empty body)
        let mut empty = ValueMap::default();
        add_form_fieldnames(&mut empty, &[]);
        assert!(empty.get("fieldnames").is_none());

        // A field the form itself posted as "fieldnames" is left alone
        let body = "fieldnames=mine&x=1";
        let mut own = parse_query_string(body);
        add_form_fieldnames(&mut own, &query_string_field_names(body));
        assert_eq!(own.get("fieldnames").map(|v| v.as_string()), Some("mine".to_string()));
    }

    #[test]
    fn multipart_fieldnames_keep_the_spelling_first_sent() {
        let boundary = "----B";
        let ct = format!("multipart/form-data; boundary={}", boundary);
        let mut body: Vec<u8> = Vec::new();
        for (name, filename) in [("title", None), ("Attachment", Some("")), ("Note", None), ("TITLE", None)] {
            let disposition = match filename {
                Some(f) => format!("name=\"{name}\"; filename=\"{f}\""),
                None => format!("name=\"{name}\""),
            };
            body.extend_from_slice(
                format!("--{boundary}\r\nContent-Disposition: form-data; {disposition}\r\n\r\nx\r\n")
                    .as_bytes(),
            );
        }
        body.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());

        let (mut form, _uploads, names) = parse_multipart_form(&ct, &body);
        add_form_fieldnames(&mut form, &names);
        assert_eq!(
            form.get("fieldnames").map(|v| v.as_string()),
            Some("title,Attachment,Note".to_string())
        );
    }

    #[test]
    fn multipart_duplicate_fields_join_with_commas() {
        // A checkbox group posts one part per ticked box under the same name.
        // Same merge as the urlencoded path: comma-joined, empties dropped.
        let boundary = "----RustCFMLBoundary";
        let ct = format!("multipart/form-data; boundary={}", boundary);
        let mut body = String::new();
        for value in ["value1", "", "value2"] {
            body.push_str(&format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"cb\"\r\n\r\n{value}\r\n"
            ));
        }
        body.push_str(&format!("--{boundary}--\r\n"));

        let (form, uploads) = parse_multipart_sync(&ct, body.as_bytes());
        assert_eq!(form.get("cb").map(|v| v.as_string()), Some("value1,value2".to_string()));
        assert!(uploads.is_empty(), "plain fields must not enter the upload registry");
    }

    #[test]
    fn duplicate_query_keys_join_with_commas() {
        // CFML semantics (verified live on Lucee 5.3.10 AND 7.0.4): duplicate
        // FORM/URL keys merge into a comma-separated list in document order,
        // with EMPTY values dropped from the merge. Last-one-wins loses data.
        let m = parse_query_string("dup=first&dup=&dup=third");
        assert_eq!(m["dup"].as_string(), "first,third");
        // all-empty: key exists, value is ""
        let m = parse_query_string("dup=&dup=");
        assert_eq!(m["dup"].as_string(), "");
        // trailing/leading empty never leaves a placeholder
        assert_eq!(parse_query_string("dup=x&dup=")["dup"].as_string(), "x");
        assert_eq!(parse_query_string("dup=&dup=x")["dup"].as_string(), "x");
        // duplicates are NOT deduped
        assert_eq!(parse_query_string("dup=a&dup=a")["dup"].as_string(), "a,a");
        // single key unaffected
        assert_eq!(parse_query_string("solo=1")["solo"].as_string(), "1");
    }

    #[test]
    fn default_content_type_when_none_set() {
        let (ct, hdrs) = resolve_response_headers(None, &[]);
        assert_eq!(ct, "text/html; charset=utf-8");
        assert!(hdrs.is_empty());
    }

    #[test]
    fn cfcontent_type_used_when_no_cfheader() {
        let (ct, hdrs) =
            resolve_response_headers(Some("application/pdf"), &h(&[("X-Foo", "bar")]));
        assert_eq!(ct, "application/pdf");
        assert_eq!(hdrs, h(&[("X-Foo", "bar")]));
    }

    #[test]
    fn cfheader_content_type_replaces_default_and_is_not_duplicated() {
        // Issue #148: cfheader(name="Content-Type") must REPLACE, not append.
        let (ct, hdrs) = resolve_response_headers(
            None,
            &h(&[("Content-Type", "application/json; charset=utf-8")]),
        );
        assert_eq!(ct, "application/json; charset=utf-8");
        // Content-Type is stripped from the emit list (applied as the singleton).
        assert!(hdrs.iter().all(|(n, _)| !n.eq_ignore_ascii_case("content-type")));
    }

    #[test]
    fn cfheader_content_type_wins_over_cfcontent() {
        let (ct, _) = resolve_response_headers(
            Some("text/html; charset=utf-8"),
            &h(&[("content-type", "application/json")]),
        );
        assert_eq!(ct, "application/json");
    }

    #[test]
    fn last_content_type_wins() {
        let (ct, _) = resolve_response_headers(
            None,
            &h(&[("Content-Type", "text/plain"), ("Content-Type", "application/json")]),
        );
        assert_eq!(ct, "application/json");
    }

    #[test]
    fn other_singletons_deduped_last_wins() {
        let (_, hdrs) = resolve_response_headers(
            None,
            &h(&[("Location", "/a"), ("X-Foo", "1"), ("location", "/b")]),
        );
        let locs: Vec<_> = hdrs
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("location"))
            .collect();
        assert_eq!(locs.len(), 1);
        assert_eq!(locs[0].1, "/b");
    }

    #[test]
    fn multipart_preserves_binary_upload_bytes() {
        // Regression: a PNG (or any binary) upload must survive multipart
        // parsing byte-for-byte. The old lossy-UTF-8 path corrupted the very
        // first byte (0x89) into U+FFFD, breaking image format detection.
        let boundary = "----RustCFMLBoundary";
        let ct = format!("multipart/form-data; boundary={}", boundary);
        // Bytes that are NOT valid UTF-8: PNG signature + a stray high byte.
        let file_bytes: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0xFF, 0xC0, 0x00, 0x0D,
        ];

        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"upload\"; filename=\"x.png\"\r\n",
        );
        body.extend_from_slice(b"Content-Type: image/png\r\n\r\n");
        body.extend_from_slice(file_bytes);
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());

        let (form, uploads) = parse_multipart_sync(&ct, &body);
        let temp_path = match form.get("upload") {
            Some(CfmlValue::String(p)) => p.to_string(),
            other => panic!("expected temp path string in form, got {:?}", other),
        };
        let file = uploads
            .get("upload")
            .and_then(|parts| parts.first())
            .expect("upload registry must hold the part metadata");
        match file.get("fileSize") {
            Some(CfmlValue::Int(n)) => assert_eq!(*n, file_bytes.len() as i64),
            other => panic!("expected fileSize Int, got {:?}", other),
        };
        let written = std::fs::read(&temp_path).expect("temp file should exist");
        let _ = std::fs::remove_file(&temp_path);
        assert_eq!(written, file_bytes, "uploaded bytes must be preserved exactly");
    }

    #[test]
    fn upload_temp_path_never_contains_the_client_filename() {
        // Security regression: the temp path used to be
        // `cfupload_{client filename}`, interpolated with no sanitising at all,
        // so `filename="../../evil"` wrote outside the temp directory. It also
        // meant two concurrent uploads of `avatar.png` shared one path and
        // silently clobbered each other.
        let boundary = "----B";
        let ct = format!("multipart/form-data; boundary={}", boundary);
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"f\"; filename=\"../../../etc/evil.txt\"\r\n\r\n",
        );
        body.extend_from_slice(b"payload");
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());

        let (form, uploads) = parse_multipart_sync(&ct, &body);
        let temp_path = match form.get("f") {
            Some(CfmlValue::String(p)) => p.to_string(),
            other => panic!("expected temp path string in form, got {:?}", other),
        };
        let _ = std::fs::remove_file(&temp_path);
        let file = uploads
            .get("f")
            .and_then(|parts| parts.first())
            .expect("upload registry must hold the part metadata");

        let temp_dir = std::env::temp_dir();
        let parent = std::path::Path::new(&temp_path)
            .parent()
            .expect("temp path has a parent");
        assert_eq!(
            parent, temp_dir,
            "the upload must land directly in the temp dir, not somewhere a \
             client-supplied path walked to: {temp_path}"
        );
        assert!(
            !temp_path.contains("evil") && !temp_path.contains(".."),
            "the temp path must carry NOTHING from the client filename: {temp_path}"
        );

        // The original name still reaches CFML via the upload registry, reduced
        // to a bare basename so `cffile action="upload"` cannot be walked out
        // of its destination directory either.
        match file.get("clientFile") {
            Some(CfmlValue::String(name)) => assert_eq!(&name.to_string(), "evil.txt"),
            other => panic!("expected clientFile, got {:?}", other),
        }
    }

    #[test]
    fn two_uploads_of_the_same_name_get_distinct_temp_paths() {
        let boundary = "----B";
        let ct = format!("multipart/form-data; boundary={}", boundary);
        let one = |()| -> String {
            let mut body: Vec<u8> = Vec::new();
            body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
            body.extend_from_slice(
                b"Content-Disposition: form-data; name=\"f\"; filename=\"avatar.png\"\r\n\r\n",
            );
            body.extend_from_slice(b"data");
            body.extend_from_slice(b"\r\n");
            body.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());
            let (form, _uploads) = parse_multipart_sync(&ct, &body);
            match form.get("f") {
                Some(CfmlValue::String(p)) => p.to_string(),
                other => panic!("expected temp path string in form, got {:?}", other),
            }
        };
        let a = one(());
        let b = one(());
        let _ = std::fs::remove_file(&a);
        let _ = std::fs::remove_file(&b);
        assert_ne!(a, b, "concurrent uploads of one filename must not share a temp path");
    }

    #[test]
    fn sanitize_upload_filename_reduces_to_a_bare_basename() {
        assert_eq!(sanitize_upload_filename("photo.png"), "photo.png");
        assert_eq!(sanitize_upload_filename("../../etc/passwd"), "passwd");
        // Historic IE behaviour: the whole client-side path.
        assert_eq!(sanitize_upload_filename("C:\\Users\\bob\\photo.png"), "photo.png");
        assert_eq!(sanitize_upload_filename(".."), "upload");
        assert_eq!(sanitize_upload_filename(""), "upload");
        assert_eq!(sanitize_upload_filename("/"), "upload");
        // Windows would write these as `shell.cfm`; the extension check must see that.
        assert_eq!(sanitize_upload_filename("shell.cfm."), "shell.cfm");
        assert_eq!(sanitize_upload_filename("shell.cfm . ."), "shell.cfm");
        assert_eq!(sanitize_upload_filename("shell.cfm::$DATA"), "shell.cfm__$DATA");
        assert_eq!(sanitize_upload_filename("..."), "upload");
    }

    #[test]
    fn binary_request_body_is_exposed_as_binary_not_a_lossy_string() {
        // `getHttpRequestData().content` used to be
        // `String::from_utf8_lossy(body)` for EVERY content type, so a binary
        // POST came back as replacement characters — unrecoverable, and up to
        // 3x the size of the body it corrupted.
        let bytes: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0xFF, 0xC0];
        let (_globals, data, _uploads) = build_web_scopes(
            "POST",
            &h(&[("content-type", "application/octet-stream")]),
            RequestBody::Buffered(bytes),
            "/x.cfm",
            "",
            "",
            80,
            "127.0.0.1",
        );
        let content = match &data {
            CfmlValue::Struct(s) => s.get("content"),
            other => panic!("expected struct, got {:?}", other),
        };
        match content {
            Some(CfmlValue::Binary(b)) => assert_eq!(b.as_slice(), bytes),
            other => panic!("a binary body must arrive as Binary, got {:?}", other),
        }
    }

    #[test]
    fn text_request_body_is_still_a_string() {
        // Lucee's rule (ReqRspUtil.getRequestBody): no content type, a text mime
        // type, or form-urlencoded means a string; anything else is binary.
        for ct in ["application/json", "text/plain", "application/soap+xml", ""] {
            let (_globals, data, _uploads) = build_web_scopes(
                "POST",
                &h(&[("content-type", ct)]),
                RequestBody::Buffered(b"{\"a\":1}"),
                "/x.cfm",
                "",
                "",
                80,
                "127.0.0.1",
            );
            let content = match &data {
                CfmlValue::Struct(s) => s.get("content"),
                other => panic!("expected struct, got {:?}", other),
            };
            match content {
                Some(CfmlValue::String(sv)) => {
                    assert_eq!(sv.to_string(), "{\"a\":1}", "content-type {ct:?}")
                }
                other => panic!("content-type {ct:?} should be text, got {:?}", other),
            }
        }
    }

    #[test]
    fn multipart_body_exposes_no_raw_content() {
        // Lucee's FormImpl.getInputStream() returns an empty stream for
        // multipart, so nothing may depend on the raw envelope — and a streamed
        // upload never had the bytes to expose in the first place.
        let boundary = "----B";
        let ct = format!("multipart/form-data; boundary={}", boundary);
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        body.extend_from_slice(b"Content-Disposition: form-data; name=\"greeting\"\r\n\r\n");
        body.extend_from_slice(b"hello");
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());

        let (_globals, data, _uploads) = build_web_scopes(
            "POST",
            &h(&[("content-type", &ct)]),
            RequestBody::Buffered(&body),
            "/x.cfm",
            "",
            "",
            80,
            "127.0.0.1",
        );
        match &data {
            CfmlValue::Struct(s) => match s.get("content") {
                Some(CfmlValue::String(sv)) => assert_eq!(sv.to_string(), ""),
                other => panic!("expected empty content, got {:?}", other),
            },
            other => panic!("expected struct, got {:?}", other),
        }
    }

    #[test]
    fn streamed_form_becomes_the_form_scope_verbatim() {
        let mut form = ValueMap::default();
        form.insert("uuid".to_string(), CfmlValue::string("abc".to_string()));
        let (globals, _data, _uploads) = build_web_scopes(
            "POST",
            &h(&[("content-type", "multipart/form-data; boundary=x")]),
            RequestBody::StreamedForm {
                form,
                uploads: UploadRegistry::new(),
                names: Vec::new(),
            },
            "/x.cfm",
            "",
            "",
            80,
            "127.0.0.1",
        );
        match globals.get("form") {
            Some(CfmlValue::Struct(s)) => match s.get("uuid") {
                Some(CfmlValue::String(v)) => assert_eq!(v.to_string(), "abc"),
                other => panic!("expected uuid, got {:?}", other),
            },
            other => panic!("expected form struct, got {:?}", other),
        }
    }

    #[test]
    fn multipart_parses_text_field() {
        let boundary = "----B";
        let ct = format!("multipart/form-data; boundary={}", boundary);
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        body.extend_from_slice(b"Content-Disposition: form-data; name=\"greeting\"\r\n\r\n");
        body.extend_from_slice("héllo wörld".as_bytes());
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());

        let (form, uploads) = parse_multipart_sync(&ct, &body);
        match form.get("greeting") {
            Some(CfmlValue::String(s)) => assert_eq!(s.as_str(), "héllo wörld"),
            other => panic!("expected greeting String, got {:?}", other),
        }
        assert!(uploads.is_empty());
    }

    #[test]
    fn multipart_file_field_is_a_temp_path_string_and_registry_keeps_all_parts() {
        let boundary = "----B";
        let ct = format!("multipart/form-data; boundary={}", boundary);
        let mut body: Vec<u8> = Vec::new();
        for (name, contents) in [("a.txt", b"aaa" as &[u8]), ("b.txt", b"bbb")] {
            body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
            body.extend_from_slice(
                format!(
                    "Content-Disposition: form-data; name=\"docs\"; filename=\"{name}\"\r\n\r\n"
                )
                .as_bytes(),
            );
            body.extend_from_slice(contents);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());

        let (form, uploads) = parse_multipart_sync(&ct, &body);
        let paths = match form.get("docs") {
            Some(CfmlValue::String(s)) => s.to_string(),
            other => panic!("expected comma-joined temp paths, got {:?}", other),
        };
        let path_list: Vec<&str> = paths.split(',').collect();
        assert_eq!(path_list.len(), 2, "both temp paths must appear in form.docs");
        let parts = uploads.get("docs").expect("registry must keep both parts");
        assert_eq!(parts.len(), 2);
        assert_eq!(
            parts[0].get("clientFile").map(|v| v.as_string()).as_deref(),
            Some("a.txt")
        );
        assert_eq!(
            parts[1].get("clientFile").map(|v| v.as_string()).as_deref(),
            Some("b.txt")
        );
        for path in &path_list {
            assert!(std::path::Path::new(path).exists(), "temp file must exist: {path}");
            let _ = std::fs::remove_file(path);
        }
    }

    /// A file input left empty arrives as `filename=""` with no body. Lucee 7.1
    /// treats it as no upload: `form.<field>` is "", a same-named real file keeps
    /// only its own path (no empty list element), and nothing reaches the
    /// upload registry or the disk.
    #[test]
    fn an_empty_file_input_is_an_empty_string_and_not_an_upload() {
        let boundary = "----B";
        let ct = format!("multipart/form-data; boundary={}", boundary);
        let mut body: Vec<u8> = Vec::new();
        for (name, filename, contents) in [
            ("empty", "", b"" as &[u8]),
            ("docs", "", b""),
            ("docs", "a.txt", b"aaa"),
            ("docs", "", b""),
        ] {
            body.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; \
                     filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
                )
                .as_bytes(),
            );
            body.extend_from_slice(contents);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());

        let (form, uploads) = parse_multipart_sync(&ct, &body);
        match form.get("empty") {
            Some(CfmlValue::String(s)) => assert_eq!(s.to_string(), "", "an empty input is \"\""),
            other => panic!("expected an empty string, got {:?}", other),
        }
        assert!(uploads.get("empty").is_none(), "an empty input is not an upload");

        let parts = uploads.get("docs").expect("the real file is registered");
        assert_eq!(parts.len(), 1, "only the real file is registered");
        let temp_path = parts[0].get("tempFilePath").map(|v| v.as_string()).unwrap_or_default();
        match form.get("docs") {
            Some(CfmlValue::String(s)) => assert_eq!(
                s.to_string(),
                temp_path,
                "form.docs is the real file's path alone"
            ),
            other => panic!("expected the temp path, got {:?}", other),
        }
        let _ = std::fs::remove_file(&temp_path);
    }

    #[test]
    fn non_singleton_headers_keep_multiplicity() {
        let (_, hdrs) = resolve_response_headers(
            None,
            &h(&[("Set-Cookie", "a=1"), ("Set-Cookie", "b=2")]),
        );
        let cookies: Vec<_> = hdrs
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("set-cookie"))
            .collect();
        assert_eq!(cookies.len(), 2);
    }

    /// `%` must be followed by two hex digits to decode. `from_str_radix`
    /// alone also accepts a sign, so `%+1` became byte 0x01.
    #[test]
    fn url_decode_requires_two_hex_digits() {
        assert_eq!(url_decode("a%41b"), "aAb");
        assert_eq!(url_decode("a+b%2Bc"), "a b+c");
        assert_eq!(url_decode("%+1"), "% 1");
        assert_eq!(url_decode("%zz%4"), "%zz%4");
        assert_eq!(url_decode("%C3%A9"), "\u{e9}");
    }
}

#[cfg(test)]
mod docroot_containment_tests {
    use super::*;
    use cfml_common::vfs::RealFs;

    #[test]
    fn parent_segments_nul_and_backslash_are_rejected() {
        for p in [
            "/../outside/secret.txt",
            "/sub/../../outside/secret.txt",
            "/..",
            "../x",
            "/a/..",
            "/a\\..\\b",
            "/a\0b",
        ] {
            assert!(!url_path_is_contained(p), "{p:?} must not be contained");
        }
    }

    #[test]
    fn ordinary_paths_are_contained() {
        for p in ["/", "/index.cfm", "/a/b/c.txt", "/./s.txt", "//s.txt", "/a..b/c", "/...", "/%2e%2e/x"] {
            assert!(url_path_is_contained(p), "{p:?} must be contained");
        }
    }

    /// The real bug: `GET /../outside/secret.txt` resolved to a file ABOVE the
    /// document root and was served (dev and --production alike).
    #[test]
    fn windows_drive_and_stream_paths_are_not_contained() {
        // A colon is only dangerous where it can name a drive or an NTFS stream.
        assert_eq!(url_path_is_contained("/C:/Windows/win.ini"), !cfg!(windows));
        assert_eq!(url_path_is_contained("/index.cfm::$DATA"), !cfg!(windows));
        assert!(url_path_is_contained("/plain/path.cfm"));
    }

    #[test]
    fn resolve_file_never_climbs_out_of_doc_root() {
        let tmp = std::env::temp_dir().join(format!("rustcfml_trav_{}", std::process::id()));
        let root = tmp.join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(tmp.join("outside")).unwrap();
        std::fs::write(tmp.join("outside/secret.txt"), "OUTSIDE").unwrap();
        std::fs::write(root.join("s.txt"), "static").unwrap();
        let welcome = vec!["index.cfm".to_string()];
        let exts = vec!["cfm".to_string(), "cfc".to_string()];
        let vfs = RealFs;

        assert!(resolve_file(&root, "/s.txt", &vfs, &welcome, &exts).is_some());
        for p in ["/../outside/secret.txt", "/sub/../../outside/secret.txt", "/sub/../../outside/secret.txt/extra"] {
            assert!(resolve_file(&root, p, &vfs, &welcome, &exts).is_none(), "{p} escaped the docroot");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
