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

"""Score only repeated, conformant workload results, using database client time."""

import argparse
from collections import Counter
from decimal import Decimal
import json
from pathlib import Path
import re
from statistics import median


def time_ns(line):
    m = re.fullmatch(rb"Time: ([0-9]+\.[0-9]+) ms(?: \([^)]+\))?\r?\n?", line)
    return int(Decimal(m[1].decode()) * 1_000_000) if m else None


def score(ref, target, status):
    if len(ref) != len(target) or len(ref) < 3:
        raise ValueError("need three or more paired samples")
    data = dict(reference_ns=ref, target_ns=target)
    if status != "match" or any(n is None or n <= 0 for n in ref + target):
        return dict(
            data,
            verdict="unscored",
            reason=status if status != "match" else "missing_time",
        )
    a, b = median(ref), median(target)
    return dict(
        data,
        reference_median_ns=a,
        target_median_ns=b,
        ratio=b / a,
        verdict="slow" if b * 5 > a * 6 else "within",
    )


def selects(lines):
    """Unique single-line SELECT and exact result, never match by position."""
    import hashlib

    digest = hashlib.sha256()
    seen = set()
    unique = {}
    sql = None
    first = True
    footer = False
    for line in lines:
        ns = time_ns(line)
        if ns is not None:
            if sql is not None and footer and sql not in seen:
                unique[sql] = (digest.hexdigest(), ns)
            if sql is not None:
                if sql in seen:
                    unique.pop(sql, None)
                seen.add(sql)
            first = True
            sql = None
            footer = False
            continue
        if first:
            if not line.strip() or line.lstrip().startswith(b"--"):
                continue
            first = False
            if re.fullmatch(rb"(?i)SELECT\s+[^;\\]+;\s*", line.strip()):
                sql = line.strip()
                digest = hashlib.sha256()
            continue
        if sql is not None:
            if line.startswith(b"psql:"):
                sql = None
            else:
                digest.update(line)
                if re.fullmatch(rb"\([0-9]+ rows?\)", line.strip()):
                    footer = True
    return {(k, digest): ns for k, (digest, ns) in unique.items()}


def shared_selects(name, paths):
    records = []
    for path in paths:
        with (path / (name + ".out")).open("rb") as f:
            records.append(selects(f))
    for k in sorted(set.intersection(*(set(r) for r in records))):
        times = [r[k] for r in records]
        yield dict(
            id=name,
            feature=k[0].decode("utf8", "replace"),
            result_digest=k[1],
            **score(times[::2], times[1::2], "match"),
        )


def evaluate(pairs, out):
    from surface import compare_script, compare_sqltest, rows

    if len(pairs) < 3:
        raise ValueError("use at least three independent --pair runs")
    paths = [p.resolve() for pair in pairs for p in pair]
    if len(set(paths)) != len(paths):
        raise ValueError("do not reuse a trial")
    metadata = [json.loads((p / "run.json").read_text()) for p in paths]
    if len({(x["suite"], x["revision"]) for x in metadata}) != 1 or not all(
        m["complete"] for m in metadata
    ):
        raise ValueError("mixed or incomplete trials")
    suite = metadata[0]["suite"]
    seen = set()
    output = []
    matched = []
    for block in zip(*(rows(p) for p in paths), strict=True):
        name = block[0]["id"]
        if name in seen or any(x["id"] != name for x in block):
            raise ValueError("duplicate or shifted case")
        seen.add(name)
        verdicts = []
        if suite == "regress" and all(r["exit"] == 0 for r in block):
            matched.extend(shared_selects(name, paths))
        for (a, b), x, y in zip(pairs, block[::2], block[1::2], strict=True):
            comp = (
                compare_sqltest(x, y)
                if suite == "sqltest"
                else compare_script(a, b, x, y)
            )
            verdicts.append(comp["status"])
        status = next((x for x in verdicts if x != "match"), "match")
        if status == "match" and len({x.get("samples") for x in block}) != 1:
            status = "different_statement_counts"
        result = score(
            [x.get("elapsed_ns") for x in block[::2]],
            [x.get("elapsed_ns") for x in block[1::2]],
            status,
        )
        output.append(dict(id=name, feature=block[0].get("feature", name), **result))
    if len(seen) != (743 if suite == "sqltest" else 245):
        raise ValueError("incomplete case inventory")
    out.mkdir(parents=True)
    with (out / "latency.jsonl").open("w") as f:
        for row in sorted(output, key=lambda r: r.get("ratio", 0), reverse=True):
            print(json.dumps(row), file=f)
    if suite == "regress":
        with (out / "selects.jsonl").open("w") as f:
            for row in sorted(matched, key=lambda r: r.get("ratio", 0), reverse=True):
                print(json.dumps(row), file=f)
        print("Shared SELECT diagnostics", dict(Counter(x["verdict"] for x in matched)))
    counts = Counter(r["verdict"] for r in output)
    (out / "summary.json").write_text(json.dumps(counts))
    print(json.dumps(counts))
    return (
        1
        if counts["slow"] or any(x["verdict"] == "slow" for x in matched)
        else (2 if counts["unscored"] else 0)
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--pair",
        nargs=2,
        action="append",
        type=Path,
        required=True,
        metavar=("REFERENCE", "TARGET"),
    )
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    raise SystemExit(evaluate(args.pair, args.out))
