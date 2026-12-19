# Copyright (C) 2026, Ferrosa, Inc.
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     https://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.

"""Write a static triage report without embedding database rows or credentials."""

import argparse
from collections import Counter
import html
from pathlib import Path
import yaml
from surface import cases, check_source, POSTGRES, SQLTEST


def table(labels, entries):
    def cells(tag, items):
        return (
            "<tr>"
            + "".join(f"<{tag}>{html.escape(str(v))}</{tag}>" for v in items)
            + "</tr>"
        )

    return (
        "<table><thead>"
        + cells("th", labels)
        + "</thead><tbody>"
        + "".join(cells("td", r) for r in entries)
        + "</tbody></table>"
    )


def values(p):
    import json

    with (p / "diff.jsonl").open() as f:
        for line in f:
            yield json.loads(line)


def timing_table(path, labels, filename="latency.jsonl"):
    import json

    if not path:
        return ""
    with (path / filename).open() as f:
        records = list(map(json.loads, f))
    tried = [r for r in records if r["verdict"] != "unscored"]
    bad = [r for r in tried if r["verdict"] == "slow"]

    def detail(r):
        return [
            r["id"],
            labels.get(r["feature"], r["feature"]),
            r["verdict"],
            f"{r['reference_median_ns'] / 1e6:,.4f}",
            f"{r['target_median_ns'] / 1e6:,.4f}",
            f"{r['ratio']:.3f}×",
            f"{(r['ratio'] - 1) * 100:+.1f}%",
        ]

    return (
        f"<h3>{len(bad)} of {len(tried)} comparable cases over budget</h3><p>{len(records) - len(tried)} excluded from performance scoring.</p>"
        + table(
            [
                "Case",
                "Feature",
                "Verdict",
                "PostgreSQL ms",
                "Target ms",
                "Ratio",
                "Delta",
            ],
            (detail(r) for r in tried),
        )
    )


def performance(a, names):
    if not a.sql_time and not a.regress_time:
        return ""
    return (
        "<h2>Latency · median client time</h2><p>Slow means over 1.20× PostgreSQL. Only matching successful SQLTest cases and matching script transcripts with the same timing sample count in every pair qualify. SQLTest excludes the harness transaction wrapper. Script time sums psql timings, excluding process start and dispatch. Scripts can include expected errors.</p>"
        + "<h3>SQLTest</h3>"
        + timing_table(a.sql_time, names)
        + "<h3>PostgreSQL regression</h3>"
        + timing_table(a.regress_time, {})
        + "<h3>Matched SELECT diagnostics</h3><p>These queries had identical text and output even when other parts of their scripts differed. Differences in setup or plans can affect timings. Investigate separately before claiming feature parity.</p>"
        + timing_table(a.regress_time, {}, "selects.jsonl")
    )


def render(a):
    check_source(a.source, "sqltest")
    labels = yaml.safe_load((a.source / "standards/2016/features.yml").read_text())
    names = {key: name for group in labels.values() for key, name in group.items()}
    tests = {c["id"]: c for c in cases(a.source)}
    sql = list(values(a.sql))
    scripts = list(values(a.regress))
    if len(sql) != 743 or len(scripts) != 245:
        raise ValueError("incomplete comparisons")
    groups = Counter()
    details = []
    for item in sql:
        case = tests[item["id"]]
        k = case["feature"]
        status = item["status"]
        if status not in {"same_error", "match"}:
            groups[(k, status)] += 1
        raw = case["sql"]
        details.append(
            [
                item["id"],
                names.get(k, k),
                status,
                item["reference"],
                item["target"],
                raw if isinstance(raw, str) else "; ".join(raw),
            ]
        )

    def summary(rs):
        return table(
            ["Outcome", "Count"], Counter(r["status"] for r in rs).most_common()
        )

    def first(c):
        if not c.get("changes"):
            return ""
        r = c["changes"][0]
        return f"L{r['line']} · {','.join(r['reference']) or 'no error'} → {','.join(r['target']) or 'no error'}"

    output = [
        """<!doctype html><meta charset="utf-8"><title>SQL conformance</title>
<style>body{font:15px/1.5 system-ui;color:#182535;max-width:1200px;margin:3rem auto;padding:0 1rem}
table{border-collapse:collapse;width:100%;margin-bottom:2rem}td,th{padding:.45rem;border-bottom:1px solid #bdd4db;text-align:left;vertical-align:top;overflow-wrap:anywhere}th{background:#e8f2f7}input{font:inherit;padding:.6rem;width:60%}p{max-width:86ch}tr[hidden]{display:none}</style>
<h1>SQL conformance</h1>""",
        f"<p>{html.escape(a.label)}</p>",
        f"<p>SQLTest {SQLTEST[:10]} · PostgreSQL {POSTGRES[:10]} · SQLSTATE order is reference → target.</p>",
        "<h2>SQLTest · 743 cases</h2><p>A match includes column labels, text values, nulls, and affected counts. Same error means both failed at the same step with the same SQLSTATE after matching earlier replies.</p>",
        summary(sql),
        "<h2>PostgreSQL · 245 scripts</h2><p>Each script can exercise many features. Transcript differences include layout, environment, and dependent errors. A script is not one assertion. Conditional exits and interrupted clients are listed separately.</p>",
        summary(scripts),
        '<input type="search" placeholder="Filter details by feature, error, status or SQL" aria-label="Filter details" oninput="filterRows(this.value)"><div id="details">',
        performance(a, names),
        "<h2>SQLTest differences by feature</h2>",
        table(
            ["Feature", "Description", "Status", "Cases"],
            ((k, names.get(k, k), s, n) for (k, s), n in groups.most_common()),
        ),
        "<h2>Regression scripts in order</h2>",
        table(
            [
                "Script",
                "Status",
                "Differing error lines",
                "First SQLSTATE difference",
                "Client exits",
            ],
            (
                (
                    r["id"],
                    r["status"],
                    len(r["changes"]) if "changes" in r else "—",
                    first(r),
                    f"{r['reference_exit']} / {r['target_exit']}",
                )
                for r in scripts
            ),
        ),
        "<h2>SQLTest cases</h2>",
        table(
            ["Case", "Feature", "Status", "Reference", "Target", "Statements"], details
        ),
        "<details><summary>SQLTest license</summary><pre>"
        + html.escape((a.source / "LICENSE").read_text())
        + "</pre></details>",
        """</div><script>function filterRows(term){for(const row of document.querySelectorAll('#details tbody tr'))row.hidden=!row.textContent.toLowerCase().includes(term.toLowerCase())}</script>""",
    ]
    if a.regress_time:
        if not a.postgres:
            raise ValueError(
                "pass --postgres with --regress-time for the source license"
            )
        check_source(a.postgres, "regress")
        output.append(
            "<details><summary>PostgreSQL license</summary><pre>"
            + html.escape((a.postgres / "COPYRIGHT").read_text())
            + "</pre></details>"
        )
    return "".join(output)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    for k in ["source", "sql", "regress", "out"]:
        p.add_argument("--" + k, type=Path, required=True)
    p.add_argument("--label", required=True)
    p.add_argument("--sql-time", type=Path)
    p.add_argument("--regress-time", type=Path)
    p.add_argument("--postgres", type=Path)
    args = p.parse_args()
    args.out.write_text(render(args))
