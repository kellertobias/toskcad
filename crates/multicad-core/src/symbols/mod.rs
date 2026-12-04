//! Pinned reusable source definitions and transaction-owned canonical variants.
pub mod architecture;
mod local;
mod remap;
mod source;
mod types;
pub use local::{PROJECT_LOCAL_CAPABILITY, ProjectLocalSymbol, is_project_local, project_local};
pub(crate) use local::{PROJECT_LOCAL_TYPE, project_local_archived_parts};
pub use source::{
    authored_plan_instances, definitions, instances, read_definition, read_instance, symbol_plan,
    symbol_plan_representation,
};
pub use types::*;
pub const DEFINITION_TYPE: &str = "symbols.definition";
pub const INSTANCE_TYPE: &str = "symbols.instance";
pub const CAPABILITY: &str = "symbols.1";
pub const MAX_SYMBOL_ENTITIES: usize = 4096;
pub const MAX_SYMBOL_INSTANCES: usize = 256;
pub const MAX_SYMBOL_PARAMETERS: usize = 256;

mod materialize;
pub use materialize::{owned_entities, owned_entities_in_session, validate};

mod mechanical_attribution;
pub use mechanical_attribution::{
    ConfiguredHardwarePart, PinnedHardwareBaseline, configured_hardware_parts,
    pinned_hardware_baseline,
};

mod prepare;
pub use prepare::*;

mod project;
pub use project::*;

mod copying;
pub(crate) use copying::{
    capture_copy_source, copy_owned_variant, detached_copy_source, rekey_copied_driver,
};
