//! Options a caller hands to a front end.

/// How a template or script is built into a syntax tree. `Default` is what an
/// ordinary compile uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrontendOptions {
    /// Build for a coverage recorder: tags that are statements of the source
    /// get a marker node, and expressions are read at their place in the
    /// template so their parts have true extents. The caller decides; the front
    /// end does not read any global. Exists only with the `coverage` feature.
    #[cfg(feature = "coverage")]
    pub coverage: bool,
}
