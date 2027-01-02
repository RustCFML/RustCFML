//! The coverage probe entry points of a build WITHOUT the `coverage` feature.
//!
//! `compiler.rs` calls these at every place `coverage.rs` puts a probe. Here each is an empty
//! `#[inline(always)]` function (or a constant), so the call sites compile to nothing: no state
//! is carried, no registry exists and the bytecode is exactly that of a compiler that never had
//! probes. The three coverage ops stay declared in `BytecodeOp` (their serialized indices must not
//! depend on the feature) but nothing here can emit one.

use super::*;
use cfml_common::position::SourceLocation;

/// No state without coverage.
#[derive(Default)]
pub(super) struct CovState;

pub(super) type Probes = Option<(u32, u32, u32)>;

/// No properties to emit.
pub(super) struct CovProps;

impl CovProps {
    #[inline(always)]
    pub(super) fn is_empty(&self) -> bool {
        true
    }
}

impl CfmlCompiler {
    #[inline(always)]
    pub(super) fn inherit_coverage(&mut self, _parent: &Self) {}

    #[inline(always)]
    pub(super) fn cov_on(&self) -> bool {
        false
    }

    #[inline(always)]
    pub(super) fn cov_line_enter(&mut self, _loc: &SourceLocation) -> u32 {
        0
    }

    #[inline(always)]
    pub(super) fn cov_line_leave(&mut self, _saved: u32) {}

    #[inline(always)]
    pub(super) fn cov_for_init_enter(&mut self) {}

    #[inline(always)]
    pub(super) fn cov_for_init_leave(&mut self) {}

    #[inline(always)]
    pub(super) fn cov_header_enter(&mut self) {}

    #[inline(always)]
    pub(super) fn cov_header_leave(&mut self) {}

    #[inline(always)]
    pub(super) fn cov_before_statement(&mut self, _stmt: &Statement, _instructions: &mut Vec<BytecodeOp>) {}

    #[inline(always)]
    pub(super) fn cov_counts_properties(&self, _component: &Component) -> bool {
        false
    }

    #[inline(always)]
    pub(super) fn cov_property_queue(&self, _component: &Component) -> CovProps {
        CovProps
    }

    #[inline(always)]
    pub(super) fn cov_properties_before(&mut self, _props: &mut CovProps, _stmt: &Statement, _instructions: &mut Vec<BytecodeOp>) {}

    #[inline(always)]
    pub(super) fn cov_properties_rest(&mut self, _props: CovProps, _instructions: &mut Vec<BytecodeOp>) {}

    #[inline(always)]
    pub(super) fn cov_and_or_probes(&mut self, _kind: &'static str, _binop: &BinaryOp) -> (Probes, Probes) {
        (None, None)
    }

    #[inline(always)]
    pub(super) fn cov_ternary_probes(&mut self, _tern: &Ternary) -> Probes {
        None
    }

    #[inline(always)]
    pub(super) fn cov_elvis_probes(&mut self, _elvis: &Elvis) -> Probes {
        None
    }

    #[inline(always)]
    pub(super) fn cov_arrow_body(&mut self, _loc: &SourceLocation, _instructions: &mut Vec<BytecodeOp>) -> u32 {
        0
    }

    /// The `if` / `switch` / `try` / `catch` arm of a decision: a probe with coverage on.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn cov_arm(
        &mut self,
        _generated: bool,
        _empty: bool,
        _decision: &'static str,
        _decision_loc: &SourceLocation,
        _label: &'static str,
        _arm: u16,
        _loc: &SourceLocation,
        _condition: Option<&Expression>,
        _instructions: &mut Vec<BytecodeOp>,
    ) {
    }

    /// A loop body with its coverage hit in front: never, without coverage.
    #[inline(always)]
    pub(super) fn loop_body_with_hit(
        &mut self,
        _loop_loc: &SourceLocation,
        _condition: Option<&Expression>,
        _body: &[Statement],
    ) -> Option<Vec<Statement>> {
        None
    }

    #[inline(always)]
    pub(super) fn compile_statement(&mut self, stmt: &Statement, instructions: &mut Vec<BytecodeOp>) {
        self.compile_statement_inner(stmt, instructions)
    }

    /// Compile one block's statements.
    pub(super) fn compile_stmts(&mut self, stmts: &[Statement], instructions: &mut Vec<BytecodeOp>) {
        for stmt in stmts {
            self.compile_statement(stmt, instructions);
        }
    }
}
