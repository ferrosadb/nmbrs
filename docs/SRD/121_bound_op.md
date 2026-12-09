# SRD-121 — A bound op owns the program it was bound against

**Status:** IMPLEMENTED 2026-12-08.
**Owner:** nmbrs-runtime (synthesis, activity, fixture, wrappers),
nmbrs-adapter-* (every dispenser)
**Amends:** [SRD-68](68_dispenser_owned_polydat_context.md) invariant
I-3 and its "Adapter API surface"
**Reads with:** [SRD-32](32_wrappers.md) (the fixture and its pull
plan), [SRD-13d](13d_op_template_scope.md) (op-template programs)

---

## Why

An op that is ready to run is three things that must agree: the
dispenser the adapter built, the program its names were resolved
against, and the plan of resolved indices its wrappers read through.
Today they are produced by three separate lookups and held in three
places, and their agreement is a convention.

For one op template, `activity.rs` does this:

1. `OpBuilder::canonical_kernel_for_op(name)` builds a kernel and
   hands it to the adapter's `map_op` as `parent`.
2. `OpBuilder::program_for_op(name)` is asked, separately, for the
   program the wrappers' `ScopeFixture` resolves names against. The
   sealed `PullPlan` goes into a vector parallel to the dispensers.
3. When a fiber starts, `FiberBuilder::attach_dispenser_kernels` asks
   each dispenser for `canonical_kernel()`, looks that kernel's
   `program_id` up in a map, and binds the fiber's per-op kernel from
   what it finds.

Step 3 gets the kernel of step 1 back only if the adapter kept it and
said so. `OpDispenser::canonical_kernel` has a default that returns
`None`. A leaf dispenser that does not override it gets no per-op
kernel; its cycle reads fall back to the fiber's main kernel
(`cycle_wires`, `resolve_pulls_for_idx`), while its plan from step 2
still holds indices into the op-template program. An index in range
reads a neighbouring wire and reports it under this op's name. One out
of range panics in the engine.

That happened: the scylla CQL dispensers did not override it and the
cassandra-cpp ones did, so one metric read another's value only under
`cqldriver=scylla`. What stands against a repeat is:

- a test that reads the adapters' source text for the words
  `fn canonical_kernel` (`tests/dispenser_canonical_kernel.rs`). It
  covers `crates/nmbrs-adapter-*` and nothing else, and a file that
  holds one leaf with the override and one without passes it;
- `PullPlan::check_program_match`, a pointer comparison on every op of
  every cycle that panics when the first op runs;
- a warning, in step 3, when a dispenser returns a kernel the builder
  does not recognise, after which that op reads the main kernel too.

All three find the disagreement after it exists. This record removes
the ways it can come to exist.

### What the code shows

- All 12 dispensers in the adapter crates store the `parent` they were
  given and return it from `canonical_kernel()`. None binds a kernel
  of its own under it. None reads the stored kernel for any other
  purpose: the field exists to be handed back.
- SRD-68 I-3 says a dispenser is constructed with a
  `SubcontextBuilder`, adds its matter, and materialises its kernel.
  That is not what shipped. The synthesis pipeline assembles each op
  template's matter before the activity runs, and `map_op` receives a
  finished kernel. The adapter has no say in which program its op
  runs on, so asking it afterwards which one it was is asking for a
  value the runtime already holds.
- Two wrappers ask the inner dispenser for its kernel at construction
  (`validation.rs` for `{name}` in params and `k:`/`r:`; `activity.rs`
  for a `tries` wire). Both have the op's kernel in reach from the
  caller.

## 1. Axioms

- **B1 — The runtime does not ask for what it gave.** The kernel an op
  is bound against is chosen by the runtime before `map_op` is called
  and is kept by the runtime. No dispenser reports its kernel.
- **B2 — One object per op.** The dispenser, the program, what a
  fiber's kernel is bound from, and the sealed pull plan are fields of
  one `BoundOp`. Nothing is held in a vector parallel to another.
- **B3 — Every op has a program.** An op with no matter of its own is
  bound against its phase's program, and its `BoundOp` says so. There
  is no `None`, and no cycle-time path that falls back to another
  kernel.
- **B4 — Agreement is made, not checked.** The plan is sealed against
  the program in the same object the fiber's kernel is bound from. A
  check on the measured path of what construction fixed is removed.

## 2. The types

In `nmbrs-runtime`, in a module of their own (`bound_op.rs`):

