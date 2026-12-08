# SRD-120 — Measured-value rules: `metric` in a workload's verification

**Status:** IMPLEMENTED 2026-12-08.
**Owner:** workload / CLI
**Extends:** the verification rules of `nmbrs check`
(`docs/guide/checking_workloads.md`; no SRD of their own),
[SRD-47](47_metricsql_streaming.md) (the query language and
`nmbrs metrics query`)

---

## Why

A workload's verification rules can say what a run printed: `expect`
and `expect-fail` are regexes over its output. They cannot say what a
run *measured*. The strongest numerical checks in the repository are
therefore written in Rust, against the store: one opens `metrics.db`
and asserts that two recorded forecasts stand in the ratio their
formulas give them (`crates/nmbrs/tests/workload_examples.rs`). The
person who knows what that ratio should be is the workload's author,
and the author cannot write the check.

Two things follow from that today:

- A calibration case (this measure should be this value, give or take)
  needs a Rust test beside the workload, so it is two files in two
  languages and only a contributor to nmbrs can add one.
- A check that reaches a number through printed text breaks when the
  report's wording or column order changes, though the number did not.

The query language already reads any measured value from a session's
store. This record lets a verification rule state a query and what its
result must be.

## 1. Axioms

- **M1 — One evaluator.** A rule's query is evaluated by the same code
  that answers `nmbrs metrics query`. The checker has no reader of the
  store of its own.
- **M2 — An empty result never passes by default.** A rule says how
  many series its query is expected to return. No series, where some
  were expected, is a failure that says so.
- **M3 — Nothing is assumed about cardinality.** A rule that does not
  say how many series it expects is refused when the file is parsed.
  There is no default.
- **M4 — Exact equality is said, not implied.** A rule that compares
  for equality states its tolerance, and `0` is a tolerance.
- **M5 — The rule is the workload's.** It is written in the workload
  file, in both rule surfaces, and is inert to `nmbrs run` like every
  other rule.

## 2. The command: `nmbrs metrics assert`

The comparison is a command of its own, so that it is one
implementation and can be run by hand against any session:

```text
nmbrs metrics assert '<query>' --series <policy>
    [--is <n> --within <tolerance>] [--at-least <n>] [--at-most <n>]
    [--db <path>] [--phase <name>] [--phase-samples <mode>]
    [--parse-only]
```

It evaluates `<query>` with the evaluator `nmbrs metrics query` uses,
as an instant query at the store's latest sample, with the same
selection of executions (SRD-77: each series from the newest execution
that made it). `--db`, the session flags, `--phase` and
`--phase-samples` mean what they mean on `query`. A range of time is
written in the query, with the language's own range functions.

It differs from `query` in one thing. `query` drops a series whose last
sample is older than its staleness window (five minutes by default),
which suits a store that is still being written. `assert` reads a
finished session, so it looks back over the whole run: every series is
read at its last sample, however early in the run that was. A measure a
first phase wrote and no later phase touched is still there to assert
on.

`--parse-only` reads the rule and its query and evaluates nothing. It
exits `0` or `2`.

It prints every series the query returned, with its labels and value,
then one line saying what was required and whether it held. It exits
`0` when the rule holds, `1` when it does not, and `2` when the rule
or the query cannot be read or the store cannot be opened.

### 2.1 What is required of a value

At least one of these, and any combination of the last two:

| Option | Holds for a value `v` when |
|---|---|
| `--is <n> --within <t>` | `v` differs from `n` by no more than `t` |
| `--at-least <n>` | `v >= n` |
| `--at-most <n>` | `v <= n` |

`--within` takes a number, which is an absolute difference, or a
number followed by `%`, which is that share of `n`. `--is` without
`--within` is refused, as is `--within` without `--is`, and `--is`
together with either bound.

A value that is not a finite number (not-a-number, an infinity)
satisfies nothing, and the failure names it.

### 2.2 How many series (`--series`, required)

| Policy | The rule holds when |
|---|---|
| `one` | the query returned exactly one series, and its value satisfies §2.1 |
| `each` | the query returned one or more series, and every value satisfies §2.1 |
| `none` | the query returned no series. Takes none of the options of §2.1 |

No series under `one` or `each` fails with "the query returned no
series". More than one under `one` fails and lists them.

There is no policy under which some series may fail. "At least one
series satisfies" is written in the query, with an aggregate
(`max(...)`, `count(... > 5)`) and `--series one`, so that what was
aggregated is in the rule and not in a policy's name.

