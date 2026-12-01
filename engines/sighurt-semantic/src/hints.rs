//! The link-hint script and the parser of its JSON.
//!
//! Owns: the JavaScript that lists what the user can activate and see now (with the bounds and
//! this process's slot name filled in), and turning its JSON into a
//! [`HintTargets`](sighurt_api::hints::HintTargets) in the view's logical pixels. Must not own:
//! calling an engine, labels and matching (the core), or what following a target does (the
//! action scripts, which find the same nodes by the same ids).
//!
//! The script runs in the world [`EXTRACT`](crate::EXTRACT) runs in and shares its node-id slot.
//! [`parse_hints`] refuses input over [`max_hints_input_bytes`] before parsing it, scales the
//! script's CSS pixels to the view, and drops what is not a well-formed target; the result
//! passes [`HintTargets::check`].

use std::collections::HashSet;
use std::sync::LazyLock;

use sighurt_api::geometry::{LogicalSize, SurfaceRect};
use sighurt_api::hints::{HintKind, HintTarget, HintTargets, MAX_HINT_PICTURES, MAX_HINT_TARGETS};
use sighurt_api::semantic::{NodeId, MAX_NODES, MAX_STRING_BYTES};

use crate::extract::TIME_BUDGET_MS;
use crate::parse::ParseError;
use crate::world::state_key_literal;

/// The hint script with the default time budget ([`TIME_BUDGET_MS`]). Its value is a JSON
/// string. Dereference it (`HINTS.as_str()`); it is built on first use, like
/// [`EXTRACT`](crate::EXTRACT), so the bounds cannot drift from [`sighurt_api`].
pub static HINTS: LazyLock<String> = LazyLock::new(|| build(TIME_BUDGET_MS));

/// The hint script with a time budget of `budget_ms` instead of [`TIME_BUDGET_MS`].
pub fn hints_script(budget_ms: u64) -> String {
    build(budget_ms)
}

fn build(budget_ms: u64) -> String {
    let mut src = include_str!("hints.js").to_string();
    let pairs = [
        ("__SIGHURT_MAX_NODES__", MAX_NODES.to_string()),
        ("__SIGHURT_MAX_STRING_BYTES__", MAX_STRING_BYTES.to_string()),
        ("__SIGHURT_MAX_HINT_TARGETS__", MAX_HINT_TARGETS.to_string()),
        (
            "__SIGHURT_MAX_HINT_PICTURES__",
            MAX_HINT_PICTURES.to_string(),
        ),
        ("__SIGHURT_TIME_BUDGET_MS__", budget_ms.to_string()),
        ("__SIGHURT_STATE_KEY__", state_key_literal()),
    ];
    for (token, value) in pairs {
        assert!(src.contains(token), "hint script is missing {token}");
        src = src.replacen(token, &value, 1);
    }
    src
}

/// The most bytes of JSON [`parse_hints`] will read: every target's address at twice its bound
/// (JSON escaping can double a string) plus 256 bytes of structure, for [`MAX_HINT_TARGETS`]
/// targets, and 256 for the frame. About 16 MiB, so a page that makes the script say more is
/// refused before a byte is parsed.
pub const fn max_hints_input_bytes() -> usize {
    MAX_HINT_TARGETS * (2 * MAX_STRING_BYTES + 256) + 256
}

/// The largest id the script may name: ids are JavaScript numbers, exact up to 2^53.
const MAX_ID: u64 = 1 << 53;

fn type_err(path: &str, expected: &'static str) -> ParseError {
    ParseError::Type {
        path: path.to_owned(),
        expected,
    }
}

