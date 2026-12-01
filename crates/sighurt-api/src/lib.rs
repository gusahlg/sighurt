//! The neutral contract between Sighurt's browser core, Wayland host, chrome and engines.
//!
//! Every crate of the browser depends on this one, and this one depends on nothing: no GPUI,
//! Wayland, Servo, Wasmtime or graphics-API types, and no `Any` escape hatch. What crosses a
//! boundary is plain data with typed identities:
//!
//! - [`ids`]: opaque identities for windows, tabs, views, navigations, documents, targets,
//!   layouts, requests and seats, from process-wide counters, so a late event can never match a
//!   newer object.
//! - [`geometry`]: window-logical, surface-local and buffer-pixel units, the rational scale and
//!   the metrics snapshot a host issues for each target.
//! - [`input`]: seat-aware pointer, keyboard, text-input and focus events.
//! - [`engine`]: the [`EngineRuntime`](engine::EngineRuntime) trait engines implement, what the
//!   host tells an engine, and the waker engines use to ask for attention.
//! - [`events`]: what an engine reports back.
//! - [`present`]: the shape of a frame painted on the CPU, which every frontend can show, and
//!   the pixels a painter reports it changed.
//! - [`semantic`]: a document's content as structure, and actions on it, for frontends that
//!   show text instead of pixels.
//! - [`hints`]: what one can activate in a view's viewport now, for link hints (`page.hint`).
//! - [`services`]: privileged requests (clipboard, downloads, file pickers, external URLs,
//!   permissions, questions to the user) and their answers.
//! - [`prompt`]: the one question the browser puts to the user: what a page asks, what it is
//!   answered, and what frontends draw.
//! - [`commands`]: the browser commands users bind keys to, such as `tab.new`.
//! - [`settings`]: the values of a keymap's or chrome's own table of the configuration.
//! - [`keymap`]: the data the core's key engine runs ([`Keys`](keymap::Keys): modes,
//!   bindings, key sequences, conditions, actions), its operations, and the keystroke syntax of
//!   the configuration.
//! - [`ui`]: the interface as data: the window's and the terminal's trees of components
//!   ([`Interface`](ui::Interface)), the check every tree must pass, and the operations that
//!   change one.
//!
//! This is an internal contract rebuilt with the workspace, not a stable plugin ABI. The guest
//! SDK for Wasm apps is a separate compatibility promise. See `sighurt-rewrite-plan.md` §5–§7,
//! §11, §12 and §17 for the design this follows.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod commands;
pub mod engine;
pub mod events;
pub mod geometry;
pub mod hints;
pub mod ids;
pub mod input;
pub mod keymap;
pub mod present;
pub mod prompt;
pub mod semantic;
pub mod services;
pub mod settings;
pub mod ui;
