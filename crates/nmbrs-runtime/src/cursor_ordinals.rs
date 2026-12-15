// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! Writing a phase's cursor ordinals into its kernels (SRD 22, amendment
//! 2026-12-15, C2).
//!
//! A cursor is read through its projections (`q.ordinal`, the wire
//! `q__ordinal`), and its ordinal is an input of each kernel that declares
//! it. The cursor's source (`crate::cursor_sources`) is the only authority
//! for its position: the item the source yields for a dispatched row
//! carries the ordinal, and it is written here, by name, into every
//! kernel of the fiber that has the cursor's ordinal input. Nothing else
//! writes an ordinal input.
//!
//! The phase's cursors are numbered in the order the fiber is given them:
//! the driving cursor first (its item is the dispatched row's), then the
//! other targeted cursors (each one's item comes from its own source,
//! one per row).

use polydat::Kernel;
use polydat::ast::Value;

/// One kernel's ordinal inputs for the phase's cursors: for each cursor
/// the kernel declares an ordinal input for, the cursor's position in the
/// fiber's list and the input's name.
#[derive(Debug, Clone, Default)]
pub(crate) struct KernelCursors {
    inputs: Vec<(usize, String)>,
}

impl KernelCursors {
    /// The ordinal inputs `kernel` has for `cursors` (driving first).
    pub(crate) fn on(kernel: &dyn Kernel, cursors: &[String]) -> Self {
        let inputs = cursors
            .iter()
            .enumerate()
            .map(|(i, cursor)| (i, crate::cursor_sources::ordinal_input(cursor)))
            .filter(|(_, input)| kernel.input_port_type(input).is_some())
            .collect();
        Self { inputs }
    }

    /// Write cursor `cursor`'s `ordinal` into `kernel`, when the kernel
    /// has that cursor's ordinal input.
    pub(crate) fn put(&self, kernel: &mut dyn Kernel, cursor: usize, ordinal: u64) {
        for (_, input) in self.inputs.iter().filter(|(i, _)| *i == cursor) {
            put_ordinal(kernel, input, ordinal);
        }
    }

    /// Write row `row` of `rows` (the other cursors' ordinals for an op's
    /// run) into `kernel`. Cursor 0, the driving cursor, is not in
    /// `rows`: its ordinal is the row's own.
    pub(crate) fn put_row(&self, kernel: &mut dyn Kernel, rows: &CursorRows, row: usize) {
        for (cursor, input) in &self.inputs {
            if let Some(ordinal) = rows.ordinal(*cursor, row) {
                put_ordinal(kernel, input, ordinal);
            }
        }
    }

    /// The driving cursor's ordinal input on this kernel, if it has one.
    pub(crate) fn driving_input(&self) -> Option<&str> {
        self.inputs
            .iter()
            .find(|(i, _)| *i == 0)
            .map(|(_, input)| input.as_str())
    }
}

/// The ordinals the other targeted cursors yielded for one op's run, one
/// per row: `ordinals[c - 1][row]` is cursor `c`'s ordinal for the row
/// (cursor 0 drives, and its ordinal is the row's own).
#[derive(Debug, Clone, Default)]
pub(crate) struct CursorRows {
    /// The driving ordinal of the run's first row.
    pub base: u64,
    ordinals: Vec<Vec<u64>>,
}

impl CursorRows {
    /// The run starting at driving ordinal `base`, with each other
    /// cursor's ordinals for its rows.
    pub(crate) fn new(base: u64, ordinals: Vec<Vec<u64>>) -> Self {
        Self { base, ordinals }
    }
    /// Cursor `cursor`'s ordinal for row `row`, or `None` for the driving
    /// cursor or a row the run does not have.
    fn ordinal(&self, cursor: usize, row: usize) -> Option<u64> {
        cursor
            .checked_sub(1)
            .and_then(|c| self.ordinals.get(c))
            .and_then(|o| o.get(row))
            .copied()
    }
}