/// Turns the hint script's JSON into targets in the view's logical pixels.
///
/// The script's rectangles are CSS pixels of the top-level viewport it reports; each is scaled
/// by `view / viewport` (so page zoom and the display scale need not be known), rounded outward
/// to whole logical pixels and cut to `0..view.width` by `0..view.height`. A target with
/// nothing left, a repeated id (the first stays; a picture and another kind of target of one
/// node are both kept), a picture without an address, an unknown kind, a bad id or a bad rectangle
/// is dropped; an `href` that is not a string or is over [`MAX_STRING_BYTES`] leaves the
/// target without one. It stops at [`MAX_HINT_TARGETS`] and says `truncated`. A viewport that
/// is not positive and finite, input over [`max_hints_input_bytes`], or JSON of the wrong shape
/// is an error.
pub fn parse_hints(json: &str, view: LogicalSize) -> Result<HintTargets, ParseError> {
    let limit = max_hints_input_bytes();
    if json.len() > limit {
        return Err(ParseError::TooLarge {
            len: json.len(),
            limit,
        });
    }
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| ParseError::Syntax(e.to_string()))?;
    let root = value
        .as_object()
        .ok_or_else(|| type_err("$", "an object"))?;
    let viewport = root
        .get("viewport")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 2)
        .ok_or_else(|| type_err("viewport", "two numbers"))?;
    let (vw, vh) = match (viewport[0].as_f64(), viewport[1].as_f64()) {
        (Some(w), Some(h)) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => (w, h),
        _ => return Err(type_err("viewport", "two positive numbers")),
    };
    let mut truncated = match root.get("truncated") {
        None => false,
        Some(v) => v
            .as_bool()
            .ok_or_else(|| type_err("truncated", "a boolean"))?,
    };
    let list = root
        .get("targets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| type_err("targets", "an array"))?;
    let sx = f64::from(view.width) / vw;
    let sy = f64::from(view.height) / vh;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in list {
        let Some(target) = one_target(item, sx, sy, view) else {
            continue;
        };
        if out.len() >= MAX_HINT_TARGETS {
            truncated = true;
            break;
        }
        // A node may be a picture and something else; the actions take each kind apart.
        if seen.insert((target.node, target.kind == HintKind::Image)) {
            out.push(target);
        }
    }
    let answer = HintTargets {
        targets: out,
        truncated,
    };
    answer
        .check()
        .map_err(|e| ParseError::Syntax(e.to_string()))?;
    Ok(answer)
}

fn one_target(item: &serde_json::Value, sx: f64, sy: f64, view: LogicalSize) -> Option<HintTarget> {
    let obj = item.as_object()?;
    let id = obj.get("id")?.as_u64().filter(|id| *id <= MAX_ID)?;
    let kind = match obj.get("kind")?.as_str()? {
        "link" => HintKind::Link,
        "button" => HintKind::Button,
        "field" => HintKind::Field,
        "other" => HintKind::Other,
        "image" => HintKind::Image,
        _ => return None,
    };
    let rect = obj.get("rect")?.as_array().filter(|a| a.len() == 4)?;
    let mut n = [0.0f64; 4];
    for (slot, v) in n.iter_mut().zip(rect) {
        *slot = v.as_f64().filter(|f| f.is_finite())?;
    }
    let [x, y, w, h] = n;
    let (vw, vh) = (f64::from(view.width), f64::from(view.height));
    let x0 = (x * sx).floor().clamp(0.0, vw);
    let x1 = ((x + w) * sx).ceil().clamp(0.0, vw);
    let y0 = (y * sy).floor().clamp(0.0, vh);
    let y1 = ((y + h) * sy).ceil().clamp(0.0, vh);
    if !(x1 > x0 && y1 > y0) {
        return None;
    }
    let href = obj
        .get("href")
        .and_then(|v| v.as_str())
        .filter(|s| s.len() <= MAX_STRING_BYTES)
        .map(str::to_owned);
    // A picture is its address.
    if kind == HintKind::Image && href.is_none() {
        return None;
    }
    Some(HintTarget {
        node: NodeId(id),
        rect: SurfaceRect {
            x: x0 as i32,
            y: y0 as i32,
            width: (x1 - x0) as u32,
            height: (y1 - y0) as u32,
        },
        kind,
        href,
    })
}
