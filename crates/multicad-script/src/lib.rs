//! An explicit, bounded generator. Opening a document never runs user code.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const EXAMPLE: &str = include_str!("../api/mounting-plate.ts");
pub const DECLARATIONS: &str = include_str!("../api/toskcad.d.ts");
pub const MAX_SOURCE: usize = 32 * 1024;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    TypeScript,
    JavaScript,
}
impl Language {
    pub fn file(self) -> &'static str {
        match self {
            Self::TypeScript => "generator.ts",
            Self::JavaScript => "generator.js",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    pub language: Language,
    pub source: String,
    pub inputs: BTreeMap<String, f64>,
}
impl Default for Script {
    fn default() -> Self {
        Self {
            language: Language::TypeScript,
            source: EXAMPLE.into(),
            inputs: BTreeMap::new(),
        }
    }
}
mod model;
mod runtime;
pub use model::{Generator, Preview, generators, prepare, prepare_named};
