// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! The engine nmbrs runs its kernels on.
//!
//! Scope synthesis reads program structure on the interpreter
//! (`PolydatProgram`), and pull plans and cycle wires list their names
//! from the interpreter's program. Every kernel that runs — each scope
//! of the tree ([`crate::scope_kernel::ScopeKernel`]), each fiber's main
//! kernel, its per-op kernels, the kernels adapters hold — runs on a
//! compiled engine instead, bound under its parent through the
//! engine-neutral `Kernel` surface (polydat's native_scope_trees.md),
//! and is read and written by name.
//!
//! A compiled image stands in for an interpreter program only where it
//! has the same inputs, outputs and coordinate count, so every name the
//! program lists is one the image answers. Order is not compared: no
//! position is shared between kernels (polydat seals a position to its
//! own kernel). An image that disagrees is not used.

use std::sync::Arc;

use polydat::kernel::subcontext::{Child, RootMarker, ScopeModule};
use polydat::kernel::{KernelProgram, PolydatProgram};

/// The module an op-template scope finalizes to: its interpreter
/// program plus the settings and write-throughs every other engine's
/// image is built from.
pub type OpTemplateModule = ScopeModule<Child<RootMarker>>;

/// The engine scope, fiber and per-op kernels run on: polydat's default, the
/// most native form the build has.
pub fn fiber_engine() -> polydat::Engine {
    polydat::Engine::default()
}

/// Whether `image` has `program`'s inputs and listed outputs, by name,
/// and its coordinate count — the condition for reading every name
/// `program` lists from a kernel of `image`. `Err` names what differs.
pub fn agrees(program: &PolydatProgram, image: &Arc<dyn KernelProgram>) -> Result<(), String> {
    use std::collections::BTreeSet;
    let kernel = image.clone().create_kernel();
    let differ = |what: &str, ours: BTreeSet<String>, theirs: BTreeSet<String>| {
        let missing: Vec<&String> = ours.difference(&theirs).collect();
        let extra: Vec<&String> = theirs.difference(&ours).collect();
        if missing.is_empty() && extra.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "its compiled image's {what} differ: missing {missing:?}, extra {extra:?}"
            ))
        }
    };
    differ(
        "inputs",
        program.input_names().into_iter().collect(),
        kernel.input_names().into_iter().collect(),
    )?;
    // The outputs a kernel lists: those the program wrote, none the
    // compiler made for a part of an expression (`r__anon_0`); every
    // output is still read by name on every engine.
    differ(
        "listed outputs",
        program
            .listed_output_names()
            .into_iter()
            .map(str::to_string)
            .collect(),
        kernel.output_names().into_iter().collect(),
    )?;
    if kernel.coord_count() != program.coord_count() {
        return Err(format!(
            "its compiled image has {} coordinates, the program {}",
            kernel.coord_count(),
            program.coord_count()
        ));
    }
    Ok(())
}

/// The fiber-engine image of a scope module, or `None` when the
/// engine refuses it or it disagrees with the module's program; the
/// module's kernels then stay on the interpreter.
pub fn module_image(module: &OpTemplateModule, context: &str) -> Option<Arc<dyn KernelProgram>> {
    match module.program_on(fiber_engine()) {
        Ok(image) => match agrees(module.program(), &image) {
            Ok(()) => Some(image),
            Err(why) => {
                warn_interpreter(context, &why);
                None
            }
        },
        Err(e) => {
            warn_interpreter(context, &e.to_string());
            None
        }
    }
}

/// The fiber-engine image of a scope compiled from `source` under
/// `options`, the same inputs that produced `program`; `None`, with a
/// warning, when it cannot stand in for `program`.
pub fn source_image(
    program: &PolydatProgram,
    source: &str,
    options: &polydat::dsl::CompileOptions,
    context: &str,
) -> Option<Arc<dyn KernelProgram>> {
    let options = options.clone().engine(fiber_engine());
    match polydat::dsl::compile(source, &options) {
        Ok(kernel) => {
            let image = kernel.into_program();
            match agrees(program, &image) {
                Ok(()) => Some(image),
                Err(why) => {
                    warn_interpreter(context, &why);
                    None
                }
            }
        }
        Err(e) => {
            warn_interpreter(context, &e.to_string());
            None
        }
    }
}

fn warn_interpreter(context: &str, reason: &str) {
    crate::diag!(
        crate::observer::LogLevel::Warn,
        "{context}: kernels stay on the interpreter ({} unavailable: {reason})",
        fiber_engine()
    );
}
