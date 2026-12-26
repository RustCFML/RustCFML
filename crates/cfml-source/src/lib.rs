//! Source-level foundations shared by the CFML front ends: positions, the
//! constants the tag lowerings and the script parser agree on, and scanners
//! that locate strings, comments and tag islands without building a tree.
//! No dependencies, so it compiles first.

pub mod lowering;
pub mod marks;
pub mod position;
pub mod query_options;
pub mod scan;
