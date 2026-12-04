//! Exact native feature evaluation. Native solids stay on the constructing
//! thread; immutable display and reference snapshots may cross to the UI.
#[cfg(test)]
extern crate self as multicad_model;
#[cfg(test)]
#[path = "../../multicad-mcp/tests/support/screw_connection.rs"]
pub(crate) mod test_screw_connection_fixture;

mod screw_connections;
pub use screw_connections::ScrewConnectionCheck;
mod advanced;
mod alignment;
mod assemblies;
pub mod assembly_inspection;
mod cabinetry;
mod compiler;
mod compound_cutouts;
mod connection_receivers;
mod drawings;
mod edge_treatment;
mod eval_cache;
pub mod export;
mod external;
mod external_geometry;
mod external_repair;
mod extrude;
mod face_profile;
mod fdm;
mod fences;
mod fixture_plan;
mod fixture_setup;
pub mod frame_outputs;
mod gear_pairs;
mod gears;
mod mechanical_parts;
pub mod native_intersection_proofs;
mod rust_backend;
mod worker_cache;
pub use gear_pairs::{GearEngagementWitness, GearPairCheck};
mod equipment_plans;
pub mod imports;
pub mod inspection;
mod levels;
mod occurrences;
mod pair_cycle_proofs;
pub use pair_cycle_proofs::{
    PairCycleProofStats, PairCycleProofStore, current_pair_cycle_proofs, with_pair_cycle_proofs,
};
mod plant_overlays;
mod plant_plans;
mod profile_connections;
pub mod project_references;
mod reshape;
mod runtime;
mod scale;
pub mod schedules;
mod sheet_forming;
mod sheet_hardware;
pub mod sheet_metal;
mod sheet_unfold;
mod sketch_support;
mod split;
mod stock_display;
pub use stock_display::stock_frame;
mod surface_structure;
mod symbol_plans;
mod symbols;
mod targets;
mod threads;
pub use threads::{rust_thread_family_supported, rust_thread_mode_supported};
mod transfer;
mod transform;
mod walls;
mod weld_schedule;
mod weldment;
pub use assemblies::LeafOccurrenceSnapshot;
pub use cabinetry::{CutRecord, MachiningRecord, PANEL_EDGE_ROLES, StackEvaluation, StackLayer};
pub use compiler::*;
pub use drawings::*;
pub use eval_cache::{
    CompileStats, DEFAULT_MAX_ENTRIES, DEFAULT_RETAINED_BYTES, EvaluationCache, cacheable_type,
};
pub use external::*;
pub use external_repair::*;
pub use fdm::{AidContact, AidInspection, TabContact};
pub use fixture_plan::{PLAN_HOLE_CIRCLES, PlanPlacement, fixture_plan_annotations};
pub use fixture_setup::{FixtureReport, TableWeld};
pub use levels::EnvelopeEvaluation;
pub use multicad_core::model::{
    MAX_PLAN_ANNOTATIONS, fixture_plan_annotation_id, is_fixture_plan_annotation,
};
pub use occurrences::{MAX_MODEL_OCCURRENCES, OccurrenceSnapshot};
pub use runtime::*;
pub use sheet_hardware::HardwareRecord;
pub use sheet_metal::{BendRecord, ConversionAnalysis, SheetLayout, SheetRecord};
pub use sheet_unfold::{
    BendLine, DevelopedChart, DevelopedLeg, DevelopedPattern, Diagnostic, DiagnosticScope,
    DrillPoint,
};
pub use targets::*;
pub use weld_schedule::{CutGroup, WeldRecord, group_cuts, weld_plan_annotations};
pub use weldment::{EndRecord, LongPoint, MemberRecord, PlateRecord};
pub use worker_cache::with_evaluation_cache;
