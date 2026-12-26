//! The running server, as native extensions see it: a way to run CFML from
//! their own threads, and start/stop hooks for a background listener.

use std::path::Path;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use cfml_common::dynamic::{CfmlValue, ValueMap};
use cfml_common::vm::CfmlError;
use cfml_vm::foreign::{self, DispatchFailure, DispatchJob, LoadedModule};

use crate::dispatch::{acquire_permit, CfmlDispatcher};
use crate::AppState;

/// How long shutdown waits for `on_stop` hooks, all of them together. Under
/// the 10 s `docker stop` allows before SIGKILL, so a slow extension still
/// leaves the engine time to exit cleanly.
const STOP_TIMEOUT: Duration = Duration::from_secs(8);

struct ServerDispatcher {
    dispatcher: CfmlDispatcher,
    webroot: std::path::PathBuf,
    gate: Arc<tokio::sync::Semaphore>,
    runtime: tokio::runtime::Handle,
}

// SAFETY: the reply sender travels with the job, from the async task to the
// blocking closure. It is used only after the job has run, or lost only when
// the task holding both is dropped, so once `recv` returns the job cannot run.
unsafe impl foreign::HostDispatcher for ServerDispatcher {
    fn dispatch(&self, source: &str, job: DispatchJob) -> Result<(), DispatchFailure> {
        // No source: run as the web root's index, so a component path resolves
        // from the web root and the walk-up finds the site's Application.cfc.
        let source = if source.is_empty() { "index.cfm" } else { source };
        let source = self.webroot.join(source).to_string_lossy().to_string();
        let dispatcher = self.dispatcher.clone();
        let gate = self.gate.clone();
        let (tx, rx) = mpsc::channel();
        // A plain channel, not `Handle::block_on`: that panics when the calling
        // thread is already inside a tokio runtime, which the host cannot know.
        self.runtime.spawn(async move {
            let Some(permit) = acquire_permit(gate).await else {
                drop(job);
                let _ = tx.send(Err(DispatchFailure::Busy));
                return;
            };
            // On the blocking pool for its stack: CFML can recurse far deeper
            // than an extension's own thread allows.
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    dispatcher.run(Some(&source), |_| {}, job)
                }));
                let _ = tx.send(match ran {
                    Ok(Ok(Ok(()))) => Ok(()),
                    Ok(Ok(Err(e))) => Err(DispatchFailure::Failed(e)),
                    Ok(Err(e)) => {
                        log::warn!("extension dispatch: application failed to start: {}", e.message);
                        Err(DispatchFailure::AppStart(e))
                    }
                    Err(_) => Err(DispatchFailure::Failed(CfmlError::runtime(
                        "the engine panicked while running the dispatch".to_string(),
                    ))),
                });
            });
        });
        rx.recv().unwrap_or(Err(DispatchFailure::Unavailable))
    }
}

/// The extensions whose `on_stop` is owed.
pub(crate) struct Running(Vec<&'static LoadedModule>);

/// Make the server available to extensions and run each `on_start` in turn.
///
/// Called once the listener is bound, so a server that cannot start never
/// starts an extension's listener either. A hook that fails is reported and the
/// server carries on without it, like an extension that fails to load.
pub(crate) async fn start(state: &Arc<AppState>, webroot: &Path, production: bool) -> Running {
    let mut running = Vec::new();
    let modules: Vec<&'static LoadedModule> = crate::LOADED_EXTENSIONS
        .get()
        .map(|all| all.iter().map(|e| &e.module).collect())
        .unwrap_or_default();
    if modules.is_empty() {
        return Running(running);
    }
    foreign::set_host_dispatcher(Some(Arc::new(ServerDispatcher {
        dispatcher: CfmlDispatcher::from_app(state),
        webroot: webroot.to_path_buf(),
        gate: state.request_gate.clone(),
        runtime: tokio::runtime::Handle::current(),
    })));
    for module in modules.into_iter().filter(|m| m.has_lifecycle()) {
        let mut info = ValueMap::default();
        info.insert("webroot".to_string(), CfmlValue::string(webroot.to_string_lossy()));
        info.insert("production".to_string(), CfmlValue::Bool(production));
        match on_thread(move || module.start(CfmlValue::strukt(info))).await {
            Ok(()) => running.push(module),
            Err(e) => eprintln!("Extension warning: {} failed to start: {e}", module.name),
        }
    }
    Running(running)
}

/// Run every owed `on_stop` at once, then withdraw the dispatcher.
pub(crate) async fn stop(running: Running) {
    let hooks = running.0.into_iter().map(|module| async move {
        let stopped = on_thread(move || module.stop(STOP_TIMEOUT));
        match tokio::time::timeout(STOP_TIMEOUT, stopped).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => eprintln!("Extension warning: {} failed to stop cleanly: {e}", module.name),
            Err(_) => eprintln!(
                "Extension warning: {} did not stop within {} s; exiting without it",
                module.name,
                STOP_TIMEOUT.as_secs()
            ),
        }
    });
    futures_util::future::join_all(hooks).await;
    foreign::set_host_dispatcher(None);
}

/// Run a hook on a thread of its own. Not the blocking pool: a hook may block
/// on a dispatch, and the runtime waits for its pool when it shuts down, so a
/// hook that never returned would keep the process alive.
async fn on_thread(
    f: impl FnOnce() -> Result<(), CfmlError> + Send + 'static,
) -> Result<(), String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("extension-hook".to_string())
        .spawn(move || {
            let _ = tx.send(f().map_err(|e| e.message.clone()));
        })
        .map_err(|e| format!("could not start its thread: {e}"))?;
    rx.await.unwrap_or_else(|_| Err("the hook's thread died".to_string()))
}
