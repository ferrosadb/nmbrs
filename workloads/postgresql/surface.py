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

"""Run SQLTest and PostgreSQL regression workloads on disposable local databases."""

import argparse
import collections
import hashlib
import ipaddress
import json
import re
import secrets
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import yaml
from latency import time_ns

SQLTEST = "1951ddffaef7943c4efd68926a1e7b90b746eca9"
POSTGRES = "0052a0b245d5c15a5d68dbd112ef860718ae78f9"


def lab_host(value):
    addr = ipaddress.IPv4Address(value)
    if not any(
        addr in ipaddress.IPv4Network(n)
        for n in ("127.0.0.0/8", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")
    ):
        raise ValueError("expected loopback or a private lab IPv4 address")
    return str(addr)


def schedule(root):
    names = [
        name
        for line in (root / "parallel_schedule").read_text().splitlines()
        if line.startswith("test:")
        for name in line.split()[1:]
    ]
    files = {p.stem for p in (root / "sql").glob("*.sql")}
    if len(set(names)) != len(names) or set(names) - files:
        raise ValueError("invalid PostgreSQL schedule")
    return names + sorted(files - set(names))


def cases(root):
    for path in sorted((root / "standards").rglob("*.tests.yml")):
        with path.open() as f:
            for row in yaml.safe_load_all(f):
                if row:
                    yield row


def steps(case):
    sql = case["sql"]
    statements = [sql] if isinstance(sql, str) else sql
    body = [] if statements[0].upper().startswith("START TRANSACTION") else ["BEGIN"]
    return {
        f"{case['id']}__{i}": stmt
        for i, stmt in enumerate([*body, *statements, "ROLLBACK"])
    }


def checked(ops, rows):
    for i, (op, row) in enumerate(zip(ops, rows, strict=True)):
        if row["cycle"] != i or row["op"] != op:
            raise ValueError(f"wrong cycle {i}: expected {op}, got {row['op']}")
        yield row


def classify(a, b):
    if not a or not b:
        return "incomplete"
    if a == b:
        return "match" if a == "00000" else "same_error"
    if a == "00000":
        return "rejected"
    return "unexpected_success" if b == "00000" else "different_error"


def workload(dest, params, ops):
    with dest.open("w") as f:
        print("params:", file=f)
        for k, v in dict(params, concurrency="1", errors=".*:warn,count").items():
            print("  " + k + ": " + json.dumps(str(v)), file=f)
        print("scenarios:\n  default: [surface]\nphases:\n  surface:\n    ops:", file=f)
        for name, op in ops.items():
            print("      " + name + ": " + json.dumps(op, ensure_ascii=False), file=f)


def drive(a, params, ops, record):
    wl = a.out / "surface.yaml"
    workload(wl, params, ops)
    with (a.out / "nmbrs.log").open("wb") as log:
        proc = subprocess.run(
            [a.nmbrs, "run", f"workload={wl}"],
            cwd=a.out,
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=subprocess.STDOUT,
            timeout=3600,
        )
    if proc.returncode:
        raise RuntimeError(f"nmbrs exit {proc.returncode}, see {log.name}")
    with record.open() as f:
        yield from checked(ops, map(json.loads, f))


def state(row):
    if row["status"] == "ok":
        return "00000"
    code = row.get("error_name", "")
    return code[8:] if re.fullmatch(r"SqlState[0-9A-Z]{5}", code) else None


def sqltest(a):
    tests = list(cases(a.source))
    if len(tests) != 743 or len({r["id"] for r in tests}) != 743:
        raise ValueError("SQLTest inventory changed")
    ops = {
        name: dict(simple=stmt, record_rows=True)
        for c in tests
        for name, stmt in steps(c).items()
    }
    record = a.out / "results.jsonl"
    params = dict(
        adapter="pg",
        host=a.host,
        port=a.port,
        username=a.user,
        dbname=a.db,
        connections=1,
        request_timeout="12s",
        results_file=record,
    )
    if a.password_file:
        params.update(password_file=a.password_file)
    rows = iter(drive(a, params, ops, record))
    with (a.out / "cases.jsonl").open("w") as f:
        for c in tests:
            answers = [next(rows) for _ in steps(c)]
            valid = all(state(x) for x in answers) and state(answers[-1]) == "00000"
            if (
                next(iter(steps(c).values())) == "BEGIN"
                and state(answers[0]) != "00000"
            ):
                valid = False
            # The first error is causal. Subsequent 25P02 replies are effects.
            data = []
            for x in answers[:-1]:
                data.append(
                    {
                        k: v
                        for k, v in x.items()
                        if k not in ("elapsed_ns", "start_unix_ns", "cycle", "message")
                    }
                )
                if x["status"] != "ok":
                    break
            # Time upstream statements only. The wrapper is harness overhead.
            timed = (
                answers[1:-1]
                if next(iter(steps(c).values())) == "BEGIN"
                else answers[:-1]
            )
            obj = dict(
                elapsed_ns=sum(int(x["elapsed_ns"]) for x in timed),
                samples=len(timed),
                id=c["id"],
                feature=c["feature"],
                state=state(data[-1]) if valid else None,
                answers=data,
            )
            print(json.dumps(obj), file=f)
        if next(rows, None) is not None:
            raise ValueError("extra cycles")


def execute_script(a, name):
    src = a.source / "src/test/regress"
    output = a.out / (name + ".out")
    env = dict(
        PATH=str(Path(a.psql).parent) + ":/usr/bin:/bin",
        HOME=str(a.out),
        LC_ALL="C",
        PGHOST=a.host,
        PGPORT=str(a.port),
        PGUSER=a.user,
        PGDATABASE=a.db,
        PGSSLMODE="disable",
        PGAPPNAME="pg_regress/" + name,
        PGCONNECT_TIMEOUT="4",
        PGTZ="America/Los_Angeles",
        PGDATESTYLE="Postgres, MDY",
        PGOPTIONS="-c intervalstyle=postgres_verbose",
        PG_ABS_SRCDIR=str(src),
        PG_ABS_BUILDDIR=str(a.out),
        PG_LIBDIR=str(a.libdir or src),
        PG_DLSUFFIX=".dylib" if sys.platform == "darwin" else ".so",
    )
    if a.password_file:
        env["PGPASSWORD"] = a.password_file.read_text().rstrip("\r\n")
    args = [
        a.psql,
        "-X",
        "-a",
        "-q",
        "-w",
        "-v",
        "HIDE_TABLEAM=on",
        "-v",
        "HIDE_TOAST_COMPRESSION=on",
        "-v",
        "VERBOSITY=sqlstate",
        "-c",
        r"\timing on",
        "-f",
        src / "sql" / (name + ".sql"),
    ]
    with output.open("wb") as log:
        try:
            rc = subprocess.run(
                args,
                env=env,
                cwd=a.out,
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=subprocess.STDOUT,
                timeout=a.timeout,
            ).returncode
        except subprocess.TimeoutExpired:
            rc = "timeout"
    count = elapsed = 0
    with output.open("rb") as f:
        for line in f:
            ns = time_ns(line)
            if ns is not None:
                count += 1
                elapsed += ns
    return dict(
        id=name, exit=rc, bytes=output.stat().st_size, elapsed_ns=elapsed, samples=count
    )


def regress(a):
    names = schedule(a.source / "src/test/regress")
    if len(names) != 245:
        raise ValueError("PostgreSQL inventory changed")
    token = secrets.token_hex(24)
    queue = collections.deque(names)

    # Only dispatch the next preselected case. No SQL, paths or flags come from HTTP.
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            if not queue or self.path != "/" + token + "/" + queue[0]:
                self.send_error(409)
                return
            result = execute_script(a, queue.popleft())
            body = json.dumps(result).encode()
            with (a.out / "cases.jsonl").open("ab") as f:
                f.write(body + b"\n")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    record = a.out / "results.jsonl"
    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        ops = {
            "pg__" + n.replace(".", "_").replace("-", "_"): dict(
                method="POST", uri="{endpoint}/" + n, ok_status="200"
            )
            for n in names
        }
        if len(ops) != len(names):
            raise ValueError("name collision")
        params = dict(
            adapter="http",
            endpoint=f"http://127.0.0.1:{server.server_port}/{token}",
            record_file=record,
            timeout=str(a.timeout + 15) + "s",
        )
        t = threading.Thread(target=server.serve_forever, daemon=True)
        t.start()
        try:
            for row in drive(a, params, ops, record):
                if row["status"] != "ok":
                    raise ValueError(f"bridge failed: {row['op']}")
        finally:
            server.shutdown()
            t.join()
    if queue:
        raise ValueError(f"{len(queue)} scripts not dispatched")


def check_source(root, suite):
    def git(*args):
        return subprocess.check_output(["git", "-C", root, *args], text=True).strip()

    rev = git("rev-parse", "HEAD")
    expected = SQLTEST if suite == "sqltest" else POSTGRES
    paths = (
        ["standards"]
        if suite == "sqltest"
        else ["src/test/regress/" + x for x in ["sql", "data", "parallel_schedule"]]
    )
    if rev != expected or git(
        "status", "--porcelain", "--untracked-files=all", "--", *paths
    ):
        raise ValueError(f"expected clean {suite} inputs at {expected}")
    return rev


def run(a):
    rev = check_source(a.source, a.suite)
    a.out.mkdir(parents=True)
    meta = dict(
        revision=rev,
        suite=a.suite,
        host=a.host,
        port=a.port,
        db=a.db,
        user=a.user,
        complete=False,
    )
    path = a.out / "run.json"
    path.write_text(json.dumps(meta))
    if a.suite == "sqltest":
        sqltest(a)
    else:
        regress(a)
    meta["complete"] = True
    path.write_text(json.dumps(meta))
    print(f"{a.suite}: {a.out}")


def rows(p):
    with (p / "cases.jsonl").open() as f:
        yield from map(json.loads, f)


def compare_sqltest(x, y):
    status = classify(x["state"], y["state"])
    if status == "match" and x["answers"] != y["answers"]:
        status = "different_result"
    if status == "same_error" and x["answers"] != y["answers"]:
        status = "different_prefix"
    return dict(
        id=x["id"],
        feature=x["feature"],
        status=status,
        reference=x["state"],
        target=y["state"],
        first_difference=next(
            (i for i, (a, b) in enumerate(zip(x["answers"], y["answers"])) if a != b),
            None,
        ),
    )


def read_script(path):
    errors = {}
    last = None
    digest = hashlib.sha256()
    with path.open("rb") as f:
        for line in f:
            line = re.sub(rb"^psql:.*?\.sql:(\d+): ", rb"psql:\1: ", line)
            if time_ns(line) is not None:
                continue
            digest.update(line)
            if line.strip():
                last = line.strip()
            match = re.match(
                rb"psql:(\d+): (?:ERROR|FATAL|PANIC):\s+([0-9A-Z]{5})\s*$", line
            )
            if match:
                errors.setdefault(int(match[1]), []).append(match[2].decode())
    return digest.digest(), errors, last in (rb"\quit", rb"\q")


def compare_script(a, b, x, y):
    name = x["id"]
    result = dict(id=name, reference_exit=x["exit"], target_exit=y["exit"])
    if x["exit"] or y["exit"] or not x["bytes"] or not y["bytes"]:
        return dict(result, status="incomplete")
    d1, left, ref_skip = read_script(a / (name + ".out"))
    d2, right, target_skip = read_script(b / (name + ".out"))
    if ref_skip or target_skip:
        return dict(
            result,
            status="conditional_skip",
            reference_skipped=ref_skip,
            target_skipped=target_skip,
        )
    changes = [
        dict(line=i, reference=left.get(i, []), target=right.get(i, []))
        for i in sorted(left.keys() | right.keys())
        if left.get(i) != right.get(i)
    ]
    return dict(
        result,
        status="match"
        if d1 == d2
        else ("different_errors" if changes else "different_output"),
        reference_error_lines=len(left),
        target_error_lines=len(right),
        changes=changes,
    )


def compare(a):
    left, right = (
        json.loads((d / "run.json").read_text()) for d in [a.reference, a.target]
    )
    if (
        not all(m["complete"] for m in (left, right))
        or left["revision"] != right["revision"]
        or left["suite"] != right["suite"]
    ):
        raise ValueError("mismatched or incomplete runs")
    a.out.mkdir(parents=True)
    seen = set()
    summary = collections.Counter()
    with (a.out / "diff.jsonl").open("w") as f:
        for x, y in zip(rows(a.reference), rows(a.target), strict=True):
            if x["id"] != y["id"] or x["id"] in seen:
                raise ValueError("mismatched or duplicate case")
            seen.add(x["id"])
            if left["suite"] == "sqltest":
                row = compare_sqltest(x, y)
            else:
                row = compare_script(a.reference, a.target, x, y)
            print(json.dumps(row), file=f)
            summary[row["status"]] += 1
    if len(seen) != (743 if left["suite"] == "sqltest" else 245):
        raise ValueError("missing cases")
    (a.out / "summary.json").write_text(json.dumps(summary, indent=2))
    print(json.dumps(summary))
    if summary["incomplete"]:
        return 2
    return int(any(k not in {"match", "same_error"} for k in summary))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    commands = p.add_subparsers(dest="command", required=True)
    r = commands.add_parser("run")
    r.add_argument("suite", choices=["sqltest", "regress"])
    r.add_argument("--source", type=Path, required=True)
    r.add_argument("--nmbrs", type=Path, required=True)
    r.add_argument("--host", type=lab_host, default="127.0.0.1")
    r.add_argument("--port", type=int, required=True)
    r.add_argument("--user", default="postgres")
    r.add_argument("--db", default="regression")
    r.add_argument("--password-file", type=Path)
    r.add_argument("--psql", type=Path)
    r.add_argument("--libdir", type=Path)
    r.add_argument("--timeout", type=int, default=90)
    r.add_argument(
        "--disposable",
        action="store_true",
        required=True,
        help="confirm local dedicated database cluster",
    )
    c = commands.add_parser("compare")
    c.add_argument("reference", type=Path)
    c.add_argument("target", type=Path)
    for parser in (r, c):
        parser.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    if a.command == "compare":
        return compare(a)
    if a.suite == "regress" and not a.psql:
        p.error("regress requires --psql")
    for k, v in vars(a).items():
        if isinstance(v, Path):
            setattr(a, k, v.resolve())
    run(a)


if __name__ == "__main__":
    raise SystemExit(main())
