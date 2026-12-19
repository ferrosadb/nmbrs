# Elasticsearch v8 HTTP contract

[Back to nmbrs](../../README.md) · [Elastic API](https://www.elastic.co/docs/api/doc/elasticsearch/v8/) · [OpenAPI source](https://www.elastic.co/docs/api/doc/elasticsearch/v8.json)

Each line in [v8.jsonl](v8.jsonl) pairs one published operation ID, method
and path with a concrete request and a response recorded on Elasticsearch
8.19.0. The 540 operations span 422 paths. This is one example per
operation. Query options, licensed features and request variants need
additional cases.

The [inventory](v8.yaml) runs as one ordered HTTP phase. It creates
an index, writes three books, exercises the APIs, then updates and deletes
documents. The [Rust checker](../../crates/nmbrs/examples/elastic_check.rs) compares the exact HTTP status through the adapter and checks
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
cargo build --locked -p nmbrs --bin nmbrs
export ES_HOME=/path/to/elasticsearch-8.19.0
"$ES_HOME/bin/elasticsearch" -Ediscovery.type=single-node \
  -Enetwork.host=127.0.0.1 -Ehttp.port=19219 -Etransport.port=19319 \
  -Expack.security.enabled=false -Expack.ml.enabled=false \
  -Eingest.geoip.downloader.enabled=false -Epath.data="$(mktemp -d)" \
  -Ecluster.name=nmbrs-es819-isolated -Enode.name=nmbrs-es819
```

In another terminal, run the workload and check its recorded responses.
The HTTP adapter enforces the status on each request. The checker matches
the response fields and requires each operation in order. It exits with
an error on a missed, extra or mismatched cycle.

```sh
target/debug/nmbrs run workload=workloads/elasticsearch/v8.yaml
cargo run --locked -p nmbrs --example elastic_check -- workloads/elasticsearch/v8.jsonl v8-results.jsonl
```

Use a fresh disposable node for the query cases. To select another
compatible server, append `endpoint=http://127.0.0.1:19220` to the run
command. The reference assumes Elasticsearch 8.19.0 with security and
machine learning disabled.

```sh
target/debug/nmbrs run workload=workloads/elasticsearch/behavior.yaml
cargo run --locked -p nmbrs --example elastic_check -- workloads/elasticsearch/behavior.jsonl behavior-results.jsonl
```

The operation inventory comes from Elastic's Elasticsearch OpenAPI
specification under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Query regressions

[behavior.yaml](behavior.yaml) runs 14 setup requests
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

## Application examples

[examples.yaml](examples.yaml) runs 38 requests using original fixtures
and records the expected status, document IDs, selected sources and totals
in [examples.jsonl](examples.jsonl). Run it on an empty disposable node.

```sh
target/debug/nmbrs run workload=workloads/elasticsearch/examples.yaml
cargo run --locked -p nmbrs --example elastic_check -- workloads/elasticsearch/examples.jsonl examples-results.jsonl
```

- The [Java recipe servlet](https://github.com/elastic/examples/blob/6d86454ebb7a850bcd7e80abe86fe683370018a6/Search/recipe_search_java/src/main/java/com/elastic/recipe/SearchRecipesServlet.java)
  uses simple query strings and offset pagination. Sorting by preparation
  time fixes the page order even when relevance scores tie.
- The [PHP recipe search](https://github.com/elastic/examples/blob/6d86454ebb7a850bcd7e80abe86fe683370018a6/Search/recipe_search_php/public/advanced.php)
  combines ingredient and direction matches, tags, servings and time limits.
  The requests use v8 typeless routes and Boolean filters. Requiring each
  selected tag replaces the old minimum-match option on a terms query.
- The [error log alert](https://github.com/elastic/examples/blob/6d86454ebb7a850bcd7e80abe86fe683370018a6/Alerting/Sample%20Watches/errors_in_logs/watch.json)
  combines a message or severity match with an inclusive timestamp cutoff.
  The test fixes the clock, requests only the message and checks newest-first
  order. It covers the search input. It does not install a watch or send alerts.

These workflows exercise HTTP requests on Elasticsearch 8.19.0. They do
not launch the historical Java or PHP clients.
