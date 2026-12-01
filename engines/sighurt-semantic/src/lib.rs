//! The DOM extraction script and the parser that turns its JSON into a
//! [`SemanticSnapshot`](sighurt_api::semantic::SemanticSnapshot).
//!
//! Servo and WPE share this crate. An adapter evaluates [`EXTRACT`] in the page (WPE in an
//! isolated world, Servo in the main world), passes the string to [`parse`] with the document
//! generation it is extracting, and evaluates [`action_script`] for a
//! [`SemanticAction`](sighurt_api::semantic::SemanticAction). Both scripts must run in the same
//! world: that is where the node-id map lives. The script does not say which document it ran
//! in. [`parse`] stamps the generation the adapter passes. [`state_key_literal`] is that slot's
//! name, for an adapter script that has to share it. [`paste::script`] gives a page the files
//! of a paste. [`HINTS`] lists what a user can activate and see (link hints) in the same world
//! and with the same node ids; [`parse_hints`] turns its JSON into
//! [`HintTargets`](sighurt_api::hints::HintTargets) for a view, and [`action_refusal`] names why
//! an action script refused.
//!
//! Owns: the extraction script, the hint script, the action scripts, the paste script and the
//! bounded JSON parsers.
//! Must not own: calling an engine, laying text out into cells, or browser policy.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod action;
mod extract;
mod hints;
mod parse;
pub mod paste;
mod world;

pub use action::{action_refusal, action_script};
pub use extract::{extract_script, EXTRACT, TIME_BUDGET_MS};
pub use hints::{hints_script, max_hints_input_bytes, parse_hints, HINTS};
pub use parse::{max_input_bytes, parse, ParseError, NODE_JSON_OVERHEAD};
pub use world::state_key_literal;
