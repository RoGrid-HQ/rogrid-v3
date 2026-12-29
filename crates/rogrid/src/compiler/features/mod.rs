pub mod entrypoints;
pub mod imports;
pub mod inspector;
pub mod net;
pub mod packages;
pub mod state;

use crate::compiler::feature::Feature;

/// Single registry of active compiler features.
///
/// Every compiler feature lives in its own folder under `compiler/features/<name>/`,
/// implements `Feature`, and is registered here.
pub fn registered_features() -> Vec<Box<dyn Feature>> {
    vec![
        Box::new(inspector::InspectorFeature),
        Box::new(entrypoints::EntrypointsFeature),
        Box::new(imports::ImportsFeature),
        Box::new(packages::PackagesFeature),
        Box::new(net::NetFeature),
        Box::new(state::StateFeature),
    ]
}
