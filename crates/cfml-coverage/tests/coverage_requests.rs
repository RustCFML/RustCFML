//! Per-request coverage of the recorder (contract 10.6, 10.8 P5/P6). The recorder is
//! process-wide, so everything runs as ONE test in this process, step by step.

use cfml_coverage::{self as cov, FileView, Pos, Site, SiteKind};
use std::time::Duration;

fn p(offset: u32) -> Pos {
    Pos { line: 1, column: offset, offset }
}

fn statement(file: u32, at: u32) -> u32 {
    cov::add_site(
        file,
        Site {
            kind: SiteKind::Statement,
            start: p(at),
            end: p(at + 1),
            decision: "",
            decision_start: p(0),
            label: "",
            arm: 0,
            measurable: true,
            condition: None,
            part: None,
            whole: None,
            decision_end: 0,
        },
    )
}

/// Hits of the statement starting at `at`, in what `view` found (None: no such file / statement).
fn hits(view: FileView, at: u32) -> Option<u64> {
    match view {
        FileView::Measured(r) => r.statements.iter().find(|s| s.start.offset == at).map(|s| s.hits),
        _ => None,
    }
}

const PATH: &str = "/nonexistent/cov-requests/a.cfm";

#[test]
fn requests_are_counted_apart_and_folded_once() {
    cov::enable();
    cov::start();
    let f = cov::begin_file(PATH);
    let (s0, s1) = (statement(f, 0), statement(f, 10));
    let global = |at| hits(cov::view_of(PATH, 0), at);
    let of = |id: &str, at| hits(cov::view_of_request(PATH, 0, id), at);

    // outside any request: global
    cov::hit(f, s0);
    assert_eq!(global(0), Some(1));
    assert_eq!(cov::requests_running(), 0);

    // an open request counts for itself; a global read does not include it
    cov::begin_request("r1").unwrap();
    assert_eq!(cov::current_request(), "r1");
    assert_eq!(cov::requests_running(), 1);
    cov::hit(f, s0);
    cov::hit(f, s0);
    cov::hit(f, s1);
    assert_eq!(of("r1", 0), Some(2), "a running request reads what it has counted so far");
    assert_eq!(global(0), Some(1), "a global read excludes a running request");
    assert_eq!(global(10), Some(0));
    // live global read adds it, and goes back when switched off
    cov::set_live_global_read(true);
    assert_eq!(global(0), Some(3));
    assert_eq!(global(10), Some(1));
    cov::set_live_global_read(false);
    assert_eq!(global(0), Some(1));

    // a beginning on a thread that is in a request, and on a running id, is refused
    assert!(cov::begin_request("r2").is_err());

    // the end folds it once, whatever the number of ends
    assert!(cov::end_request("r1"));
    assert!(cov::end_request("r1"));
    assert_eq!(cov::requests_running(), 0);
    assert_eq!(cov::current_request(), "");
    assert_eq!(global(0), Some(3), "folded: 1 + 2");
    assert_eq!(of("r1", 0), Some(2), "the finished report is kept");
    // a hit after the end is global again
    cov::hit(f, s1);
    assert_eq!(global(10), Some(2));
    assert_eq!(of("r1", 10), Some(1));

    // an unknown id is a request that ran nothing; release is idempotent and a no-op for unknown ids
    assert_eq!(of("nope", 0), Some(0));
    assert!(!cov::end_request("nope"));
    cov::release_request("nope");
    cov::release_request("r1");
    cov::release_request("r1");
    assert_eq!(of("r1", 0), Some(0), "released: answers as a request that ran nothing");
    assert!(cov::request_ids().is_empty());

    // a request keeps its own counters when the file is recompiled (forgotten globally)
    cov::begin_request("r3").unwrap();
    cov::hit(f, s0);
    assert_eq!(cov::forget_file(PATH), 1);
    cov::hit(f, s0); // compiled code that still runs goes on counting for its request
    assert_eq!(of("r3", 0), Some(2), "P5: the running request keeps what it recorded");
    let f2 = cov::begin_file(PATH);
    let t0 = statement(f2, 0);
    cov::hit(f2, t0);
    assert_eq!(of("r3", 0), Some(3), "the recompiled file adds to the same source position");
    cov::end_request("r3");
    assert_eq!(global(0), Some(1), "only what ran in the file that is still known is folded, once");

    // stop() adds a running request once; its end adds nothing more
    cov::begin_request("r4").unwrap();
    cov::hit(f2, t0);
    cov::stop();
    assert_eq!(global(0), Some(2));
    assert_eq!(cov::requests_running(), 1, "it is still running");
    cov::end_request("r4");
    assert_eq!(global(0), Some(2), "not added a second time");
    assert_eq!(of("r4", 0), Some(1));
    cov::start();

    // start() forgets the finished reports; a request still running ends into its own capture
    cov::begin_request("r5").unwrap();
    cov::hit(f2, t0);
    cov::start();
    assert_eq!(cov::request_ids(), vec!["r5".to_string()]);
    cov::end_request("r5");
    assert_eq!(global(0), Some(0), "an orphan is not folded into the new capture");
    cov::release_request("r5");

    // tasks: the handle of the request is taken on the spawning thread, adopted on another
    cov::begin_request("r6").unwrap();
    let h = cov::request_handle().expect("a request is open");
    let t = std::thread::spawn(move || {
        let _g = cov::adopt_request(h).expect("the request has not ended");
        cov::hit(f2, t0);
        cov::hit(f2, t0);
    });
    t.join().unwrap();
    assert_eq!(of("r6", 0), Some(2), "the task is credited to the request");
    assert_eq!(global(0), Some(0));
    // after the end a task is not credited any more
    let h = cov::request_handle().unwrap();
    cov::end_request("r6");
    assert_eq!(global(0), Some(2));
    assert!(cov::adopt_request(h).is_none());
    assert_eq!(cov::requests_running(), 0, "the task guard of a joined task is gone");

    // requests on parallel threads do not mix
    cov::start();
    let threads: Vec<_> = (0..4)
        .map(|i| {
            std::thread::spawn(move || {
                let id = format!("par-{i}");
                cov::begin_request(&id).unwrap();
                for _ in 0..1000 * (i + 1) {
                    cov::hit(f2, t0);
                }
                cov::end_request(&id);
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    for i in 0..4u64 {
        assert_eq!(of(&format!("par-{i}"), 0), Some(1000 * (i + 1)));
    }
    assert_eq!(global(0), Some(10_000));

    // the cap and the TTL are constants of the recorder
    assert_eq!(cov::MAX_FINISHED_REQUESTS, 256);
    assert_eq!(cov::REQUEST_TTL, Duration::from_secs(600));
    for i in 0..300 {
        let id = format!("cap-{i}");
        cov::begin_request(&id).unwrap();
        cov::end_request(&id);
    }
    assert!(cov::request_ids().len() <= cov::MAX_FINISHED_REQUESTS, "{}", cov::request_ids().len());
    assert!(!cov::request_ids().contains(&"cap-0".to_string()), "the oldest goes first");
    assert!(cov::request_ids().contains(&"cap-299".to_string()));

    // automatic mode: a request scope begins one, and ends it with the request
    cov::set_per_request_auto(true);
    {
        let _scope = cov::request_scope();
        let id = cov::current_request();
        assert!(id.starts_with("auto-"), "{id}");
        cov::hit(f2, t0);
        assert_eq!(of(&id, 0), Some(1));
    }
    assert_eq!(cov::current_request(), "");
    cov::set_per_request_auto(false);
    // an explicit request left open ends with its request
    {
        let _scope = cov::request_scope();
        cov::begin_request("left-open").unwrap();
    }
    assert!(!cov::request_running("left-open"));
    assert_eq!(cov::requests_running(), 0);
}
