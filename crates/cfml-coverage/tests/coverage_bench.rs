//! Micro-benchmark of the recorder's hit path: `cargo test --release -p cfml-common --test
//! coverage_bench -- --ignored --nocapture`. Prints ns per hit; asserts nothing (a timing is not a test).

use cfml_coverage::{self as cov, Pos, Site, SiteKind};
use std::time::Instant;

fn p(offset: u32) -> Pos {
    Pos { line: 1, column: offset, offset }
}

fn site(file: u32, at: u32) -> u32 {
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

const HITS: u64 = 1_000_000;

fn run(threads: usize, file: u32, s: u32, request: bool, tag: &str) {
    let t = Instant::now();
    let hs: Vec<_> = (0..threads)
        .map(|i| {
            let tag = format!("{tag}-{i}");
            std::thread::spawn(move || {
                if request {
                    cov::begin_request(&tag).unwrap();
                }
                for _ in 0..HITS {
                    cov::hit(file, s);
                }
                if request {
                    cov::end_request(&tag);
                }
            })
        })
        .collect();
    for h in hs {
        h.join().unwrap();
    }
    let el = t.elapsed();
    let total = HITS * threads as u64;
    println!(
        "{:<34} {} thread(s): {:>7.1} ns/hit per thread, wall {:>8.1} ms for {} hits",
        tag,
        threads,
        el.as_nanos() as f64 / HITS as f64,
        el.as_secs_f64() * 1000.0,
        total
    );
    for i in 0..threads {
        cov::release_request(&format!("{tag}-{i}"));
    }
}

#[test]
#[ignore]
fn hit_path_cost() {
    cov::enable();
    cov::start();
    let f = cov::begin_file("/nonexistent/bench.cfm");
    let s = site(f, 0);
    for round in 0..2 {
        println!("-- round {round}");
        cov::stop(); // coverage OFF: the probe's early return
        run(1, f, s, false, "off (COUNTING false)");
        cov::start();
        run(1, f, s, false, "global counter, no request");
        run(4, f, s, false, "global counter, no request");
        run(1, f, s, true, "request capture");
        run(4, f, s, true, "request capture (own request each)");
    }
}
