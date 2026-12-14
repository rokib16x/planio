#!/usr/bin/env bash
# Median execution time of each query in scripts/perf/explain.sql (RUNS runs, default 5).
#   DATABASE_URL=postgres://… scripts/perf/timings.sh
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
runs=${RUNS:-5}
for i in $(seq 1 "$runs"); do
  psql "$DATABASE_URL" -X -f "$here/explain.sql" 2>&1 \
    | awk '/^== /{q=$0} /Execution Time/{print q "\t" $3}'
done | awk -F'\t' '
  { k = $1; n[k]++; v[k, n[k]] = $2 + 0 }
  END {
    for (k in n) {
      # insertion sort (portable awk has no asort)
      for (i = 2; i <= n[k]; i++) {
        x = v[k, i]; j = i - 1
        while (j > 0 && v[k, j] > x) { v[k, j + 1] = v[k, j]; j-- }
        v[k, j + 1] = x
      }
      printf "%-62s %9.2f ms\n", k, v[k, int((n[k] + 1) / 2)]
    }
  }' | sort -t. -k1,1n
