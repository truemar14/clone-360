//! CAM: computer-aided manufacturing. **Stub.**
//!
//! Will hold setups, tool libraries, 2.5D/3D milling and turning strategies, toolpath
//! simulation and G-code post-processors, all reading geometry from `model`.
//! Nothing is implemented yet; the crate exists so the dependency graph and CI include
//! it from day one.

/// Placeholder for a machining setup (stock, work coordinate system, operations).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Setup {
    /// User-visible name.
    pub name: String,
}
