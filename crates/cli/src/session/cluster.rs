//! Native gossip-backed clustered session store.
//!
//! Enabled by the `cluster` Cargo feature. Native rustcfml nodes only —
//! not available in WASM builds.
//!
//! Architecture (see `SharedSessionImplementation.md` Phase 3):
//! - `memberlist` 0.8 provides cluster membership, Phi-accrual failure
//!   detection, and gossip-grade message delivery over TCP.
//! - `automerge` 0.9 provides per-session conflict-free merging.
//! - One `AutoCommit` Automerge doc per CFML session id, holding a single
//!   `data` field whose value is the JSON-encoded `SessionData`.
//! - Live mutations: encode the doc's incremental change and reliably push
//!   it to every currently-online peer.
//! - Anti-entropy: memberlist's TCP push/pull periodically calls
//!   `local_state` / `merge_remote_state` on our delegate, which round-trip
//!   the union of all docs. This catches anything dropped on the live path
//!   and seeds new joiners.

#[cfg(feature = "cluster")]
mod inner {
    use bincode::{
        config::standard as bincode_std,
        serde::{decode_from_slice, encode_to_vec},
    };
    use cfml_common::dynamic::ValueMap;
    use cfml_vm::{
        SessionData,
        session_store::SessionStore,
        websocket::{Broker, BrokerMsg, WebSocketRegistry},
    };

    use memberlist::{
        Options,
        agnostic::tokio::TokioRuntime,
        bytes::Bytes,
        delegate::{CompositeDelegate, EventKind, NodeDelegate, SubscribleEventDelegate},
        net::{
            NetTransportOptions,
            resolver::socket_addr::SocketAddrResolver,
            stream_layer::tcp::Tcp,
        },
        proto::{MaybeResolvedAddress, Meta, NodeId},
        tokio::TokioTcpMemberlist,
    };
    use serde::{Deserialize, Serialize};
    use indexmap::IndexSet;
    use std::{
        borrow::Cow,
        collections::HashMap,
        net::SocketAddr,
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };
    use tokio::sync::mpsc;

    const TOMBSTONE_TTL: Duration = Duration::from_secs(60);
    const OUTBOUND_QUEUE_CAP: usize = 1024;

    // Per-session doc keys (and the opaque `id` on the wire) are the same
    // `(application name, session id)` composite the in-process store uses, so
    // two apps sharing a CFID map to two distinct Automerge docs and every node
    // computes the same key.
    use cfml_vm::session_store::{composite_key, id_from_key};

    // ─────────────────────────────────────────────
    // Wire frames
    // ─────────────────────────────────────────────

    /// One gossip frame on the shared cluster. The cluster multiplexes two
    /// independent subsystems over a single `memberlist` instance/port: session
    /// replication (`Session`) and WebSocket fan-out (`Ws`).
    #[derive(Clone, Serialize, Deserialize)]
    enum ClusterMsg {
        Session(SessionMsg),
        /// A `serde_json`-encoded `cfml_vm::websocket::BrokerMsg`. JSON (not the
        /// surrounding bincode) because the frame payload is a `CfmlValue`, whose
        /// `Deserialize` is `deserialize_any` — it needs a self-describing format;
        /// bincode would fail. Mirrors how `SessionData` is JSON-encoded inside
        /// the Automerge doc.
        Ws(String),
        /// An application message on a named channel (`cbjgroups`' JChannel):
        /// handed to `cfml_vm::cluster_bus`, which runs the listeners.
        App { channel: String, payload: Vec<u8> },
    }

    #[derive(Clone, Serialize, Deserialize)]
    enum SessionMsg {
        /// A change to a session's Automerge doc — incremental bytes from
        /// `AutoCommit::save_incremental()` since the last broadcast.
        Delta { id: String, change: Vec<u8> },
        /// Session removed (invalidate / expire). Receivers drop the local
        /// doc and remember the id briefly so late `Delta`s are ignored.
        Tombstone { id: String },
    }

    /// State serialised by `local_state` and consumed by
    /// `merge_remote_state`. Each entry is the full `AutoCommit::save()` of
    /// one session doc.
    #[derive(Serialize, Deserialize)]
    struct StateBundle {
        sessions: Vec<(String, Vec<u8>)>,
        tombstones: Vec<String>,
    }

    // ─────────────────────────────────────────────
    // Shared state — held by both ClusterStore and the delegate
    // ─────────────────────────────────────────────

