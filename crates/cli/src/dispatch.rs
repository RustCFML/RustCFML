//! Running a component outside an HTTP request.
//!
//! MCP tools, WebSocket and socket.io handlers, and native extensions with
//! their own listeners all need the same thing: a fresh VM, inside the
//! application, for one call. This is the one place that recipe lives.
//!
//! A fresh VM per call means a handler carries no state between calls except
//! through `application`/`server` scope, which is what makes it safe to run
//! handlers concurrently. Entering the application is what makes that contract
//! true: until each caller did, `onApplicationStart` never fired for a dispatch,
//! `application` was empty even when a page had booted the app in the same
//! process, and a write to it was silently discarded.

use std::sync::Arc;

use cfml_common::cycle_gc;
use cfml_common::dynamic::{CfmlValue, ValueMap};
use cfml_common::vm::CfmlError;
use cfml_vm::CfmlVirtualMachine;

use crate::AppState;

/// What a dispatch needs, detached from `AppState` so MCP's stdio mode — which
/// has no HTTP server — can build one too.
#[derive(Clone)]
pub(crate) struct CfmlDispatcher {
    pub(crate) server_state: cfml_vm::ServerState,
    pub(crate) vfs: Arc<dyn cfml_common::vfs::Vfs>,
    pub(crate) sandbox: bool,
}

/// Stops this thread's allocation log on every way out, a panic included: the
/// thread goes back to a pool, and a log left on would charge the next user.
struct CycleLog {
    armed: bool,
}

impl CycleLog {
    fn start() -> CycleLog {
        let armed = cycle_gc::is_armed();
        if armed {
            cycle_gc::enable();
        }
        CycleLog { armed }
    }

    /// Collect the cycles this dispatch built, under the request path's rules:
    /// with a `cfthread` still running the log is deferred to it, since it can
    /// race the reference counts.
    fn finish(self, mut vm: CfmlVirtualMachine) {
        if !self.armed {
            return;
        }
        let running: Vec<std::thread::JoinHandle<()>> = vm
            .live_threads
            .values_mut()
            .filter_map(|h| match &h.join {
                Some(j) if !j.is_finished() => h.join.take(),
                _ => None,
            })
            .chain(vm.evicted_thread_joins.drain(..).filter(|j| !j.is_finished()))
            .collect();
        drop(vm);
        if running.is_empty() {
            cycle_gc::collect();
        } else {
            cycle_gc::defer_current_log(running);
        }
        cycle_gc::sweep_if_displaced();
        cycle_gc::collect_ready_deferred();
    }
}

impl Drop for CycleLog {
    fn drop(&mut self) {
        if self.armed {
            cycle_gc::disable_and_clear();
        }
    }
}

impl CfmlDispatcher {
    pub(crate) fn from_app(state: &AppState) -> CfmlDispatcher {
        CfmlDispatcher {
            server_state: state.server_state.clone(),
            vfs: state.vfs.clone(),
            sandbox: state.sandbox,
        }
    }

    /// A VM wired like a request's.
    fn vm(&self, source: Option<&str>) -> CfmlVirtualMachine {
        let empty = crate::CfmlCompiler::new().compile(
            crate::CfmlParser::new(String::new()).parse().expect("empty source parses"),
        );
        let mut vm = CfmlVirtualMachine::new(empty);
        vm.vfs = self.vfs.clone();
        vm.sandbox = self.sandbox;
        crate::register_vm_runtime(&mut vm);
        vm.apply_cfconfig(&self.server_state.cfconfig);
        vm.source_file = source.map(Arc::from);
        vm.server_state = Some(self.server_state.clone());
        // Empty, but there: an `Application.cfc` that reads `cgi.http_host`
        // must start for a dispatch as it does for a page.
        crate::ensure_web_scopes(&mut vm);
        vm.globals
            .entry("cookie".to_string())
            .or_insert_with(|| CfmlValue::strukt(ValueMap::default()));
        vm
    }

