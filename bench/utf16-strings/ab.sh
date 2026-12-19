#!/usr/bin/env bash
# A/B two rustcfml binaries on bench_utf16_strings.cfm.
#
#   bench/utf16-strings/ab.sh BASE_BIN NEW_BIN [--rounds N]
#
# CPU: runs bench_utf16_strings.cfm in interleaved legs  A B B A A B B A ...
# (N rounds of ABBA, default 2 => 4 legs per binary), then per scenario prints
# the median of each binary, the A-to-A spread (the noise floor: two runs of the
# SAME binary), and the delta. A delta no larger than the spread is marked "~"
# (noise) — do not quote it as a result. Check the load average first; on a
# busy machine even the spread is not trustworthy.
#
set -u -o pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
BASE="${1:?usage: ab.sh BASE_BIN NEW_BIN [--rounds N]}"
NEW="${2:?usage: ab.sh BASE_BIN NEW_BIN [--rounds N]}"
shift 2
ROUNDS=2
while [ $# -gt 0 ]; do
  case "$1" in
    --rounds) ROUNDS="$2"; shift ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
  esac
  shift
done
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
echo "load average: $(cut -d' ' -f1-3 /proc/loadavg 2>/dev/null || uptime)"

leg() { # leg A|B index
  local bin="$BASE"; [ "$1" = B ] && bin="$NEW"
  # A crashed or missing binary must abort the run: otherwise the summary is built
  # from whatever legs did succeed and can look like a (fake) win.
  "$bin" "$HERE/bench_utf16_strings.cfm" | sed "s/^/$1 /" >> "$TMP/legs.txt" \
    || { echo "leg $1 failed: $bin" >&2; exit 1; }
}
: > "$TMP/legs.txt"
for _ in $(seq 1 "$ROUNDS"); do
  for l in A B B A; do leg "$l"; done
done

awk '
function median(arr, n,   i, j, t, s) {  # arr is 1..n, insertion sort
  for (i = 2; i <= n; i++) { t = arr[i]; for (j = i - 1; j >= 1 && arr[j] > t; j--) arr[j+1] = arr[j]; arr[j+1] = t }
  return (n % 2) ? arr[(n+1)/2] : (arr[n/2] + arr[n/2+1]) / 2
}
{ if (index($2, "=") == 0) next
  split($2, kv, "="); k = kv[1]; v = kv[2] + 0
  if (!(k in seen)) { seen[k] = 1; order[++no] = k }
  if ($1 == "A") { na[k]++; a[k, na[k]] = v } else { nb[k]++; b[k, nb[k]] = v } }
END {
  printf "%-28s %9s %9s %8s %8s\n", "scenario", "base ms", "new ms", "A-A gap", "delta"
  for (i = 1; i <= no; i++) { k = order[i]
    delete ta; delete tb; amin = 1e18; amax = 0
    for (j = 1; j <= na[k]; j++) { ta[j] = a[k, j]; if (ta[j] < amin) amin = ta[j]; if (ta[j] > amax) amax = ta[j] }
    for (j = 1; j <= nb[k]; j++) tb[j] = b[k, j]
    ma = median(ta, na[k]); mb = median(tb, nb[k]); gap = amax - amin
    d = (ma > 0) ? (mb - ma) / ma * 100 : 0
    d_abs = (mb > ma) ? mb - ma : ma - mb
    mark = (d_abs <= gap || d_abs < 2) ? "  ~" : ""
    printf "%-28s %9.0f %9.0f %8.0f %7.1f%%%s\n", k, ma, mb, gap, d, mark
  }
  print "\n(~ = delta within the A-to-A gap: noise, not a result)"
}' "$TMP/legs.txt"

