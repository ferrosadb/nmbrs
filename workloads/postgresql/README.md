# SQL conformance and latency with nmbrs

Run the same ordered cases on PostgreSQL and a PostgreSQL-wire target. Use
**two isolated, disposable local clusters** per trial, with a fresh data
directory for each. The upstream scripts change global roles, databases,
tablespaces, settings, and files. A separate database on a shared cluster
is insufficient. Use a dedicated OS user or throwaway VM. Only use trusted
source and binaries. The runner checks the Git revision and tracked inputs,
but provides no sandbox for SQL, psql commands, or native regression libraries.

## Inputs

- [SQLTest](https://github.com/elliotchance/sqltest/tree/1951ddffaef7943c4efd68926a1e7b90b746eca9)
  supplies 743 generated cases in 135 feature files. SQLTest uses the MIT license.
- [PostgreSQL regression SQL](https://github.com/postgres/postgres/tree/0052a0b245d5c15a5d68dbd112ef860718ae78f9/src/test/regress/sql)
  supplies 243 scheduled scripts and two extra scripts under the PostgreSQL License.
  Use the psql executable and regress shared library built from that tree.
  The driver requires all 245 files, including numeric_big and reindex_catalog.
- Build the fork with
  `cargo build --locked -p nmbrs --bin nmbrs`. The database under test should
  use its release build for timing.

From the fork root, fetch the exact inputs into a separate folder. For example,
on a Unix host with PostgreSQL's build dependencies installed:

```sh
root=$(pwd)
lab=$(mktemp -d)
git clone https://github.com/elliotchance/sqltest "$lab/sqltest"
git -C "$lab/sqltest" checkout --detach 1951ddffaef7943c4efd68926a1e7b90b746eca9
git clone https://github.com/postgres/postgres "$lab/postgres"
git -C "$lab/postgres" checkout --detach 0052a0b245d5c15a5d68dbd112ef860718ae78f9
(cd "$lab/postgres" && ./configure --prefix="$lab/pg" && make -j4 && make install && make -C src/test/regress all)
cargo test --locked -p xtask --example pg_surface
cargo build --locked -p xtask --example pg_surface
surface="${CARGO_TARGET_DIR:-$root/target}/debug/examples/pg_surface"
nmbrs="${CARGO_TARGET_DIR:-$root/target}/debug/nmbrs"
```

## Run a pair

Start the disposable servers on loopback or add --host with a private IPv4 address on an isolated lab network. The pg adapter uses plaintext transport. Keep its port private. The regression worker always listens on loopback. For remote psql tests, put src/test/regress including the data files and built shared library at the same absolute path on the database machine. Provide the same absolute output directories there for server-side file operations. Use matching client permissions
and empty databases named sqltest and regression. PostgreSQL needs an
administrative role. Put each password in its own private file with mode
0600. Supply the paths, never the passwords, to the runner. PostgreSQL
should be able to access the data and library in src/test/regress.
Use --libdir for an out-of-tree regression library.

```sh
cd "$root/workloads/postgresql"
pair() {
  trial=$1
  for suite in sqltest regress; do
    db=sqltest; src="$lab/sqltest"
    if [ "$suite" = regress ]; then db=regression; src="$lab/postgres"; fi
    for side in "$2" "$3"; do
      if [ "$side" = ref ]; then port=$REF_PORT; user=$REF_USER; pw=$REF_PASSFILE
      else port=$TARGET_PORT; user=$TARGET_USER; pw=$TARGET_PASSFILE; fi
      "$surface" run "$suite" --disposable --source "$src" \
        --nmbrs "$nmbrs" --psql "$lab/pg/bin/psql" \
        --port "$port" --user "$user" --password-file "$pw" --db "$db" \
        --out "$lab/$trial/$side-$suite" || return 1
    done
    "$surface" compare "$lab/$trial/ref-$suite" "$lab/$trial/target-$suite" \
      --out "$lab/$trial/diff-$suite" || test -s "$lab/$trial/diff-$suite/summary.json" || return 1
  done
}
pair 1 ref target
```

Stop and discard the servers after the trial. Repeat on fresh clusters
with `pair 2 target ref`, then `pair 3 ref target`. Always check
summary.json and run.json. Every run uses a new output directory. Keep
outputs private. They include SQL, echoed results, server details and
paths. The generated surface.yaml and nmbrs session are in each run folder.

## Compare timing

```sh
for suite in sqltest regress; do
  "$surface" latency --pair "$lab/1/ref-$suite" "$lab/1/target-$suite" \
    --pair "$lab/2/ref-$suite" "$lab/2/target-$suite" \
    --pair "$lab/3/ref-$suite" "$lab/3/target-$suite" \
    --out "$lab/score-$suite"
done
"$surface" report --source "$lab/sqltest" --postgres "$lab/postgres" --sql "$lab/1/diff-sqltest" \
  --regress "$lab/1/diff-regress" --sql-time "$lab/score-sqltest" \
  --regress-time "$lab/score-regress" --label "Pair 1 correctness, three-pair timing" \
  --out "$lab/report.html"
```

Run `pg_surface report` without either timing option for a single correctness pair.
The compare command exits 1 on differences, 2 on incomplete cases.
Latency exits 1 for any slow case and 2 for missing coverage when there
are no slow cases. Missing, duplicate or reordered records invalidate the
comparison. A successful invocation of run alone only confirms dispatch.

## What the numbers mean

- SQLTest uses native pg simple operations on one connection, one cycle per
  statement. An explicit BEGIN and final ROLLBACK reproduce the original
  driver's per-case transaction while reusing the connection. Cases starting
  their own transaction omit the synthetic BEGIN. The first server error
  determines the case result. Earlier responses, column names, text values,
  nulls, affected counts and SQLSTATEs are compared. Rejected cases with
  matching errors are counted separately from successful cases. A reused
  connection can retain nontransactional session settings.
- Each regression script is an ordered nmbrs HTTP operation to a temporary
  loopback worker. The worker accepts only the next pinned script ID under
  a random run token. It launches psql with the entire file, including COPY,
  reconnects, variables and meta commands. Replay is serial in schedule
  order with the extras last. Run through `pg_surface run` because the local worker
  lives only for that run. HTTP 200 records dispatch. Script exit, echoed
  output, query results and source-line SQLSTATEs determine conformance.
  This is differential testing against a running reference. It does not
  reproduce parallel pg_regress scheduling or select platform-specific
  golden files. Formatting, environment, volatile values and failed setup
  can all cause transcript differences. A script can have thousands of
  statements. An interrupted script is incomplete even if later scripts run.
- For each conformant case, compare the median of target client times with
  the reference median. A strict ratio above 1.20 is a performance issue.
  The latency.jsonl file includes every sample in ns. SQLTest sums original
  statement times excluding synthetic wrappers. Regression sums psql
  timings, excluding HTTP, process startup and connection setup. Matched
  scripts must have equal timing sample counts. Same-error cases, incomplete
  runs, skips, wrong results and missing timings cannot count as fast.
  The separate selects.jsonl diagnostics match unique single-line SELECT
  text and exact output across all completed trials. These are leads when a
  surrounding script differs. Check fixture equivalence and plans before
  attributing cost. Use additional repetitions and isolated hosts for small
  timing differences.
