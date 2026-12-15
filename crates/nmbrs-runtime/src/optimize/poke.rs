// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! The input a settle pulse positions on the objective kernel.

use polydat::Kernel;

/// How a settle pulse writes its ordinal into the objective kernel: as
/// one of the kernel's coordinates, which are put together, or as a
/// named input written on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Poke {
    /// The input is the coordinate at `position` among `coordinates`,
    /// the kernel's coordinate names in order.
    Coordinate {
        /// The poked coordinate's position among `coordinates`.
        position: usize,
        /// Every coordinate of the kernel, in order.
        coordinates: Vec<String>,
    },
    /// The input is a named, non-coordinate input.
    Input(String),
}

impl Poke {
    /// The poke for `name` on `kernel`, or `None` when the kernel has
    /// no input of that name.
    pub(crate) fn resolve(kernel: &dyn Kernel, name: &str) -> Option<Self> {
        kernel.input_port_type(name)?;
        let coordinates: Vec<String> = kernel
            .input_names()
            .into_iter()
            .take(kernel.coord_count())
            .collect();
        Some(match coordinates.iter().position(|n| n == name) {
            Some(position) => Poke::Coordinate {
                position,
                coordinates,
            },
            None => Poke::Input(name.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kernel(source: &str) -> Box<dyn Kernel> {
        polydat::dsl::compile(source, &polydat::dsl::CompileOptions::default()).expect("compile")
    }

    #[test]
    fn a_coordinate_is_poked_by_its_position() {
        let k = kernel("input cycle: u64\ny := cycle + 1\n");
        assert_eq!(
            Poke::resolve(k.as_ref(), "cycle"),
            Some(Poke::Coordinate {
                position: 0,
                coordinates: vec!["cycle".into()],
            })
        );
    }

    #[test]
    fn an_extern_is_poked_by_name() {
        let k = kernel("input cycle: u64\nextern gen: u64 = 0\ny := cycle + gen\n");
        assert_eq!(
            Poke::resolve(k.as_ref(), "gen"),
            Some(Poke::Input("gen".into()))
        );
    }

    #[test]
    fn a_name_with_no_input_has_no_poke() {
        let k = kernel("input cycle: u64\ny := cycle\n");
        assert_eq!(Poke::resolve(k.as_ref(), "missing"), None);
    }
}
