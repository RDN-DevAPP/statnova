//! Offline NIST StRD numerical validation, global edge-case sweep, and performance suite.

#![deny(clippy::all)]

/// Returns the total number of procedures registered across all 4 StatNova statistical crates.
pub fn build_full_registry() -> stat_core::prelude::ProcedureRegistry {
    let mut reg = stat_core::prelude::ProcedureRegistry::new();
    let _ = stat_base::register_all(&mut reg);
    let _ = stat_glm::register_all(&mut reg);
    let _ = stat_ml::register_all(&mut reg);
    let _ = stat_addons::register_all(&mut reg);
    reg
}
