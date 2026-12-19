#!/usr/bin/env bash
# A/B two rustcfml binaries on bench_builtins.cfm and (optionally) compare peak memory.
#
#   bench/builtins/ab.sh BASE_BIN NEW_BIN [--mem] [--rounds N]
#
# CPU: runs bench_builtins.cfm in interleaved legs  A B B A A B B A ...
# (N rounds of ABBA, default 2 => 4 legs per binary), then per scenario prints
# the median of each binary, the A-to-A spread (the noise floor: two runs of the
# SAME binary), and the delta. A delta no larger than the spread is marked "~"
# (noise) — do not quote it as a result. Check the load average first; on a
# busy machine even the spread is not trustworthy.
#
# --mem: peak RSS (GNU time %M, median of 3) of one operation at a large size,
# per binary, with a build-only control run so the array/list/struct's own
# memory can be subtracted. Needs GNU time (/usr/bin/time -f); Linux only.
set -u -o pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
BASE="${1:?usage: ab.sh BASE_BIN NEW_BIN [--mem] [--rounds N]}"
NEW="${2:?usage: ab.sh BASE_BIN NEW_BIN [--mem] [--rounds N]}"
shift 2
MEM=0; ROUNDS=2
while [ $# -gt 0 ]; do
  case "$1" in
    --mem) MEM=1 ;;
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
  "$bin" "$HERE/bench_builtins.cfm" | sed "s/^/$1 /" >> "$TMP/legs.txt" \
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

[ "$MEM" = 1 ] || exit 0
TIME=/usr/bin/time
[ -x "$TIME" ] || { echo "--mem needs GNU $TIME" >&2; exit 1; }

# scenario files: name | size | setup | operation
ARR='a = []; for (i = 1; i <= N; i++) a.append( "Item" & ((i * 7919) % int(N/2)) & (i % 3 == 0 ? "X" : "x") );'
NUM='a = []; for (i = 1; i <= N; i++) a.append( (i * 7919) % 10007 ); l = a.toList();'
STR='s = {}; for (i = 1; i <= N; i++) s["Key" & i & (i % 2 ? "a" : "A")] = i;'
mk() { # name size setup op
  printf '<cfscript>\n%s\n%s\nwriteOutput(1);\n</cfscript>\n' "$3" "$4" | sed "s/\bN\b/$2/g" > "$TMP/$1.cfm"
}
mk build_arrdedup    200000  "$ARR"                         ""
mk op_arrdedup       200000  "$ARR"                         'r = a.removeDuplicates();'
mk build_listdedup   200000  "$ARR l = a.toList(); a = [];" ""
mk op_listdedup      200000  "$ARR l = a.toList(); a = [];" 'r = listRemoveDuplicates(l);'
mk build_listnum     1000000 "$NUM"                         ""
mk op_listnum        1000000 "$NUM"                         'r = listSort(l, "numeric");'
mk build_listnocase  1000000 "$ARR l = a.toList(); a = [];" ""
mk op_listnocase     1000000 "$ARR l = a.toList(); a = [];" 'r = listSort(l, "textnocase");'
mk build_struct      500000  "$STR"                         ""
mk op_struct         500000  "$STR"                         'r = structToSorted(s, "textnocase");'
mk build_arrnum      1000000 "$NUM"                         ""
mk op_arrnum         1000000 "$NUM"                         'arraySort(a, "numeric");'
mk build_arrstr      1000000 "$ARR"                         ""
mk op_arrtext        1000000 "$ARR"                         'arraySort(a, "text");'
mk op_arrnocase      1000000 "$ARR"                         'arraySort(a, "textnocase");'

peak() { for _ in 1 2 3; do "$TIME" -f %M "$1" "$2" 2>&1 >/dev/null | tail -1; done | sort -n | sed -n 2p; }
printf '\n%-14s %10s %10s %10s %10s %10s\n' "peak RSS (MB)" "build" "base op" "new op" "base +" "new +"
for pair in "arrdedup:build_arrdedup:op_arrdedup" "listdedup:build_listdedup:op_listdedup" \
            "listnum:build_listnum:op_listnum" "listnocase:build_listnocase:op_listnocase" \
            "struct:build_struct:op_struct" "arrnum:build_arrnum:op_arrnum" \
            "arrtext:build_arrstr:op_arrtext" "arrnocase:build_arrstr:op_arrnocase"; do
  IFS=: read -r name bld op <<<"$pair"
  bb=$(peak "$BASE" "$TMP/$bld.cfm"); ob=$(peak "$BASE" "$TMP/$op.cfm"); on=$(peak "$NEW" "$TMP/$op.cfm")
  printf '%-14s %10d %10d %10d %10d %10d\n' "$name" $((bb/1024)) $((ob/1024)) $((on/1024)) $(((ob-bb)/1024)) $(((on-bb)/1024))
done
echo "('+' = peak above the build-only control, i.e. what the operation itself adds)"