    struct SharedState {
        /// Per-session Automerge documents.
        docs: Mutex<HashMap<String, automerge::AutoCommit>>,
        /// Recently-removed session ids; late deltas for these are ignored.
        tombstones: Mutex<HashMap<String, Instant>>,
        /// Stable node identifier (used for logs and tie-breaking).
        node_name: String,
        /// Outbound message queue — drained by the background sender task.
        tx: mpsc::Sender<ClusterMsg>,
        /// The WebSocket registry, so inbound `Ws` frames and peer departures
        /// reach it. `None` if the cluster carries sessions only.
        ws_registry: Option<Arc<WebSocketRegistry>>,
        /// When this node's cluster runtime started (unix millis). Gossiped in
        /// the node metadata: the oldest member of a channel is its coordinator,
        /// as in JGroups.
        started_ms: u64,
        /// Application channels this node has connected (gossiped metadata).
        channels: Mutex<Vec<String>>,
        /// Online members as last seen, refreshed on every membership event, so
        /// `cluster_bus` can answer `isCoordinator()` without an async round trip.
        members: Mutex<Vec<cfml_vm::cluster_bus::Member>>,
        /// Asks the metadata task to re-gossip this node's metadata.
        meta_tx: mpsc::UnboundedSender<()>,
    }

    /// Node metadata on the wire: `rcfm1\n<started_ms>\n<channel,channel>`.
    fn encode_meta(started_ms: u64, channels: &[String]) -> String {
        format!("rcfm1\n{}\n{}", started_ms, channels.join(","))
    }

    fn decode_meta(raw: &[u8]) -> Option<(u64, Vec<String>)> {
        let text = std::str::from_utf8(raw).ok()?;
        let mut lines = text.splitn(3, '\n');
        if lines.next()? != "rcfm1" {
            return None;
        }
        let started = lines.next()?.parse().ok()?;
        let channels = lines
            .next()
            .unwrap_or("")
            .split(',')
            .filter(|c| !c.is_empty())
            .map(str::to_string)
            .collect();
        Some((started, channels))
    }

    impl SharedState {
        fn gc_tombstones(&self) {
            if let Ok(mut t) = self.tombstones.lock() {
                let now = Instant::now();
                t.retain(|_, when| now.duration_since(*when) < TOMBSTONE_TTL);
            }
        }

        /// Route an incoming gossip frame to the right subsystem.
        fn dispatch(&self, msg: ClusterMsg) {
            match msg {
                ClusterMsg::Session(s) => self.apply_session(s),
                ClusterMsg::App { channel, payload } => {
                    cfml_vm::cluster_bus::deliver_remote(&channel, payload)
                }
                ClusterMsg::Ws(json) => {
                    let Some(reg) = &self.ws_registry else { return };
                    match serde_json::from_str::<BrokerMsg>(&json) {
                        Ok(m) => reg.apply_broker_msg(m),
                        Err(e) => {
                            eprintln!("[cluster/ws] malformed broker message: {}", e);
                        }
                    }
                }
            }
        }

        /// Apply an incoming live session message to local state. Returns
        /// nothing — the live message is NOT re-broadcast (every peer received
        /// the original from its sender).
        fn apply_session(&self, msg: SessionMsg) {
            match msg {
                SessionMsg::Delta { id, change } => {
                    if self
                        .tombstones
                        .lock()
                        .map(|t| t.contains_key(&id))
                        .unwrap_or(false)
                    {
                        return;
                    }
                    if let Ok(mut docs) = self.docs.lock() {
                        let doc = docs
                            .entry(id.clone())
                            .or_insert_with(automerge::AutoCommit::new);
                        if let Err(e) = doc.load_incremental(&change) {
                            eprintln!(
                                "[session/cluster] failed to apply delta for session {}: {}",
                                id, e
                            );
                        }
                    }
                }
                SessionMsg::Tombstone { id } => {
                    if let Ok(mut docs) = self.docs.lock() {
                        docs.remove(&id);
                    }
                    if let Ok(mut t) = self.tombstones.lock() {
                        t.insert(id, Instant::now());
                    }
                }
            }
        }

        /// Snapshot every local doc plus tombstones for `local_state`.
        fn snapshot(&self) -> Vec<u8> {
            self.gc_tombstones();
            let sessions: Vec<(String, Vec<u8>)> = match self.docs.lock() {
                Ok(mut docs) => docs
                    .iter_mut()
                    .map(|(id, doc)| (id.clone(), doc.save()))
                    .collect(),
                Err(_) => Vec::new(),
            };
            let tombstones: Vec<String> = match self.tombstones.lock() {
                Ok(t) => t.keys().cloned().collect(),
                Err(_) => Vec::new(),
            };
            let bundle = StateBundle { sessions, tombstones };
            encode_to_vec(&bundle, bincode_std()).unwrap_or_default()
        }

