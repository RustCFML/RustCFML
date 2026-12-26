//! Bridging MCP requests to the (synchronous) VM.
//!
//! Each call goes through [`crate::dispatch::CfmlDispatcher`]: a fresh VM inside
//! the application, on a blocking worker. A tool therefore carries no state
//! between invocations except through `application`/`server` scope, and an agent
//! that connects before any page has loaded boots the application itself.

use std::sync::Arc;

use cfml_common::dynamic::{CfmlStruct, CfmlValue, ValueMap};
use cfml_vm::mcp::{CallContext, Entity, ServerManifest, UNAUTHORIZED_TYPE};
use cfml_common::vm::CfmlError;

use super::ServerInfo;

pub(crate) use crate::dispatch::CfmlDispatcher as McpRuntime;

/// Log an application that failed to start and word it for the transport, which
/// answers with an internal error rather than a tool that threw.
fn app_failed(e: CfmlError, what: &str) -> String {
    log::warn!("MCP: application failed to start for [{what}]: {}", e.message);
    format!("Application failed to start: {}", e.message)
}

/// Reflect the server CFC's tools/resources/prompts.
///
/// Runs on a blocking worker because compiling and instantiating the component
/// is VM work. Cheap enough to do per `tools/list`; a (path, mtime)-keyed cache
/// is the obvious next step if a large server makes it show up in a profile.
pub(crate) async fn manifest(
    runtime: McpRuntime,
    info: ServerInfo,
) -> Result<ServerManifest, String> {
    tokio::task::spawn_blocking(move || {
        // Reflection still needs the application: the server CFC may extend or
        // import through a mapping the application declares, and a client's
        // `initialize` is as entitled to boot a cold app as a first page hit is.
        runtime
            .run(
                Some(&info.cfc_path),
                |_| {},
                |vm| vm.mcp_manifest(&info.cfc_path, &info.name).map_err(|e| e.to_string()),
            )
            .map_err(|e| app_failed(e, "manifest"))?
    })
    .await
    .unwrap_or_else(|e| Err(format!("MCP manifest task panicked: {e}")))
}

/// Ask the application who presented `token`, through the CFC named by
/// `mcp.authenticate`.
///
/// Runs on a fresh VM like a tool call, so the hook can lean on `application`
/// scope caches. Returns the hook's result, or `None` when it threw — which
/// is a refusal, logged by message only: the caller gets the same terse 401 as
/// a wrong token, never the exception.
pub(crate) async fn authenticate(
    runtime: McpRuntime,
    webroot: std::path::PathBuf,
    token: String,
    headers: ValueMap,
    transport: &'static str,
) -> Option<CfmlValue> {
    let hook = runtime.server_state.cfconfig.mcp.authenticate.trim().to_string();
    if hook.is_empty() {
        return None;
    }
    tokio::task::spawn_blocking(move || {
        let cfc = hook_path(&webroot, &hook, &runtime.vfs);
        let mut args = ValueMap::default();
        args.insert("token".to_string(), CfmlValue::string(token));
        args.insert("headers".to_string(), CfmlValue::strukt(headers));
        args.insert("transport".to_string(), CfmlValue::string(transport.to_string()));
        let args: CfmlStruct = match CfmlValue::strukt(args) {
            CfmlValue::Struct(s) => s,
            _ => unreachable!("strukt always yields a Struct"),
        };
        // The hook is the reason this matters most: it is documented as leaning
        // on an `application`-scope principal cache, and it is the FIRST thing an
        // agent reaches — before any page has necessarily booted the app.
        match runtime.run(Some(&cfc), |_| {}, |vm| vm.mcp_authenticate(&cfc, args)) {
            Ok(Ok(value)) => Some(value),
            Ok(Err(e)) => {
                log::warn!("MCP: authenticate hook [{hook}] refused by throwing: {}", e.message);
                None
            }
            Err(e) => {
                let e = app_failed(e, "authenticate");
                log::warn!("MCP: authenticate hook [{hook}] could not enter the application: {e}");
                None
            }
        }
    })
    .await
    .unwrap_or_else(|e| {
        log::warn!("MCP: authenticate hook panicked: {e}");
        None
    })
}

/// Resolve `mcp.authenticate` to a component file: a dotted name relative to
/// the web root (`auth.McpAuth`), or a path (absolute, or relative to the web
/// root). A dotted name with no file behind it is passed through as written,
/// so a mapping can still resolve it.
fn hook_path(
    webroot: &std::path::Path,
    hook: &str,
    vfs: &Arc<dyn cfml_common::vfs::Vfs>,
) -> String {
    let as_path = if hook.ends_with(".cfc") || hook.contains('/') || hook.contains('\\') {
        let p = std::path::Path::new(hook);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            webroot.join(hook.trim_start_matches('/'))
        }
    } else {
        webroot.join(format!("{}.cfc", hook.replace('.', "/")))
    };
    let s = as_path.to_string_lossy().to_string();
    if vfs.exists(&s) {
        s
    } else {
        hook.to_string()
    }
}

/// Why a handler call failed.
///
/// The message is the exception's own text and **never** its stack trace:
/// a trace names CFC paths and line numbers, and everything here is on its way
/// to a remote client.
pub(crate) struct CallFailure {
    pub(crate) message: String,
    /// True when the `secured` gate refused the call, which the engine reports
    /// as a JSON-RPC error rather than a tool result.
    pub(crate) denied: bool,
}

/// Invoke one tool/resource/prompt handler.
pub(crate) async fn call(
    runtime: McpRuntime,
    info: ServerInfo,
    entity: Entity,
    arguments: ValueMap,
    ctx: CallContext,
    identity: Option<CfmlValue>,
) -> Result<CfmlValue, CallFailure> {
    tokio::task::spawn_blocking(move || {
        let caller = identity.clone();
        let ctx = CallContext { identity, ..ctx };
        let args: CfmlStruct = match CfmlValue::strukt(arguments) {
            CfmlValue::Struct(s) => s,
            _ => unreachable!("strukt always yields a Struct"),
        };
        runtime
            .run(
                Some(&info.cfc_path),
                |vm| vm.current_mcp_identity = caller,
                |vm| vm.dispatch_mcp(&info.cfc_path, &entity, args, ctx),
            )
            .map_err(|e| CallFailure { message: app_failed(e, &entity.name), denied: false })?
            .map_err(|e| CallFailure {
                denied: matches!(
                    &e.error_type,
                    cfml_common::vm::CfmlErrorType::Custom(t) if t == UNAUTHORIZED_TYPE
                ),
                message: e.message.clone(),
            })
    })
    .await
    .unwrap_or_else(|e| {
        Err(CallFailure { message: format!("MCP dispatch task panicked: {e}"), denied: false })
    })
}
