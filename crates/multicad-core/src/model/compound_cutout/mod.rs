//! One editable cutter source and generated receiver-history cuts.
mod outline;
mod prepare;
mod records;
mod resolve;
pub(super) use outline::resolve_closed_outline;
pub use outline::resolve_compound_cutout_outline;
pub use prepare::*;
pub use records::*;
pub use resolve::*;