        /// Merge a remote `StateBundle` into local docs.
        fn merge_snapshot(&self, buf: &[u8]) {
            let bundle: StateBundle = match decode_from_slice(buf, bincode_std()) {
                Ok((b, _)) => b,
                Err(e) => {
                    eprintln!("[session/cluster] malformed remote state: {}", e);
                    return;
                }
            };
            // Honour tombstones — drop matching ids locally, remember them.
            if let Ok(mut t) = self.tombstones.lock() {
                for id in &bundle.tombstones {
                    t.entry(id.clone()).or_insert_with(Instant::now);
                }
            }
            if let Ok(mut docs) = self.docs.lock() {
                for id in &bundle.tombstones {
                    docs.remove(id);
                }
                for (id, raw) in bundle.sessions {
                    if self
                        .tombstones
                        .lock()
                        .map(|t| t.contains_key(&id))
                        .unwrap_or(false)
                    {
                        continue;
                    }
                    match docs.get_mut(&id) {
                        Some(doc) => {
                            if let Err(e) = doc.load_incremental(&raw) {
                                eprintln!(
                                    "[session/cluster] merge_incremental failed for {}: {}",
                                    id, e
                                );
                            }
                        }
                        None => match automerge::AutoCommit::load(&raw) {
                            Ok(loaded) => {
                                docs.insert(id, loaded);
                            }
                            Err(e) => {
                                eprintln!(
                                    "[session/cluster] AutoCommit::load failed for {}: {}",
                                    id, e
                                );
                            }
                        },
                    }
                }
            }
        }
    }

    // ─────────────────────────────────────────────
    // Delegate
    // ─────────────────────────────────────────────

    struct ClusterDelegate {
        shared: Arc<SharedState>,
    }

    impl NodeDelegate for ClusterDelegate {
        async fn node_meta(&self, limit: usize) -> Meta {
            let channels = self.shared.channels.lock().map(|c| c.clone()).unwrap_or_default();
            let text = encode_meta(self.shared.started_ms, &channels);
            if text.len() > limit.min(Meta::MAX_SIZE) {
                eprintln!(
                    "[cluster] too many channel names to gossip ({} bytes, limit {}); announcing none",
                    text.len(),
                    limit.min(Meta::MAX_SIZE)
                );
                return Meta::try_from(encode_meta(self.shared.started_ms, &[])).unwrap_or_default();
            }
            Meta::try_from(text).unwrap_or_default()
        }

        async fn notify_message(&self, msg: Cow<'_, [u8]>) {
            let decoded: ClusterMsg = match decode_from_slice(&msg, bincode_std()) {
                Ok((m, _)) => m,
                Err(e) => {
                    eprintln!("[session/cluster] malformed incoming message: {}", e);
                    return;
                }
            };
            self.shared.dispatch(decoded);
        }

        async fn broadcast_messages<F>(
            &self,
            _limit: usize,
            _encoded_len: F,
        ) -> impl Iterator<Item = Bytes> + Send
        where
            F: Fn(Bytes) -> (usize, Bytes) + Send + Sync + 'static,
        {
            // We push live deltas via direct send_reliable from the sender
            // task; we don't piggyback on gossip. Returning an empty
            // iterator is the documented way to opt out.
            std::iter::empty()
        }

        async fn local_state(&self, _join: bool) -> Bytes {
            Bytes::from(self.shared.snapshot())
        }

        async fn merge_remote_state(&self, buf: &[u8], _join: bool) {
            self.shared.merge_snapshot(buf);
        }
    }

    // ─────────────────────────────────────────────
    // SessionData ⇄ Automerge bytes-blob (v1)
    // ─────────────────────────────────────────────
    //
    // For Phase 3 v1 we store the entire `SessionData` as a single
    // JSON-encoded byte field inside each per-session Automerge doc.
    // This gives us:
    // - deterministic last-write-wins merging when two nodes mutate
    //   the same session concurrently (Automerge orders by change hash)
    // - small incremental change records (the only field that ever
    //   changes is `data`)
    // - trivial round-trip in/out of `SessionData`
    //
    // Per-field merging inside SessionData (e.g. so two concurrent
    // `session.foo = ...` and `session.bar = ...` would both survive)
    // is left for v2; sessions are typically pinned to one node at a
    // time so the cost is small in practice.

    const SESSION_FIELD: &str = "data";

    /// Current unix epoch seconds (wall clock), for read-path expiry checks.
    fn now_unix_secs() -> u64 {
        cfml_common::clock::now_unix_secs()
    }

    fn write_session(doc: &mut automerge::AutoCommit, data: &SessionData) -> Result<(), String> {
        use automerge::{ObjType, ReadDoc, ROOT, transaction::Transactable};
        let json = serde_json::to_vec(data).map_err(|e| e.to_string())?;
        doc.put(ROOT, SESSION_FIELD, automerge::ScalarValue::Bytes(json))
            .map_err(|e| e.to_string())?;
        // Make the change observable to incremental save.
        let _ = ObjType::Map; // silence unused-import on some builds
        let _ = doc.commit();
        let _ = <automerge::AutoCommit as ReadDoc>::get(doc, ROOT, SESSION_FIELD);
        Ok(())
    }

