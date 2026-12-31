//! A miniature protocol gateway: a TCP listener on a thread of its own that
//! turns each line into a CFML call. One line in, one line out:
//!
//! `call <method> <arg>` invokes `gateway/Inbound.cfc`; the other commands
//! exercise one thing each. Replies are `OK <value>` or
//! `ERR <kind>|<type>|<message>|<detail>`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::OnceLock;
use std::time::Duration;

use rustcfml_module::{module, Ctx, DispatchError, Error, Result, Server, Value};

static SERVER: OnceLock<Server> = OnceLock::new();

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn invoke(method: &str, arg: &str) -> std::result::Result<String, DispatchError> {
    let server = SERVER.get().expect("started");
    server.dispatcher.dispatch("gateway/Inbound.cfc", |ctx| {
        let cfc = ctx.new_component("Inbound", &[])?;
        Ok(cfc.invoke(method, &[ctx.string(arg)])?.to_string())
    })
}

fn run(line: &str) -> std::result::Result<String, DispatchError> {
    let server = SERVER.get().expect("started");
    let d = server.dispatcher;
    let mut words = line.splitn(3, ' ');
    let (command, a, b) =
        (words.next().unwrap_or(""), words.next().unwrap_or(""), words.next().unwrap_or(""));
    match command {
        "call" => invoke(a, b),
        "webroot" => Ok(server.webroot.display().to_string()),
        "native_scope" => d.dispatch("", |ctx| {
            let guard = ctx.lock("application", true, 5_000)?;
            let app = ctx.scope("application");
            app.set("native", ctx.string(a))?;
            drop(guard);
            Ok(app.get("native")?.to_string())
        }),
        "from_root" => d.dispatch("", |ctx| {
            Ok(ctx.new_component("gateway.Inbound", &[])?.invoke("boots", &[])?.to_string())
        }),
        "caught" => d.dispatch("gateway/Inbound.cfc", |ctx| {
            let cfc = ctx.new_component("Inbound", &[])?;
            match cfc.try_invoke("fail", &[]) {
                Ok(_) => Err(Error::new("fail() did not throw")),
                Err(e) => Ok(format!("handled {}", e.info().key("message"))),
            }
        }),
        "panic" => d.dispatch("", |_| -> Result<String> { panic!("gateway bug") }),
        other => Ok(format!("unknown command {other}")),
    }
}

/// Lines received and not yet answered.
static ANSWERING: AtomicUsize = AtomicUsize::new(0);

fn serve(stream: TcpStream) {
    let mut out = stream.try_clone().expect("clone");
    for line in BufReader::new(stream).lines().map_while(|l| l.ok()) {
        ANSWERING.fetch_add(1, Ordering::SeqCst);
        let reply = match run(&line) {
            Ok(v) => format!("OK {v}\n"),
            Err(e) => format!("ERR {:?}|{}|{}|{}\n", e.kind, e.error_type, e.message, e.detail),
        };
        let written = out.write_all(reply.as_bytes());
        ANSWERING.fetch_sub(1, Ordering::SeqCst);
        if written.is_err() {
            return;
        }
    }
}

/// What a dispatch does before any server is running: `on_load` is too early.
fn on_load(_ctx: &Ctx, _settings: Value<'_>) -> Result<()> {
    if env("EXT_FAIL_LOAD").is_some() {
        return Err(Error::new("no licence file"));
    }
    if let Some(path) = env("EXT_EARLY_FILE") {
        let r = rustcfml_module::Dispatcher::get()?.dispatch("", |_| Ok(()));
        let _ = std::fs::write(path, format!("{:?}", r.map_err(|e| e.kind)));
    }
    Ok(())
}

fn on_start(server: Server) -> Result<()> {
    if env("EXT_FAIL_START").is_some() {
        return Err(Error::new("port 25 is taken"));
    }
    let Some(port_file) = env("EXT_PORT_FILE") else { return Ok(()) };
    let _ = SERVER.set(server);
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| Error::new(e.to_string()))?;
    let port = listener.local_addr().map_err(|e| Error::new(e.to_string()))?.port();
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(|s| s.ok()) {
            std::thread::spawn(move || serve(stream));
        }
    });
    std::fs::write(port_file, port.to_string()).map_err(|e| Error::new(e.to_string()))
}

fn on_stop(timeout: Duration) -> Result<()> {
    if env("EXT_HANG_STOP").is_some() {
        std::thread::sleep(Duration::from_secs(600));
    }
    if let Some(path) = env("EXT_STOP_FILE") {
        // Draining: CFML must still run while the server is stopping.
        let last = invoke("hit", "").unwrap_or_else(|e| format!("failed: {e}"));
        let _ = std::fs::write(path, format!("{last} {}", timeout.as_secs()));
    }
    // A gateway stops only once what it is handling has been answered: the
    // process may exit as soon as this returns.
    let deadline = Instant::now() + timeout;
    while ANSWERING.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

module! {
    name: "dispatch-fixture",
    version: "0.1.0",
    tier: rustcfml_module::abi::tier::EXCEPTIONS,
    on_load: on_load,
    on_start: on_start,
    on_stop: on_stop,
}