/// Reserve `run_len` rows from each of `readers`, the other targeted
/// cursors' sources: each cursor's ordinals for the run, in cursor order.
/// A run some cursor cannot fill is truncated to the rows every cursor
/// can (C5: that cursor is exhausted, and the phase completes after this
/// run). `None` when a cursor has no row left: the phase is complete.
pub(crate) fn reserve_rows(
    readers: &mut [Box<dyn polydat::iteration::source::DataSource>],
    run_len: usize,
) -> Option<Vec<Vec<u64>>> {
    let mut ordinals = Vec::with_capacity(readers.len());
    for reader in readers.iter_mut() {
        let range = reader.reserve(run_len)?;
        ordinals.push(
            range
                .map(|position| reader.render_item(position).ordinal)
                .collect::<Vec<u64>>(),
        );
    }
    let rows = ordinals.iter().map(Vec::len).min().unwrap_or(0);
    if rows == 0 {
        return None;
    }
    for o in &mut ordinals {
        o.truncate(rows);
    }
    Some(ordinals)
}

/// The ordinals a kernel's wires write when a batch advances them to a
/// row (`WireSource::advance`): the driving cursor's ordinal input, which
/// takes the row's driving ordinal, and the other cursors' rows.
#[derive(Debug, Clone, Default)]
pub(crate) struct RowCursors {
    pub(crate) cursors: KernelCursors,
    pub(crate) rows: CursorRows,
}

impl RowCursors {
    /// Write the cursors' ordinals for the row whose driving ordinal is
    /// `coord` into `kernel`.
    pub(crate) fn advance(&self, kernel: &mut dyn Kernel, coord: u64) {
        if let Some(input) = self.cursors.driving_input() {
            put_ordinal(kernel, input, coord);
        }
        if let Some(row) = coord.checked_sub(self.rows.base) {
            self.cursors.put_row(kernel, &self.rows, row as usize);
        }
    }
}

/// Write `ordinal` into the ordinal input `input`.
///
/// # Panics
/// When the input refuses a `u64`: it is a cursor's own `u64` ordinal
/// projection, so a refusal is a kernel that does not match the program
/// it was bound from.
fn put_ordinal(kernel: &mut dyn Kernel, input: &str, ordinal: u64) {
    kernel
        .set_input(input, Value::U64(ordinal))
        .unwrap_or_else(|e| panic!("cursor ordinal '{input}' refused {ordinal}: {e}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(source: &str) -> Box<dyn Kernel> {
        polydat::dsl::compile(source, &polydat::dsl::CompileOptions::default()).expect("compile")
    }

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn each_cursor_reads_its_own_ordinal() {
        let mut k = compile(
            "input cycle: u64\ncursor a = range(0, 1000)\ncursor b = range(0, 10)\n\
             x := a.ordinal\ny := b.ordinal\n",
        );
        let cursors = KernelCursors::on(k.as_ref(), &names(&["a", "b"]));
        k.put_coordinates(&[150]);
        cursors.put(k.as_mut(), 0, 150);
        let rows = CursorRows::new(150, vec![vec![7, 8]]);
        cursors.put_row(k.as_mut(), &rows, 0);
        assert_eq!(k.pull("x").as_u64(), 150);
        assert_eq!(k.pull("y").as_u64(), 7);
    }

    #[test]
    fn advancing_to_a_row_writes_that_rows_ordinals() {
        let mut k = compile(
            "input cycle: u64\ncursor a = range(0, 1000)\ncursor b = range(0, 10)\n\
             x := a.ordinal\ny := b.ordinal\n",
        );
        let row_cursors = RowCursors {
            cursors: KernelCursors::on(k.as_ref(), &names(&["a", "b"])),
            rows: CursorRows::new(150, vec![vec![7, 8]]),
        };
        k.put_coordinates(&[151]);
        row_cursors.advance(k.as_mut(), 151);
        assert_eq!(k.pull("x").as_u64(), 151);
        assert_eq!(k.pull("y").as_u64(), 8);
    }

    #[test]
    fn a_kernel_without_the_cursor_is_not_written() {
        let k = compile("input cycle: u64\nn := cycle + 1\n");
        let cursors = KernelCursors::on(k.as_ref(), &names(&["q"]));
        assert!(cursors.driving_input().is_none());
    }
}