    fn read_session(doc: &automerge::AutoCommit) -> Option<SessionData> {
        use automerge::ReadDoc;
        let (val, _) = doc.get(automerge::ROOT, SESSION_FIELD).ok().flatten()?;
        let bytes = match val {
            automerge::Value::Scalar(s) => match s.into_owned() {
                automerge::ScalarValue::Bytes(b) => b,
                _ => return None,
            },
            _ => return None,
        };
        serde_json::from_slice::<SessionData>(&bytes).ok()
    }

    // ─────────────────────────────────────────────
    // ClusterStore
    // ─────────────────────────────────────────────

    /// Treat `0.0.0.0:<port>` and `[::]:<port>` as equivalent to any local
    /// address on `<port>`; this avoids re-joining ourselves when DNS
    /// resolves the cluster hostname to include this node.
    fn is_self_addr(candidate: &SocketAddr, local_bind: &SocketAddr) -> bool {
        if candidate == local_bind {
            return true;
        }
        if candidate.port() != local_bind.port() {
            return false;
        }
        let bind_is_unspec = local_bind.ip().is_unspecified();
        if !bind_is_unspec {
            return false;
        }
        // Best-effort: if the bind is wildcard, drop candidates that point
        // at any address whose port matches and whose IP belongs to one
        // of our local interfaces. Detecting "is this one of our IPs?"
        // without an extra dep is awkward, so we settle for filtering
        // wildcard self-loopbacks.
        candidate.ip().is_loopback() || candidate.ip().is_unspecified()
    }

    /// A live node in the shared gossip cluster. Owns the cluster state and
    /// joins the `memberlist` once; both the session store ([`Self::session_store`])
    /// and the WebSocket fan-out broker ([`Self::ws_broker`]) are thin handles
    /// derived from it, so a single cluster/port carries both subsystems.
    pub struct ClusterNode {
        shared: Arc<SharedState>,
        /// The address memberlist actually bound (the real port when the
        /// configured one was 0).
        #[allow(dead_code)]
        bound: SocketAddr,
    }

