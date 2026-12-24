//! Source-level foundations shared by the CFML front ends: positions (code-point
//! offsets), source marks, the constants the tag lowerings and the script parser
//! agree on, the registry of extension-declared tags, the options a caller hands
//! a front end, and scanners that locate strings, comments and tag islands
//! without building a tree. No dependencies, so it compiles first.

pub mod ext_tags;
pub mod lowering;
pub mod marks;
pub mod options;
pub mod position;
pub mod query_options;
pub mod scan;
