//! Names the tag lowerings and the script parser agree on: the tag side writes
//! them into the script it generates, the script parser recognises them.

/// The local a `<cfstoredproc>` block's result sets are held in while each
/// `<cfprocresult>` is assigned from them.
pub const PROC_RESULT_SETS_VAR: &str = "__cfproc_rs";

/// The local a `<cfstoredproc>` with OUT parameters keeps its
/// `{ resultSets, outputs }` result in.
pub const PROC_RESULT_VAR: &str = "__cfproc_r";

/// The local a `<cfstoredproc result=…>` keeps its start tick in, for
/// `executionTime`.
pub const PROC_START_TICK_VAR: &str = "__cfproc_t";