    impl ClusterNode {
        /// Join the gossip cluster and start its background tasks. Must be
        /// called from within a Tokio runtime.
        ///
        /// `discovery` drives both initial bootstrap and ongoing peer
        /// re-discovery. `ws_registry`, when present, receives inbound WebSocket
        /// fan-out frames and peer-departure (`NodeGone`) eviction.
        pub async fn start(
            listen_addr: &str,
            discovery: crate::session::discovery::Discovery,
            node_name: String,
            ws_registry: Option<Arc<WebSocketRegistry>>,
            secret_key: Option<memberlist::proto::SecretKey>,
        ) -> Result<Self, String> {
            let bind: SocketAddr = listen_addr
                .parse()
                .map_err(|e| format!("invalid listenAddr {}: {}", listen_addr, e))?;

            let (tx, mut rx) = mpsc::channel::<ClusterMsg>(OUTBOUND_QUEUE_CAP);
            let (meta_tx, mut meta_rx) = mpsc::unbounded_channel::<()>();

            let started_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let shared = Arc::new(SharedState {
                docs: Mutex::new(HashMap::new()),
                tombstones: Mutex::new(HashMap::new()),
                node_name: node_name.clone(),
                tx,
                ws_registry: ws_registry.clone(),
                started_ms,
                channels: Mutex::new(Vec::new()),
                members: Mutex::new(Vec::new()),
                meta_tx,
            });

            let node_id = NodeId::try_from(node_name.clone())
                .map_err(|e| format!("invalid nodeName {}: {}", node_name, e))?;

            let mut binds: IndexSet<SocketAddr> = IndexSet::new();
            binds.insert(bind);
            let net_opts = NetTransportOptions::<
                NodeId,
                SocketAddrResolver<TokioRuntime>,
                Tcp<TokioRuntime>,
            >::new(node_id)
            .with_bind_addresses(binds);

            // An event subscriber so we learn when peers leave — a departed node's
            // WebSocket presence-roster entries must be evicted (`NodeGone`).
            let (ev_delegate, ev_subscriber) =
                SubscribleEventDelegate::<NodeId, SocketAddr>::unbounded();

            let delegate = CompositeDelegate::<NodeId, SocketAddr>::default()
                .with_node_delegate(ClusterDelegate {
                    shared: shared.clone(),
                })
                .with_event_delegate(ev_delegate);

            // With a key, every packet and stream is AES-GCM encrypted and
            // authenticated, and unencrypted input is rejected in both
            // directions. Without one (loopback-only clusters, see the
            // caller) memberlist runs in the clear.
            let mut opts = Options::lan();
            if let Some(key) = secret_key {
                opts = opts
                    .with_primary_key(key)
                    .with_encryption_algo(memberlist::proto::EncryptionAlgorithm::NoPadding)
                    .with_gossip_verify_incoming(true)
                    .with_gossip_verify_outgoing(true);
            }
            let memberlist =
                TokioTcpMemberlist::with_delegate(delegate, net_opts, opts)
                    .await
                    .map_err(|e| format!("memberlist init failed: {}", e))?;

            let memberlist = Arc::new(memberlist);
            let bound = *memberlist.advertise_address();

            // Drain membership events: refresh the member view the application
            // channels read, tell them the view changed, and on a peer leaving
            // evict the WebSocket roster entries it owned (conn ids carry its
            // `{node}:` prefix).
            {
                let reg = ws_registry.clone();
                let shared_ev = shared.clone();
                let mlist_ev = memberlist.clone();
                tokio::spawn(async move {
                    store_members(&shared_ev, &mlist_ev.online_members().await);
                    while let Ok(ev) = ev_subscriber.recv().await {
                        if ev.kind() == EventKind::Leave {
                            if let Some(reg) = &reg {
                                reg.drop_node(&ev.node_state().id().to_string());
                            }
                        }
                        store_members(&shared_ev, &mlist_ev.online_members().await);
                        cfml_vm::cluster_bus::notify_view_changed();
                    }
                });
            }

            // Re-gossip this node's metadata when its channel set changes.
            {
                let shared_meta = shared.clone();
                let mlist_meta = memberlist.clone();
                tokio::spawn(async move {
                    while meta_rx.recv().await.is_some() {
                        // Coalesce a burst of connects into one update.
                        while meta_rx.try_recv().is_ok() {}
                        if let Err(e) = mlist_meta.update_node(Duration::from_secs(5)).await {
                            eprintln!("[cluster] failed to announce channel membership: {}", e);
                        }
                        store_members(&shared_meta, &mlist_meta.online_members().await);
                        cfml_vm::cluster_bus::notify_view_changed();
                    }
                });
            }

            // Initial discovery + join.
            let initial = discovery.discover().await;
            if initial.is_empty() {
                println!(
                    "[session/cluster] discovery ({}) returned no peers — this node is starting solo",
                    discovery.label()
                );
            } else {
                let online: std::collections::HashSet<SocketAddr> = memberlist
                    .online_members()
                    .await
                    .iter()
                    .map(|m| *m.address())
                    .collect();
                let to_join: Vec<MaybeResolvedAddress<_, _>> = initial
                    .iter()
                    .filter(|sa| !is_self_addr(sa, &bind))
                    .filter(|sa| !online.contains(sa))
                    .map(|sa| MaybeResolvedAddress::resolved(*sa))
                    .collect();
                if !to_join.is_empty() {
                    let count = to_join.len();
                    match memberlist.join_many(to_join.into_iter()).await {
                        Ok(joined) => println!(
                            "[session/cluster] joined {} of {} initial peer(s) via {}",
                            joined.len(),
                            count,
                            discovery.label()
                        ),
                        Err((joined, e)) => eprintln!(
                            "[session/cluster] partial initial join — {}/{} reached: {}",
                            joined.len(),
                            count,
                            e
                        ),
                    }
                }
            }

            // Periodic re-discovery: memberlist's join_many future is
            // !Send (internal RefCell-backed cache), so we cannot run it
            // on the main multi-thread runtime. Spawn a dedicated OS
            // thread with its own current-thread runtime instead — the
            // memberlist Arc is Send+Sync, so cross-thread access is
            // fine. Static discovery has no interval and skips this.
            if let Some(period) = discovery.interval() {
                let mlist_disc = memberlist.clone();
                let disc = discovery.clone();
                let bind_filter = bind;
                std::thread::Builder::new()
                    .name("cluster-discovery".into())
                    .spawn(move || {
                        let rt = match tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                        {
                            Ok(rt) => rt,
                            Err(e) => {
                                eprintln!(
                                    "[session/cluster] failed to build discovery runtime: {}",
                                    e
                                );
                                return;
                            }
                        };
                        rt.block_on(async move {
                            let mut tick = tokio::time::interval(period);
                            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                            // First tick fires immediately; skip — already joined.
                            tick.tick().await;
                            loop {
                                tick.tick().await;
                                let addrs = disc.discover().await;
                                if addrs.is_empty() {
                                    continue;
                                }
                                let online: std::collections::HashSet<SocketAddr> = mlist_disc
                                    .online_members()
                                    .await
                                    .iter()
                                    .map(|m| *m.address())
                                    .collect();
                                let to_join: Vec<MaybeResolvedAddress<_, _>> = addrs
                                    .iter()
                                    .filter(|sa| !is_self_addr(sa, &bind_filter))
                                    .filter(|sa| !online.contains(sa))
                                    .map(|sa| MaybeResolvedAddress::resolved(*sa))
                                    .collect();
                                if to_join.is_empty() {
                                    continue;
                                }
                                let count = to_join.len();
                                match mlist_disc.join_many(to_join.into_iter()).await {
                                    Ok(joined) if !joined.is_empty() => println!(
                                        "[session/cluster] re-discovery joined {} new peer(s) (of {})",
                                        joined.len(),
                                        count
                                    ),
                                    Ok(_) => {}
                                    Err((joined, e)) => eprintln!(
                                        "[session/cluster] re-discovery partial join {}/{}: {}",
                                        joined.len(),
                                        count,
                                        e
                                    ),
                                }
                            }
                        });
                    })
                    .ok();
            }

            // Background sender task: drain outbound queue, reliable-send
            // each message to every currently-online peer.
            let mlist_send = memberlist.clone();
            tokio::spawn(async move {
                while let Some(msg) = rx.recv().await {
                    let bytes = match encode_to_vec(&msg, bincode_std()) {
                        Ok(b) => Bytes::from(b),
                        Err(e) => {
                            eprintln!("[session/cluster] encode failed: {}", e);
                            continue;
                        }
                    };
                    let members = mlist_send.online_members().await;
                    let me = mlist_send.local_id().clone();
                    for member in members.iter() {
                        if member.id() == &me {
                            continue;
                        }
                        if let Err(e) = mlist_send
                            .send_reliable(member.address(), bytes.clone())
                            .await
                        {
                            eprintln!(
                                "[session/cluster] send to {} failed: {}",
                                member.id(),
                                e
                            );
                        }
                    }
                }
            });

            println!(
                "[session/cluster] node '{}' listening on {}",
                shared.node_name, bind
            );

            Ok(Self { shared, bound })
        }

