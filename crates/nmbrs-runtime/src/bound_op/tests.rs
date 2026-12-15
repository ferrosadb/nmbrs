// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use polydat::ast::Value;
use polydat::iteration::source::SourceItem;
use polydat::kernel::subcontext::{BodyFragment, SubcontextBuilder};

use super::*;
use crate::adapter::{ExecutionError, OpResult};
use crate::fixture::{ExecCtx, ScopeFixture};
use crate::scope_kernel::ScopeKernel;
use crate::synthesis::OpBuilder;

/// A dispenser that keeps nothing of what it was mapped against, which
/// is every dispenser: the runtime holds the op's binding.
struct KeepsNothing;

impl OpDispenser for KeepsNothing {
    fn execute<'a>(
        &'a self,
        _cycle: u64,
        _ctx: &'a ExecCtx<'a>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<OpResult, ExecutionError>> + Send + 'a>,
    > {
        Box::pin(async move { Ok(OpResult::default()) })
    }
}

/// A phase with a measure of its own, and a builder over it that knows
/// one op, `own`, with a program of its own reading the phase's measure.
fn phase_with_one_op_of_its_own() -> OpBuilder {
    let phase = Arc::new(
        ScopeKernel::compile(
            "input cycle: u64\n\
             phase_measure := cycle + 1000\n",
        )
        .expect("the phase compiles"),
    );
    let mut op = SubcontextBuilder::under(phase.kernel());
    op.body(BodyFragment::PolydatSource(
        "extern phase_measure: u64\n\
         op_measure := phase_measure * 2\n"
            .into(),
    ));
    let module = Arc::new(op.finalize().expect("the op's module"));
    OpBuilder::new(phase)
        .with_op_template_programs(HashMap::from([(
            "own".to_string(),
            module.program().clone(),
        )]))
        .with_op_template_modules([("own".to_string(), module)])
}

/// The cycle a fiber is at, as the executor sets it.
fn at_cycle(fiber: &mut crate::synthesis::FiberBuilder, cycle: u64) {
    fiber.put_coordinates(&[cycle]);
    fiber.set_source_item(&SourceItem {
        ordinal: cycle,
        fields: Vec::new(),
    });
}

#[test]
fn an_op_says_whose_program_it_is_bound_against() {
    let builder = phase_with_one_op_of_its_own();
    let own = builder.bind_op("own");
    let plain = builder.bind_op("plain");
    assert_eq!(own.scope(), OpScope::Own);
    assert_eq!(plain.scope(), OpScope::Phase);
    assert!(Arc::ptr_eq(plain.program(), &builder.program()));
    assert!(!Arc::ptr_eq(own.program(), &builder.program()));
    assert!(own.program().resolve_output("op_measure").is_some());
    assert!(plain.program().resolve_output("op_measure").is_none());
}

/// The defect SRD-121 removes the room for: an op with a program of its
/// own, under a phase with a measure of its own, mapped by a dispenser
/// that reports no kernel. Its plan held indices into the op's program
/// and was resolved against the phase's kernel, so the op's measure read
/// the phase's.
#[test]
fn each_op_reads_its_own_program_whatever_its_dispenser_keeps() {
    let builder = phase_with_one_op_of_its_own();

    let own = builder.bind_op("own");
    let mut own_fx = ScopeFixture::new(own.program().clone());
    let op_measure = own_fx.register_pull("op_measure").expect("the op's wire");

    let plain = builder.bind_op("plain");
    let mut plain_fx = ScopeFixture::new(plain.program().clone());
    let phase_measure = plain_fx
        .register_pull("phase_measure")
        .expect("the phase's wire");

    let ops = vec![
        BoundOp::new(Arc::new(KeepsNothing), own, own_fx.seal()),
        BoundOp::new(Arc::new(KeepsNothing), plain, plain_fx.seal()),
    ];

    let mut fiber = builder.create_fiber_builder();
    fiber.attach(&ops);
    for cycle in [0, 7, 41] {
        at_cycle(&mut fiber, cycle);
        let pulls = fiber.resolve_op_pulls(0, &ops[0]);
        assert_eq!(pulls.get(op_measure), &Value::U64((cycle + 1000) * 2));
        let pulls = fiber.resolve_op_pulls(1, &ops[1]);
        assert_eq!(pulls.get(phase_measure), &Value::U64(cycle + 1000));
    }
}

#[test]
fn every_op_has_a_kernel_in_every_fiber() {
    use crate::wires::WireSource as _;
    let builder = phase_with_one_op_of_its_own();
    let ops: Vec<BoundOp> = ["own", "plain", "another_plain"]
        .into_iter()
        .map(|name| {
            let binding = builder.bind_op(name);
            let plan = ScopeFixture::new(binding.program().clone()).seal();
            BoundOp::new(Arc::new(KeepsNothing), binding, plan)
        })
        .collect();
    let mut fiber = builder.create_fiber_builder();
    fiber.attach(&ops);
    at_cycle(&mut fiber, 3);
    // The phase's measure is read through every op's kernel; the op's
    // own measure only through the op that has it.
    for idx in 0..ops.len() {
        assert_eq!(
            fiber.cycle_wires(idx).get("phase_measure"),
            Some(Value::U64(1003)),
            "op #{idx}"
        );
    }
    assert_eq!(
        fiber.cycle_wires(0).get("op_measure"),
        Some(Value::U64(2006))
    );
    assert_eq!(fiber.cycle_wires(1).get("op_measure"), None);
}

#[test]
#[should_panic(expected = "sealed against one program")]
fn a_plan_sealed_against_another_program_is_refused_where_the_op_is_made() {
    let builder = phase_with_one_op_of_its_own();
    let own = builder.bind_op("own");
    let phase_plan = ScopeFixture::new(builder.program()).seal();
    let _ = BoundOp::new(Arc::new(KeepsNothing), own, phase_plan);
}
