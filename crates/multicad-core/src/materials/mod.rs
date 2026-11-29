//! Manufacturing metadata. Stock is an authored specification, not a geometry or
//! manufacturability assertion. Library IDs, never display names, bind assignments.
mod commands;
mod profile_names;
mod resolve;
mod section_tables;
mod source;
pub use commands::*;
pub use profile_names::*;
pub use resolve::*;
pub use section_tables::*;
pub use source::*;

pub const CAPABILITY: &str = "materials.library.1";
