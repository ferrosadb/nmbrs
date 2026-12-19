# Elasticsearch v8 HTTP contract

[Back to nmbrs](../../README.md) · [Elastic API](https://www.elastic.co/docs/api/doc/elasticsearch/v8/) · [OpenAPI source](https://www.elastic.co/docs/api/doc/elasticsearch/v8.json)

Each line in [v8.jsonl](v8.jsonl) pairs one published operation ID, method
and path with a concrete request and a response recorded on Elasticsearch
8.19.0. The 540 operations span 422 paths. This is one example per
operation. Query options, licensed features and request variants need
additional cases.

The [runner](contract.py) writes a single ordered HTTP phase. It creates
an index, writes three books, exercises the APIs, then updates and deletes
documents. It compares the exact HTTP status through the adapter and checks
each recorded cycle in order. Checks include JSON keys, error types, search
IDs and sources, mappings and tokens. CAT arrays and text reports have
type checks only. Node IDs, timings and generated identifiers vary.

| Reference outcome | Requests |
| --- | ---: |
| Success | 134 |
| Missing resources, validation, disabled features and other errors | 369 |
| Deliberately invalid parameters to block disruptive operations | 37 |

An error match says how the server rejected that request. It gives no
evidence that the underlying feature works.

## Run from the repository root

Use a **disposable** Elasticsearch 8.19.0 installation. The workload
changes cluster resources, including connectors and indexes. Never run it
against a shared cluster. Use a fresh data directory for every invocation.

```sh
python3 -m unittest discover workloads/elasticsearch
cargo build --locked -p nmbrs --bin nmbrs
export ES_HOME=/path/to/elasticsearch-8.19.0
"$ES_HOME/bin/elasticsearch" -Ediscovery.type=single-node \
  -Enetwork.host=127.0.0.1 -Ehttp.port=19219 -Etransport.port=19319 \
  -Expack.security.enabled=false -Expack.ml.enabled=false \
  -Eingest.geoip.downloader.enabled=false -Epath.data="$(mktemp -d)" \
  -Ecluster.name=nmbrs-es819-isolated -Enode.name=nmbrs-es819
```

In another terminal, run one command against that instance.

```sh
python3 workloads/elasticsearch/contract.py --nmbrs target/debug/nmbrs
```

Stop the process after each run. To regenerate the reference, start a
fresh instance and run the following commands instead. The generator
checks the published file's SHA-256 before sending workload requests.
Review changes against another fresh instance using the command above.

```sh
curl -fsSL https://www.elastic.co/docs/api/doc/elasticsearch/v8.json -o /tmp/elastic-v8.json
python3 workloads/elasticsearch/contract.py --record /tmp/elastic-v8.json
```

The operation inventory comes from Elastic's Elasticsearch OpenAPI
specification under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Query regressions

[behavior.py](behavior.py) builds a second workload with 14 setup requests
and 138 queries. Run it on a fresh node. It creates `nmbrs-edge` and
indexes twelve documents. Their text fields contain increasing prefixes
of the same ten words. Changing the required match count by one changes
which documents qualify.

| Source | What the workload checks |
| --- | --- |
| [Elasticsearch #35293](https://github.com/elastic/elasticsearch/issues/35293) | A nested filter combines required and optional clauses. Test the Boolean condition in isolation and inside a constant-score query. |
| [Elasticsearch #71403](https://github.com/elastic/elasticsearch/issues/71403) | Compare case-sensitive text matching with keyword queries and explicit ASCII case folding. |
| [Elasticsearch #150699](https://github.com/elastic/elasticsearch/issues/150699) | Separate literal stars, question marks and backslashes from wildcard operators on plain keywords. Custom normalizers are outside this fixture. |
| [Minimum match rules](https://www.elastic.co/docs/reference/query-languages/query-dsl/query-dsl-minimum-should-match) | Compare signed counts, percentages and conditional thresholds at the boundaries of each rule. |
| [Match phrase](https://www.elastic.co/docs/reference/query-languages/query-dsl/query-dsl-match-query-phrase) | Compare empty and punctuation-only inputs with a nonempty control for each zero-term policy. |

The issues supply scenarios. Elasticsearch 8.19.0 supplies the expected
responses in [behavior.jsonl](behavior.jsonl). Compare exact totals, hit
IDs including multiplicity, and each constant score. Tied hits may arrive
in any order. The workload does not compare BM25 scores.

Use the disposable node above. Run the following commands from the
repository root with a fresh data directory for each command.

```sh
python3 workloads/elasticsearch/behavior.py 19219 > /tmp/behavior.jsonl
PYTHONPATH=workloads/elasticsearch python3 - <<'PY'
from pathlib import Path
import behavior, contract
contract.check_node(19219)
failures = contract.replay(Path("target/debug/nmbrs"), 19219, behavior.REFERENCE, behavior.project)
if failures:
    raise SystemExit(str(failures))
PY
```

Review the recorded file against the checked-in reference before replacing it.