        /// The address this node listens on, with the real port when it was
        /// started on port 0.
        #[allow(dead_code)]
        pub fn listen_addr(&self) -> SocketAddr {
            self.bound
        }

        /// A session store backed by this cluster node.
        pub fn session_store(&self) -> ClusterStore {
            ClusterStore { shared: self.shared.clone() }
        }

        /// A WebSocket fan-out broker backed by this cluster node. Install it on
        /// the registry via `WebSocketRegistry::set_broker`.
        pub fn ws_broker(&self) -> Arc<dyn Broker> {
            Arc::new(ClusterWsBroker { shared: self.shared.clone() })
        }

        /// The application-messaging transport (`cfml_vm::cluster_bus`) over
        /// this node.
        pub fn app_transport(&self) -> Arc<dyn cfml_vm::cluster_bus::ClusterTransport> {
            Arc::new(ClusterAppTransport { shared: self.shared.clone() })
        }
    }

    /// Store the online members (from `online_members()`) and their metadata
    /// as the cached view.
    fn store_members(
        shared: &SharedState,
        online: &[Arc<memberlist::proto::NodeState<NodeId, SocketAddr>>],
    ) {
        let view: Vec<cfml_vm::cluster_bus::Member> = online
            .iter()
            .map(|n| {
                let (started_ms, channels) = decode_meta(n.meta()).unwrap_or((u64::MAX, Vec::new()));
                cfml_vm::cluster_bus::Member {
                    name: n.id().to_string(),
                    started_ms,
                    channels,
                }
            })
            .collect();
        if let Ok(mut m) = shared.members.lock() {
            *m = view;
        }
    }

    /// Application messaging over the shared cluster: one `ClusterMsg::App`
    /// frame per send, on the same outbound queue as sessions and WebSockets.
    struct ClusterAppTransport {
        shared: Arc<SharedState>,
    }

    impl cfml_vm::cluster_bus::ClusterTransport for ClusterAppTransport {
        fn node_name(&self) -> String {
            self.shared.node_name.clone()
        }

        fn started_ms(&self) -> u64 {
            self.shared.started_ms
        }

        fn members(&self) -> Vec<cfml_vm::cluster_bus::Member> {
            let mut view = self.shared.members.lock().map(|m| m.clone()).unwrap_or_default();
            // This node's own entry reflects its channel set NOW, ahead of the
            // gossip round trip.
            let mine = self.shared.channels.lock().map(|c| c.clone()).unwrap_or_default();
            match view.iter_mut().find(|m| m.name == self.shared.node_name) {
                Some(me) => {
                    me.channels = mine;
                    me.started_ms = self.shared.started_ms;
                }
                None => view.push(cfml_vm::cluster_bus::Member {
                    name: self.shared.node_name.clone(),
                    started_ms: self.shared.started_ms,
                    channels: mine,
                }),
            }
            view
        }

        fn publish(&self, channel: &str, payload: Vec<u8>) {
            // Blocking-capable send: application messages are state (a cache
            // clear), not best-effort like a WebSocket frame. The caller is a VM
            // thread, never the runtime, so waiting for queue space is safe.
            if self
                .shared
                .tx
                .blocking_send(ClusterMsg::App { channel: channel.to_string(), payload })
                .is_err()
            {
                eprintln!("[cluster] outbound queue closed; application message dropped");
            }
        }

