# SRD-123 — The CQL adapter connects through a secure connect bundle

**Status:** IMPLEMENTED 2026-12-09.
**Owner:** nmbrs-adapter-cql
**Depends on:** [SRD-122](122_secret_params.md) (the password here is
a service token; it must not be stored before this ships)
**Reads with:** [SRD-35](35_driver_resources.md) (resource keys)

---

## Why

A managed Cassandra service of the Astra kind accepts only mutual-TLS
connections through an SNI proxy. The client certificate, the CA and
the proxy's address come in a zip the service issues, the secure
connect bundle. The `cql` adapter has no bundle param and no TLS
param, so it cannot reach such a database at all.

The driver work is done. The vendored cassandra-cpp fork has
`Cluster::set_cloud_secure_connection_bundle(path)`
(`vendor/cassandra-cpp/src/cassandra/cluster.rs`), and the C++ driver
behind it reads the zip, does the TLS, and finds its contact points
from the bundle's metadata service. The adapter never calls it:
`CqlAdapter::connect` always sets contact points and a port.

## The param

One name: `secure_connect_bundle=<path to the zip>`.

No short form and no NoSQLBench spelling; one concept has one name.

## Where a session connects

How to reach the cluster is one of two things, and the config says
which:

```rust
/// Where a CQL session connects.
pub enum CqlEndpoint {
    /// Contact points and a port.
    Contact { hosts: String, port: u16 },
    /// A secure connect bundle, which supplies its own endpoints
    /// and TLS material.
    Bundle(PathBuf),
}
```

`CqlConfig` holds `endpoint: CqlEndpoint` in place of its `hosts` and
`port` fields. A config cannot hold both.

`CqlConfig::from_params`:

- with `secure_connect_bundle`, refuses `hosts` or `port` given
  beside it, naming both params. The bundle supplies the endpoints; a
  contact point the run would not use is not accepted. `host` is the
  exception, see "Settled while building";
- refuses a bundle path that does not name a readable file, with the
  path in the message. This runs when the config is parsed, before
  any phase;
- otherwise builds `Contact` as today.

The file's content is not inspected by nmbrs. A zip that is not a
bundle is the driver's to refuse, and its error is reported with the
path.

## The engines

**cassandra-cpp.** `connect` matches on the endpoint: `Bundle` calls
`set_cloud_secure_connection_bundle`, `Contact` calls
`set_contact_points` and `set_port`. Credentials, timeouts,
heartbeat, reconnect policy and consistency are set as today in both
arms.

**scylla.** Does not support a bundle. `ScyllaCqlAdapter::connect`
refuses a `Bundle` endpoint before opening anything:

> cql: the scylla engine cannot use a secure connect bundle; run with
> `cqldriver=cassandra-cpp`

The scylla driver registration lists `secure_connect_bundle` among
its known params so that the run reaches this message, not an
unknown-param error.

No engine is chosen on the user's behalf. A binary that links both
already ranks cassandra-cpp first, so a bundle works there without
`cqldriver=`. A binary built with the default features has only
scylla and gives the message above; the message then also says the
binary was built without the cassandra-cpp engine.

## Identity and announcement

`to_resource_key` writes the endpoint: `hosts` and `port` for
`Contact`, `secure_connect_bundle` for `Bundle`. Two bundles do not
share a pooled session. The path is not a secret.

`announce_connect` prints, for a bundle,

> cql: opening a session through secure connect bundle scb.zip
> keyspace=… (cassandra-cpp engine)

with the file's name, not its directory.

## Docs

- A row in the adapter README's param table.
- A short section in the nmbrs README under the CQL heading: the
  bundle, `username=token`, and `password_file` for the token.
- `nmbrs describe adapter=cql` lists the param through
  `known_params`.

## Tests

None needs a service.

1. `from_params`: a bundle path yields `Bundle`; with `hosts` or
   `port` it is refused; a missing path is refused with the path
   (`common/config/tests.rs`).
2. The resource key differs between two bundle paths and between a
   bundle and contact points (same file).
3. The scylla engine refuses a `Bundle` endpoint with the message
   above (`scylla/bundle_tests.rs`).
4. The cassandra-cpp engine, given a readable file that is not a
   bundle, fails at connect with the path in the message
   (`cassandra_cpp/bundle_tests.rs`).
5. The example workload `examples/workloads/cql/secure_connect_bundle.yaml`
   carries three cases, run with every other example: a bundle that
   is not there, a bundle beside `port`, and a bundle beside `hosts`,
   each refused before a session opens.

The run through a real bundle is that example, run by hand with the
bundle, `username=token`, a `password_file` and an existing keyspace.
It makes a table, writes and reads five rows, and drops the table. It
has been run against a node reached by `hosts=`, and through a bundle
against a managed database on 2026-12-09: all four phases completed.

## Open

1. **The bundled `cql/baselinesv3/*` workloads** create their
   keyspace in the schema phase, which a managed service of this kind
   is expected to refuse. They have not been run through a bundle.
   The example workload makes no keyspace and is what was run.
2. **TLS without a bundle.** Client-certificate TLS to a self-managed
   cluster is a different param surface and is not part of this.
3. **A bundle on the scylla engine.** Needs TLS and SNI routing over
   that driver. Not planned.

## Settled while building

1. **`host` beside a bundle is reported, not refused.** Every bundled
   CQL workload declares `host: localhost`, and some use `{host}` for
   their own purposes (a metrics URI). The adapter sees one merged
   param map and cannot tell a workload's default from the command
   line, so refusing `host` would refuse every bundled workload. A
   session opened through a bundle logs, at warning level, that
   `host=<value>` was not used for it. `hosts` and `port`, which no
   bundled workload declares, are refused; the message says how to
   clear a workload's default (`port=`).
2. **An empty value is a param not given**, as in SRD-122.
3. **What the driver says of a file that is not a bundle:**
   `secure connect bundle '<path>': Cassandra error LIB_BAD_PARAMS:
   Bad parameters`. The path is nmbrs's; the rest is the driver's.
4. **Consistency.** The managed database refused a write at the
   adapter's default: "Provided value LOCAL_ONE is not allowed for
   Write Consistency Level (disallowed values are: [ANY, ONE,
   LOCAL_ONE])". The example sets `consistency: LOCAL_QUORUM`. The
   bundled CQL workloads that had no consistency knob now declare
   `consistency: LOCAL_ONE`, their behaviour before, so the level is
   visible and overridable; the `baselinesv3` ones already had
   `read_cl` and `write_cl`.