```rust
/// What one op template is bound against, made once by the
/// `OpBuilder` before the adapter maps the op.
pub struct OpBinding {
    /// The canonical kernel: what `map_op` and the wrappers read
    /// construction-time values from.
    kernel: Arc<dyn Kernel>,
    /// What a fiber's kernel for this op is bound from, with the
    /// interpreter program every index of this op is an index of.
    source: FiberSource,
    /// Whether the program is the op's own or its phase's.
    scope: OpScope,
}

/// Whose program an op is bound against.
pub enum OpScope {
    /// The op template has matter of its own (bindings, `result:`,
    /// metrics) and a program compiled from it.
    Own,
    /// The op adds nothing: it reads its phase's program.
    Phase,
}

/// An op that is ready to run.
pub struct BoundOp {
    dispenser: Arc<dyn OpDispenser>,
    binding: OpBinding,
    plan: PullPlan,
}
```

`FiberSource` is today's private `CanonicalSource` (the image a
per-fiber kernel binds from and the op-template module when there is
one), moved and renamed for what it is.

`OpBuilder::bind_op(name) -> OpBinding` replaces
`canonical_kernel_for_op` and the `canonicals` map each fiber searched
by a kernel's `program_id`. The lookups become one, and what was found
by identity afterwards is held from the start.

`OpBuilder::program_for_op` stays, for one caller: the pre-flight
validation of bind points, which runs before any op is bound and makes
no kernel (SRD-68 I-6). `bind_op` binds the program it returns.

`BoundOp::new` refuses a plan sealed against a program other than its
binding's. That is the comparison `PullPlan::check_program_match` made
on every op of every cycle, made once where the op is made.

`OpScope` is what "needs no bindings" is. It is not an absence: such
an op still reads names (the phase's), and its fiber kernel is bound
from the phase's program as it is today. The one place that asks is
the fiber's `needs_broadcast`, which today compares program pointers
to find out.

## 3. The path of one op

```text
binding   = op_builder.bind_op(name)
dispenser = adapter.map_op(template, binding.kernel()).await?
fixture   = ScopeFixture::new(binding.program())
dispenser = wrap(dispenser, template, &binding, &mut fixture) ...
bound     = BoundOp::new(dispenser, binding, fixture.seal())
```

- `map_op` keeps its signature. Its second argument is the kernel the
  op is bound against, and the adapter reads from it during
  construction as now (structural bind points, binder verification).
- `ScopeFixture::new` is called with the binding's program and nowhere
  else in the activity, so a plan cannot be sealed against a program
  other than its op's.
- A wrapper that needs construction-time values takes `&OpBinding`
  and reads its kernel. `ValidatingDispenser::wrap` and the `tries`
  lookup stop asking the inner dispenser.
- The activity holds `Arc<[BoundOp]>`. `pull_plans_per_template` and
  the dispenser vector it ran beside are gone. The list of dispensers
  the activity's metrics read adapter counters from is taken from the
  bound ops; nothing indexes it.

## 4. Fibers

`FiberBuilder::attach(&[BoundOp])` binds one kernel per op from
`bound.binding.source`, under the fiber's main kernel, as now. Every
slot is filled: `per_op_kernels` and `per_op_programs` lose their
`Option`, and with it go

- the `None` slot for a dispenser with no kernel;
- the branch for a kernel "not built by this activity" and its
  warning;
- the main-kernel arms of `cycle_wires` and `resolve_pulls_for_idx`;
- `PullPlan::check_program_match` (B4).

`write_op_template_input_for_idx` and
`pull_all_op_template_outputs_for_idx` keep their meaning with no
empty case to return early from.

The fiber's four vectors that ran parallel to the ops (kernels,
programs, side-effecting outputs, scope-value indices) are one
`FiberOp` per op.

## 5. What leaves

- `OpDispenser::canonical_kernel`, its default, the 12 overrides in
  the adapter crates and the ones in `synthesis.rs`'s tests.
  The fields that existed only to be returned go with them
  (`canonical_kernel` on the CQL, HTTP, stdout, plotter and testkit
  dispensers; `kernel` on logfile and host).
- `tests/dispenser_canonical_kernel.rs`. What it pinned by reading
  source cannot be written any more.
- `OpBuilder::canonical_kernel_for_op`, and the `Canonicals` map the
  fibers carried.
- `ValidatingDispenser::wrap`'s optional program and its "no kernel"
  paths. It takes the op's `&OpBinding`.