        fn set_channels(&self, channels: Vec<String>) {
            if let Ok(mut c) = self.shared.channels.lock() {
                *c = channels;
            }
            let _ = self.shared.meta_tx.send(());
        }
    }

    /// Thin session-store handle over a [`ClusterNode`].
    pub struct ClusterStore {
        shared: Arc<SharedState>,
    }

    impl ClusterStore {
        /// Encode the local doc's incremental change since the last call
        /// and enqueue a Delta for broadcast.
        fn broadcast_delta(&self, id: &str, doc: &mut automerge::AutoCommit) {
            let change = doc.save_incremental();
            if change.is_empty() {
                return;
            }
            let msg = ClusterMsg::Session(SessionMsg::Delta {
                id: id.to_string(),
                change,
            });
            // try_send: if the queue is full, drop the message — anti-entropy
            // will catch it on the next push/pull.
            if let Err(e) = self.shared.tx.try_send(msg) {
                eprintln!(
                    "[session/cluster] outbound queue full or closed, dropping delta: {}",
                    e
                );
            }
        }

        fn broadcast_tombstone(&self, id: &str) {
            let msg = ClusterMsg::Session(SessionMsg::Tombstone { id: id.to_string() });
            let _ = self.shared.tx.try_send(msg);
        }
    }

    impl SessionStore for ClusterStore {
        // Serializes session data across the cluster (Automerge) — data values
        // only (issue #236).
        fn persists_by_serialization(&self) -> bool {
            true
        }

        fn get(&self, app: &str, id: &str) -> Option<SessionData> {
            let key = composite_key(app, id);
            let docs = self.shared.docs.lock().ok()?;
            let doc = docs.get(&key)?;
            let s = read_session(doc)?;
            // Read-path exactness (G1): an expired session reads as absent the
            // instant it times out, independent of the reaper sweep. We don't
            // remove here (would need a write lock + tombstone broadcast);
            // `take_expired` reclaims it on the next reaper tick.
            let now = now_unix_secs();
            if now.saturating_sub(s.last_accessed_secs) > s.timeout_secs {
                return None;
            }
            Some(s)
        }

        /// Session-fixation guard: only an id some live session already uses
        /// may be adopted under another application. Every node holds the full
        /// replicated set, so this is a local scan (on the miss path only).
        fn id_issued(&self, id: &str) -> bool {
            let now = now_unix_secs();
            let Ok(docs) = self.shared.docs.lock() else { return false };
            docs.iter().any(|(k, doc)| {
                id_from_key(k) == id
                    && read_session(doc).is_some_and(|s| {
                        now.saturating_sub(s.last_accessed_secs) <= s.timeout_secs
                    })
            })
        }

        /// Every node holds the full replicated set, so the count is local
        /// and exact; expired records (not yet reaped) are skipped.
        fn session_count(&self) -> Option<usize> {
            let now = now_unix_secs();
            let docs = self.shared.docs.lock().ok()?;
            Some(
                docs.values()
                    .filter_map(read_session)
                    .filter(|s| now.saturating_sub(s.last_accessed_secs) <= s.timeout_secs)
                    .count(),
            )
        }

        fn set(&self, app: &str, id: &str, data: SessionData) {
            let key = composite_key(app, id);
            let mut docs = match self.shared.docs.lock() {
                Ok(d) => d,
                Err(_) => return,
            };
            let doc = docs
                .entry(key.clone())
                .or_insert_with(automerge::AutoCommit::new);
            if let Err(e) = write_session(doc, &data) {
                eprintln!("[session/cluster] write_session failed: {}", e);
                return;
            }
            self.broadcast_delta(&key, doc);
        }

        fn remove(&self, app: &str, id: &str) {
            let key = composite_key(app, id);
            if let Ok(mut docs) = self.shared.docs.lock() {
                docs.remove(&key);
            }
            if let Ok(mut t) = self.shared.tombstones.lock() {
                t.insert(key.clone(), Instant::now());
            }
            self.broadcast_tombstone(&key);
        }

        fn rotate(&self, app: &str, old_id: &str, new_id: &str) {
            let existing = {
                let docs = match self.shared.docs.lock() {
                    Ok(d) => d,
                    Err(_) => return,
                };
                docs.get(&composite_key(app, old_id)).and_then(read_session)
            };
            if let Some(data) = existing {
                self.set(app, new_id, data);
                self.remove(app, old_id);
            }
        }

