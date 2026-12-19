# Builtins A/B benchmark

Compares two `rustcfml` binaries (typically `origin/main` vs a PR) on the
builtins whose cost depends on collection size: `arraySort`, `left`/`right`/`mid`,
`arr.removeDuplicates()`, `listRemoveDuplicates`, `listSort`, `structToSorted`.

```bash
# 1. build both sides (release, same toolchain, same flags)
git worktree add ../rustcfml-base origin/main
(cd ../rustcfml-base && cargo build --release)
cargo build --release

# 2. CPU, interleaved A B B A A B B A, with the noise floor
bench/builtins/ab.sh ../rustcfml-base/target/release/rustcfml target/release/rustcfml

# 3. peak memory of one big operation per function (Linux, GNU time)
bench/builtins/ab.sh ../rustcfml-base/target/release/rustcfml target/release/rustcfml --mem
```

## Reading the output

- `base ms` / `new ms` are medians over the legs of each binary.
- `A-A gap` is the spread between runs of the **same** binary — the noise floor.
  A delta no larger than the gap is printed with `~` and is not a result.
- Scenarios are named `<function>_<size>_x<repetitions>`. Each function runs at a
  **low** size (0–10 elements, many repetitions: per-call overhead), an **expected**
  size (100–1,000) and a **high** size (10k–50k), so a change that wins at one end
  cannot hide a loss at the other.
- Scenarios commented `control` exercise a path the change does not touch; they
  should show no delta. If they do, the machine is noisy or the build differs.
- `--mem` reports peak RSS (median of 3) of the operation, and the amount *above*
  a build-only control run (the data structure's own memory), per binary.

## Making the numbers trustworthy

- Check the load average (printed first) before believing a small delta; on a
  busy machine even the A-A gap is unreliable. Re-run rather than quote a noisy leg.
- Build both binaries identically. Different toolchains or profiles invalidate
  the comparison.
- Input is deterministic (`(i * 7919) % k`, never `rand()`): both binaries sort the
  same data.
- Repetition counts keep each scenario above ~50 ms. If you add a scenario, size
  it the same way; a shorter one measures the clock.
