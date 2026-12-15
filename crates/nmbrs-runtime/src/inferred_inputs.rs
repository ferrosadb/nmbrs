// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! Which scopes infer their coordinates from the names their bodies read.
//!
//! A scope nmbrs builds under a parent reads the parent's names, and
//! polydat refuses a name the body reads that neither it nor the parent
//! declares (polydat_grammar.md §4), unless the build infers coordinates
//! (`SubcontextBuilder::infer_coordinates`, subcontext_construction.md
//! §2.5). polydat applies that inference whatever the parent has, so
//! nmbrs chooses where it applies: only the first scope to take
//! coordinates, which is a body that declares no `input` under a parent
//! with no coordinates (a phase under a workload root or a `for_each`
//! scope). There the names the body reads that nothing declares are its
//! coordinates, as a top-level program's are. Anywhere else such a name
//! is refused, so a typo is never read as a coordinate that reads 0.

use polydat::Kernel;
use polydat::dsl::ast::Statement;
use polydat::kernel::subcontext::BodyFragment;

/// Whether `body`, built under `parent`, infers its coordinates: the
/// parent has no coordinates and the body declares no `input`. A source
/// that does not parse infers none; the build refuses it with the
/// parser's reason.
pub(crate) fn infers_coordinates(parent: &dyn Kernel, body: &BodyFragment) -> bool {
    if parent.coord_count() > 0 {
        return false;
    }
    let declares_input = |statements: &[Statement]| {
        statements
            .iter()
            .any(|s| matches!(s, Statement::InputDecl(_)))
    };
    match body {
        BodyFragment::PolydatSource(source) => {
            polydat::dsl::parse_polydat(source).is_ok_and(|file| !declares_input(&file.statements))
        }
        BodyFragment::Statements(statements) => !declares_input(statements),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(source: &str) -> Box<dyn Kernel> {
        polydat::dsl::compile(source, &polydat::dsl::CompileOptions::default()).expect("compile")
    }

    fn body(source: &str) -> BodyFragment {
        BodyFragment::PolydatSource(source.to_string())
    }

    #[test]
    fn a_body_under_a_parent_with_no_coordinates_infers_its_own() {
        let parent = compile("extern seed: u64 = 0\nx := seed + 1\n");
        assert!(infers_coordinates(
            parent.as_ref(),
            &body("y := lane + seed\n")
        ));
    }

    #[test]
    fn a_parent_with_coordinates_gives_them_and_the_body_infers_none() {
        let parent = compile("input cycle: u64\nx := cycle + 1\n");
        assert!(!infers_coordinates(
            parent.as_ref(),
            &body("y := cycle + sede\n")
        ));
    }

    #[test]
    fn a_body_that_declares_an_input_infers_none() {
        let parent = compile("extern seed: u64 = 0\nx := seed + 1\n");
        assert!(!infers_coordinates(
            parent.as_ref(),
            &body("input lane: u64\ny := lane + row\n")
        ));
    }
}