        fn take_expired(
            &self,
            now_secs: u64,
        ) -> Vec<(String, String, ValueMap)> {
            // Doc keys are composite `(app, id)`; collect the expired keys.
            let expired_keys: Vec<String> = match self.shared.docs.lock() {
                Ok(docs) => docs
                    .iter()
                    .filter_map(|(key, doc)| {
                        let s = read_session(doc)?;
                        if now_secs.saturating_sub(s.last_accessed_secs) > s.timeout_secs {
                            Some(key.clone())
                        } else {
                            None
                        }
                    })
                    .collect(),
                Err(_) => return Vec::new(),
            };
            let mut out = Vec::with_capacity(expired_keys.len());
            for key in expired_keys {
                let drained = {
                    let docs = match self.shared.docs.lock() {
                        Ok(d) => d,
                        Err(_) => continue,
                    };
                    docs.get(&key)
                        .and_then(read_session)
                        .map(|s| (s.app_name, s.variables))
                };
                if let Some((app_name, vars)) = drained {
                    // Report the bare id (the reaper routes onSessionEnd by
                    // app_name), but evict + tombstone by the composite key.
                    out.push((app_name, id_from_key(&key).to_string(), vars));
                    if let Ok(mut docs) = self.shared.docs.lock() {
                        docs.remove(&key);
                    }
                    if let Ok(mut t) = self.shared.tombstones.lock() {
                        t.insert(key.clone(), Instant::now());
                    }
                    self.broadcast_tombstone(&key);
                }
            }
            out
        }

        fn next_expiry(&self, _now_secs: u64) -> Option<u64> {
            let docs = self.shared.docs.lock().ok()?;
            docs.values()
                .filter_map(read_session)
                .map(|s| s.last_accessed_secs.saturating_add(s.timeout_secs))
                .min()
        }
    }

    /// WebSocket fan-out broker over the shared cluster. Each published
    /// [`BrokerMsg`] is `serde_json`-encoded (the payload is a dynamic
    /// `CfmlValue`) and enqueued as `ClusterMsg::Ws` on the same outbound queue
    /// the session store uses — one gossip cluster, two subsystems.
    pub struct ClusterWsBroker {
        shared: Arc<SharedState>,
    }

    impl std::fmt::Debug for ClusterWsBroker {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("ClusterWsBroker")
                .field("node", &self.shared.node_name)
                .finish()
        }
    }

    impl Broker for ClusterWsBroker {
        fn publish(&self, msg: BrokerMsg) {
            let json = match serde_json::to_string(&msg) {
                Ok(j) => j,
                Err(e) => {
                    eprintln!("[cluster/ws] failed to encode broker message: {}", e);
                    return;
                }
            };
            // try_send: drop on overflow (best-effort fan-out, like the session
            // path) — a dropped WS frame is a missed realtime message, not state
            // corruption, and history/replay covers reconnects.
            let _ = self.shared.tx.try_send(ClusterMsg::Ws(json));
        }
    }

    /// The cluster bus carries every session document, so membership must
    /// require the shared key: same key → the nodes converge; a node with a
    /// different key is never admitted.
    #[cfg(test)]
    mod encryption_tests {
        use super::*;
        use crate::session::discovery::{Discovery, StaticSeeds};

        /// Nodes bind `127.0.0.1:0`: memberlist binds TCP on port 0 itself (and UDP
        /// on the same port, retrying with a fresh one on a collision), so there
        /// is no pick-then-bind window. A peer's port is read back from the
        /// running node (`listen_addr()`).
        async fn node(
            name: &str,
            seed: Option<u16>,
            key: &str,
        ) -> ClusterNode {
            let seeds: Vec<String> = seed.map(|p| format!("127.0.0.1:{p}")).into_iter().collect();
            ClusterNode::start(
                "127.0.0.1:0",
                Discovery::Static(StaticSeeds::new(&seeds)),
                name.to_string(),
                None,
                Some(key.parse().unwrap()),
            )
            .await
            .unwrap()
        }

        async fn members_after(n: &ClusterNode, want: usize) -> usize {
            let t = n.app_transport();
            for _ in 0..60 {
                if t.members().len() >= want {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            t.members().len()
        }

        const KEY_A: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
        const KEY_B: &str = "HxwdHhscGRgXFhUUExIREA8ODQwLCgkIBwYFBAMCAQA=";

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn members_with_the_same_key_converge() {
            let a = node("enc-a", None, KEY_A).await;
            let _b = node("enc-b", Some(a.listen_addr().port()), KEY_A).await;
            assert_eq!(members_after(&a, 2).await, 2, "same-key nodes did not converge");
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_node_with_another_key_is_not_admitted() {
            let a = node("key-a", None, KEY_A).await;
            let _intruder = node("key-b", Some(a.listen_addr().port()), KEY_B).await;
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            assert_eq!(a.app_transport().members().len(), 1, "a wrong-key node joined");
        }
    }
}

#[cfg(feature = "cluster")]
pub use inner::ClusterNode;