A dispenser that wants a construction-time value at cycle time reads
it in `map_op` and keeps the value, which is what every one of them
does now.

## 6. SRD-68, amended

I-3 is rewritten to what is true and to B1:

> **I-3. An op's kernel is made before its dispenser.** The matter of
> an op template is assembled by the synthesis pipeline, and its
> kernel is bound under the phase's before the adapter is asked for a
> dispenser. `map_op` receives that kernel and performs its one-time
> initialisation against it. The runtime keeps the kernel with the
> dispenser it was given to (SRD-121); the dispenser does not hand it
> back.

The "Adapter API surface" section, which shows `map_op` taking a
`&SubcontextBuilder`, is replaced by the signature that exists. I-1
(one kernel per dispenser) and I-4 (per-fiber kernels through the
standard mechanism) are unchanged, and I-1 is now held by B2 and B3
instead of by every leaf remembering an override.

## 7. Tests

- `bound_op/tests.rs`: an op says whose program it is bound against;
  the case that failed (an op with a program of its own, under a phase
  with a measure of its own, mapped by a dispenser that keeps nothing)
  reads its own measure; every op has a kernel in every fiber; a plan
  sealed against another program is refused by `BoundOp::new`.
- End to end, `metrics/synthetic_metrics.yaml` gained a `metric` rule
  that holds only when each op reads its own program: the ratio of
  `latency_window` (a wire of the op's own program) to
  `latency_curve_ms` (the phase's) is 1.05. Every adapter is now a
  dispenser that keeps nothing, so this example is the failed case.
- `crates/nmbrs/tests/cql_live.rs` runs the raw, prepared and batch
  dispensers of both CQL engines against a database, with `metric`
  rules holding two ops' measures to their own formulas. It is ignored
  by default (it needs a database on `localhost:9042`); both engines
  passed against a local Cassandra on 2026-12-08.
- `scope/relevancy_expected_from_shared.yaml` scores against ground
  truth read from a `shared` wire another phase's op wrote, in both
  spellings of `expected` (§9.1, §9.3).
- The runtime's own test dispensers returned `None` through the
  default and so never met the validation wrapper's construction-time
  path. They now bind an op like any other, and that found a defect
  (§9).
- `synthesis.rs`'s two tests that built a dispenser to hand a kernel
  back are over `BoundOp`.

## 8. Open

1. **Where the object is made.** The finding this answers proposed
   that the adapter's mapper return the object holding op, program
   and bindings. This record has the runtime make it and the adapter
   return a dispenser as now, because the adapter chooses none of the
   object's other fields and a value it must pass through unchanged
   is a value it can pass through wrong. If an adapter is ever to add
   matter of its own (I-3 as first written), `map_op` would return
   that matter for the runtime to bind, and still not a kernel.
2. **`OpBinding` to `map_op`, or the kernel.** Passing `&OpBinding`
   would let an adapter read `scope()`. No adapter has a use for it,
   so the kernel is passed. Settle if one appears.

## 9. Settled while building

1. **`relevancy.expected` is a wire's name, not a value.** The
   validation wrapper resolves `{name}` in an op's params once, at
   construction. It did so for `relevancy.expected: "{ground_truth}"`
   too. When that wire is a computed output the placeholder was left
   alone, which is every bundled workload. When it is an input (a
   capture, a source field) the name was replaced by what the input
   held before any cycle ran, and the wrapper then looked for a wire
   of that name. The tests that fed ground truth through an input had
   never reached this, because their dispensers reported no kernel.
   `expected` is now set aside while values are resolved.
2. **The scylla engine opens a session before its keyspace exists.**
   It asked the driver to connect into the configured keyspace, so the
   first phase of a workload that creates its keyspace could not get a
   session. The cassandra-cpp engine already looked the keyspace up
   and bound it only when present; the scylla engine now does the
   same. Found by the live test, on its first run.
3. **A bare `expected` reaches a wire of an outer scope.** On an op
   with no bindings of its own, `expected: truth` failed where
   `expected: "{truth}"` worked: `build_scope` took an op's evaluation
   block for references only where a name was in braces. The names the
   evaluation blocks give for wires are now read by one function
   (`scope::evaluation_wire_names`) for both scope builders, from one
   table of blocks and keys the unused-param check reads too.
4. **Both open points of §8 stand as written.** The runtime makes the
   object, and `map_op` is given the kernel.