A comparison inside the query (`a > 5`) is the language's own: it
filters series. It is permitted, and it is why `none` and the
aggregate forms above are enough. It is not how a rule says what it
requires, because a filter that removes every series and a measure
that was never recorded both return nothing.

## 3. The rule: `metric`

A case's `metric` rule is one invocation of §2 against the session the
case's run made. A case may have several.

In `#@` directives, the lines after `metric` that name its options
belong to it:

```text
#@ case the_forecasts_keep_their_ratio
#@   run
#@   metric forecast_high / forecast_low
#@     is 1.2222
#@     within 0.001
#@     series one
```

In a `verify:` block, the same rule:

```yaml
verify:
  the_forecasts_keep_their_ratio:
    metric:
      - query: forecast_high / forecast_low
        is: 1.2222
        within: 0.001
        series: one
```

The option names are those of §2 without their dashes: `is`, `within`,
`at-least`, `at-most`, `series`, `phase`, `phase-samples`. `db` is not
one of them: the store is the case's own.

Refused when the file is parsed, each naming the case and the rule:

- a `metric` with no query, or with no `series`;
- any combination §2.1 or §2.2 refuses;
- an option that is not one of those above (a misspelling is not
  dropped);
- a `metric` in a case that has `check` (that case runs no workload
  and has no session).

The query is in a language `nmbrs-workload` does not parse, so it is
read by `nmbrs metrics assert --parse-only` when the case starts, before
its workload runs. A query that is not in the language fails the case
there, and nothing of the workload runs.

## 4. When a rule is evaluated

After the case's last invocation (its `run`, then each `again`) has
exited, and after its `expect` rules. A case whose `expect` rules do
not hold is reported by those, and its `metric` rules are not
evaluated. Otherwise every `metric` rule of the case is evaluated and
every failure is reported; the first does not hide the rest.

A case with `expect-fail` may have `metric` rules: a run that stopped
on its own stop condition has a store worth reading. If the run left
no store, each rule fails with "no metrics store at `<path>`".

A failure prints what §2 printed: the query, the series and their
values, and what was required. A rule that holds prints nothing.

## 5. Where a case with `metric` runs

In a session of its own. The in-process example harness runs many
workloads in one session, whose store holds all their series, so a
query there would read its neighbours'. A case with a `metric` rule is
therefore run by that harness the way it runs a case with `again` or
`session cwd`: one at a time, in a session directory of its own. Its
rules are then evaluated against that store by the binary's
`metrics assert`, as the subprocess walker evaluates them
(`verify::check_case_metrics`).

## 6. What moved

- The forecast-ratio assertion and the counter's bounds left
  `workload_examples.rs` and are `metric` rules of
  `metrics/synthetic_metrics.yaml`. The Rust assertion on the ratio
  compared the first series of each family when both were present and
  passed when either was absent; the rule fails when the query
  returns nothing.
- Staying in that test, each with its reason: that every declared
  family has an instance with a sample (it reads the store's tables,
  not a query's result); that every gauge is above zero (a strict
  bound, which a rule does not have); the histogram's count and
  maximum (read from the store's own columns).
- `checking/checker_refusals.yaml` gained a case for a rule that does
  not state its series.
- `nmbrs-workload` gained no dependency. The rule, what it refuses and
  how it judges are `verify::metric_rule`, which the command reads its
  flags with too, so the checker and the command cannot disagree about
  a rule.

## 7. Not in this record

- **Comparing two runs.** A rule reads one session. A baseline from
  another session is a different question (what is the baseline, and
  who keeps it).
- **Rules during a run.** `stop_when` (SRD-83) acts on a measure while
  the run is going. A `metric` rule reads what was stored when it is
  over.
- **Magnitude suffixes on numbers** (`1k`, `5ms`). A number is a plain
  decimal. A measure in nanoseconds is compared in nanoseconds, or
  scaled in the query.

## 8. Settled while building

1. **Two families divide only when their labels are made to match.**
   Every series carries a `family` label, so `forecast_high /
   forecast_low` pairs nothing and returns no series. The query says
   how they are paired: `forecast_high / ignoring(family)
   forecast_low`. A rule written without it fails with "the query
   returned no series", which is M2 doing its work.
2. **A rule reads every series at its last sample of the run** (§2),
   where `metrics query` would drop one older than its staleness
   window.
3. **A query is read when its case starts**, not when the file is
   parsed (§3).
