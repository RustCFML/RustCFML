# UTF-16 code-unit string benchmark

A/B for the position-based string BIFs (`len`, `mid`, `left`, `right`, `find`,
`findNoCase`, `reFind`, `asc`/`chr`, `&`, `serializeJSON`) after strings were made to
count UTF-16 code units. ASCII and BMP-only text must show no delta; the `wide_*`
scenarios (astral characters) pay for unit translation by design.

```bash
git worktree add ../rustcfml-base origin/main
(cd ../rustcfml-base && cargo build --release) && cargo build --release
bench/utf16-strings/ab.sh ../rustcfml-base/target/release/rustcfml target/release/rustcfml
```

Interleaved `A B B A A B B A` legs; `A-A gap` is the spread between runs of the same
binary (the noise floor) and a delta within it is marked `~`. Check the printed load
average first.
