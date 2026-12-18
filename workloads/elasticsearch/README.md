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
