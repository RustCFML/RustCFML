# Case-insensitive scan benchmark

A/B for `arrayDelete`, `arrayDeleteNoCase`, `listFindNoCase`, `listContainsNoCase`
and `structFindValue`, each at low / expected / high sizes (1 to 20,000 items).

```bash
git worktree add ../rustcfml-base origin/main
(cd ../rustcfml-base && cargo build --release) && cargo build --release
bench/nocase-scans/ab.sh ../rustcfml-base/target/release/rustcfml target/release/rustcfml
```

Interleaved `A B B A A B B A` legs; `A-A gap` is the spread between runs of the same
binary (the noise floor) and a delta within it is marked `~`. The scans are forced to
their worst case (match last, or no match) so the whole input is visited. The
`*_control` scenario calls a path this change does not touch and should show no delta.
Check the printed load average first; build both binaries identically.