    /// Run `body` in a fresh VM that has entered the application.
    ///
    /// `source` is the file the dispatch runs as, which decides the
    /// `Application.cfc` that applies; with none, the web root's does.
    /// `prepare` sets per-caller VM state before the application is entered, so
    /// `onApplicationStart` sees it too.
    ///
    /// `Err` means the application failed to start and `body` never ran. That
    /// is not the caller's fault and must not be reported as a handler that
    /// threw. Once the application is entered it is always left, publishing
    /// `application` writes even when `body` fails or panics: a handler that
    /// half-filled a cache and then failed leaves what it wrote, as a page
    /// that threw would.
    ///
    /// Synchronous, like the VM: async callers run it on a blocking worker.
    pub(crate) fn run<R>(
        &self,
        source: Option<&str>,
        prepare: impl FnOnce(&mut CfmlVirtualMachine),
        body: impl FnOnce(&mut CfmlVirtualMachine) -> R,
    ) -> Result<R, CfmlError> {
        // Hand pooled database connections back as a request does, rather than
        // leaving them on this pool thread with their session state.
        let _db_conn_guard = cfml_stdlib::builtins::RequestDbConnGuard::new();
        let log = CycleLog::start();
        let mut vm = self.vm(source);
        prepare(&mut vm);
        let out = vm.enter_application_for_dispatch().map(|app| {
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(&mut vm)));
            vm.leave_application_for_dispatch(app.as_deref());
            out
        });
        log.finish(vm);
        match out {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(panic)) => std::panic::resume_unwind(panic),
            Err(e) => Err(e),
        }
    }
}

/// Wait for a `server.maxConcurrentRequests` slot as long as an HTTP request
/// would before it is shed. `None` when none came free.
pub(crate) async fn acquire_permit(
    gate: Arc<tokio::sync::Semaphore>,
) -> Option<tokio::sync::OwnedSemaphorePermit> {
    tokio::time::timeout(crate::REQUEST_GATE_WAIT, gate.acquire_owned()).await.ok()?.ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cfml_common::dynamic::CfmlStruct;

    fn dispatcher() -> CfmlDispatcher {
        let config = Arc::new(cfml_config::RustCfmlConfig::default());
        CfmlDispatcher {
            server_state: cfml_vm::ServerState::with_config(false, config),
            vfs: Arc::new(cfml_common::vfs::RealFs),
            sandbox: false,
        }
    }

    fn make_cycle() -> CfmlStruct {
        let (a, b) = (CfmlStruct::empty(), CfmlStruct::empty());
        a.insert("b".to_string(), CfmlValue::Struct(b.clone()));
        b.insert("a".to_string(), CfmlValue::Struct(a.clone()));
        a
    }

    /// A gateway dispatches for as long as the server lives, so a cycle left
    /// behind by each call is a leak. Pages collected theirs; dispatches never
    /// did. The value handed back is still in use and must survive.
    #[test]
    fn a_dispatch_collects_its_cycles_but_not_its_result() {
        cycle_gc::arm();
        let before = cycle_gc::reclaimed_nodes_total();
        let kept = dispatcher()
            .run(None, |_| {}, |_| {
                for _ in 0..50 {
                    make_cycle();
                }
                make_cycle()
            })
            .expect("no application to fail");
        let reclaimed = cycle_gc::reclaimed_nodes_total() - before;
        assert!(reclaimed >= 100, "reclaimed {reclaimed} of 100 garbage nodes");
        let Some(CfmlValue::Struct(b)) = kept.get("b") else { panic!("the result was emptied") };
        assert!(b.get("a").is_some(), "the result was emptied");
    }

    #[test]
    fn a_panicking_body_still_unwinds_to_the_caller() {
        let d = dispatcher();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            d.run(None, |_| {}, |_| panic!("boom"))
        }));
        assert!(r.is_err());
        assert!(d.run(None, |_| {}, |_| 7).is_ok_and(|v| v == 7), "the thread is reusable");
    }
}
