// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! An op that is ready to run, and what it was bound against (SRD-121).
//!
//! Three things about an op must agree: the dispenser its adapter built,
//! the program its names were resolved against, and the plan of resolved
//! indices its wrappers read through. They are made here as one object,
//! in this order:
//!
//! 1. [`crate::synthesis::OpBuilder::bind_op`] makes the op's
//!    [`OpBinding`]: its kernel, its program, and what a fiber's kernel
//!    for it is bound from.
//! 2. The adapter's `map_op` is given that kernel and returns a
//!    dispenser. It does not hand the kernel back; the runtime kept it.
//! 3. The wrappers' [`ScopeFixture`](crate::fixture::ScopeFixture) is
//!    made over the binding's program and sealed into a
//!    [`PullPlan`].
//! 4. [`BoundOp::new`] holds all three.
//!
//! A fiber binds its kernel for the op from the same object
//! ([`crate::synthesis::FiberBuilder::attach`]), so the plan is resolved
//! against a kernel of the program it was sealed against by construction.

use std::sync::Arc;

use polydat::Kernel;
use polydat::kernel::{KernelProgram, PolydatProgram};

use crate::adapter::OpDispenser;
use crate::fiber_engine::OpTemplateModule;
use crate::fixture::PullPlan;

/// What a fiber's kernel for one op is bound from.
#[derive(Clone)]
pub(crate) struct FiberSource {
    /// The interpreter program whose names the op's kernels list. A
    /// native image of it answers the same names (`fiber_engine::agrees`).
    pub(crate) program: Arc<PolydatProgram>,
    /// The image a per-fiber kernel is bound from when there is no
    /// module: the scope's own engine program, or the interpreter
    /// program when nothing better stands in for it.
    pub(crate) image: Arc<dyn KernelProgram>,
    /// The op-template module a per-fiber kernel is instantiated from on
    /// the fiber engine, when the op has one.
    pub(crate) module: Option<Arc<OpTemplateModule>>,
}

impl FiberSource {
    /// A program with no other image: per-fiber kernels bind it on the
    /// interpreter.
    pub(crate) fn interpreted(program: Arc<PolydatProgram>) -> Self {
        Self {
            image: program.clone(),
            program,
            module: None,
        }
    }
}

/// Whose program an op is bound against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpScope {
    /// The op template has matter of its own (bindings, `result:`,
    /// metrics) and a program compiled from it.
    Own,
    /// The op adds nothing: it reads its phase's program.
    Phase,
}

/// What one op template is bound against. Made once per op by
/// [`crate::synthesis::OpBuilder::bind_op`], before the adapter maps the
/// op.
pub struct OpBinding {
    /// The canonical kernel: what `map_op` and the wrappers read
    /// construction-time values from.
    kernel: Arc<dyn Kernel>,
    /// What a fiber's kernel for this op is bound from, with the
    /// program that resolves the op's indices.
    source: FiberSource,
    /// Whether that program is the op's own or its phase's.
    scope: OpScope,
}

impl OpBinding {
    /// A binding of `kernel`, whose per-fiber kernels come from `source`.
    pub(crate) fn new(kernel: Arc<dyn Kernel>, source: FiberSource, scope: OpScope) -> Self {
        Self {
            kernel,
            source,
            scope,
        }
    }

    /// The kernel the op is bound against. An adapter's `map_op` and a
    /// wrapper's constructor read construction-time values from it.
    pub fn kernel(&self) -> &Arc<dyn Kernel> {
        &self.kernel
    }

    /// The interpreter program every index of this op is an index of:
    /// the one a [`ScopeFixture`](crate::fixture::ScopeFixture) for the
    /// op is made over.
    pub fn program(&self) -> &Arc<PolydatProgram> {
        &self.source.program
    }

    /// Whether the program is the op's own or its phase's.
    pub fn scope(&self) -> OpScope {
        self.scope
    }

    /// What a fiber's kernel for this op is bound from.
    pub(crate) fn source(&self) -> &FiberSource {
        &self.source
    }
}

/// An op that is ready to run: its dispenser with every wrapper applied,
/// what it was bound against, and its wrappers' sealed pull plan.
pub struct BoundOp {
    dispenser: Arc<dyn OpDispenser>,
    binding: OpBinding,
    plan: PullPlan,
}

impl BoundOp {
    /// Hold `dispenser` with the `binding` it was mapped against and the
    /// `plan` its wrappers sealed.
    ///
    /// # Panics
    /// When `plan` was sealed against a program other than the
    /// binding's. A plan holds indices, so resolving it against another
    /// program reads other wires under this op's names. That is a wiring
    /// bug in the caller and is refused here, once, where the op is
    /// made.
    pub fn new(dispenser: Arc<dyn OpDispenser>, binding: OpBinding, plan: PullPlan) -> Self {
        assert!(
            Arc::ptr_eq(plan.program(), binding.program()),
            "a pull plan sealed against one program was given to an op bound \
             against another.\n  plan program outputs:    {:?}\n  binding program outputs: {:?}\n\
             Make the op's `ScopeFixture` over `OpBinding::program()`.",
            plan.program().output_names(),
            binding.program().output_names(),
        );
        Self {
            dispenser,
            binding,
            plan,
        }
    }

    /// The op's dispenser, wrappers applied.
    pub fn dispenser(&self) -> &Arc<dyn OpDispenser> {
        &self.dispenser
    }

    /// What the op was bound against.
    pub fn binding(&self) -> &OpBinding {
        &self.binding
    }

    /// The wrappers' sealed pull plan, whose indices are the binding's
    /// program's.
    pub fn plan(&self) -> &PullPlan {
        &self.plan
    }
}

#[cfg(test)]
mod tests;
