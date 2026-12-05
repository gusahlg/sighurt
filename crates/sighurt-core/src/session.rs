//! The session: what is saved of the tabs, their order and their history, as plain data.
//!
//! A [`Session`] is a snapshot the core makes (`BrowserState::session`) and the executable
//! writes, atomically, as the text [`Session::to_text`] gives. Reading one back
//! ([`Session::parse`]) checks it as strictly as anything a page sends, since the file may be
//! damaged, but keeps what it can: a damaged tab is left out and a field it doesn't know is
//! ignored, each with a notice ([`Session::notices`]). Only a file that is not a session at all
//! (not TOML, no version, a tab list that is not a list) or one of another version is refused
//! whole, and the executable keeps that file aside instead of writing over it.
//! The browser never holds more than [`MAX_TABS`] tabs, so what it saves is read back whole.
//! Restoring recreates the tabs with new ids and their segments as records, which reload their
//! saved URLs when shown: document state is lost, and restoration is never claimed to be exact.
//!
//! Must not own: reading or writing files.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::navigation::{MAX_HISTORY_ENTRIES, MAX_SEGMENTS};
use crate::tabs::{MAX_TEXT, MAX_URL};

/// The format version of saved sessions.
pub const VERSION: u32 = 1;

/// The most tabs the browser holds, and so the most a session file holds. Reading a file with
/// more keeps the first ones.
pub const MAX_TABS: usize = 1000;

/// The most unknown field names a notice lists.
const MAX_UNKNOWN_NAMED: usize = 8;

/// The fields of a [`SessionTab`] and of a [`SessionSegment`].
const TAB_FIELDS: [&str; 3] = ["current", "zoom", "segments"];
const SEGMENT_FIELDS: [&str; 4] = ["engine", "entries", "current", "title"];

/// The saved tabs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    /// [`VERSION`].
    pub version: u32,
    /// The index of the active tab.
    pub active: usize,
    /// The tabs, in order.
    #[serde(default)]
    pub tabs: Vec<SessionTab>,
    /// What [`Session::parse`] left out or ignored, for the user. Never saved.
    #[serde(skip)]
    pub notices: Vec<String>,
}

/// One saved tab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionTab {
    /// The index of the segment it showed.
    pub current: usize,
    /// Its page zoom.
    pub zoom: f64,
    /// Its history, oldest first.
    #[serde(default)]
    pub segments: Vec<SessionSegment>,
}

/// One saved stretch of a tab's history.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionSegment {
    /// The engine it was open in; none for an internal page.
    pub engine: Option<String>,
    /// Its URLs, oldest first.
    pub entries: Vec<String>,
    /// The index of the current entry.
    pub current: usize,
    /// The page's title.
    pub title: Option<String>,
}

impl Session {
    /// The session as text, for the executable to write.
    pub fn to_text(&self) -> String {
        let mut out = String::with_capacity(64 + self.tabs.len() * 240);
        let _ = writeln!(out, "version = {}", self.version);
        let _ = writeln!(out, "active = {}", self.active);
        if self.tabs.is_empty() {
            out.push_str("tabs = []\n");
            return out;
        }
        for tab in &self.tabs {
            out.push_str("\n[[tabs]]\n");
            let _ = writeln!(out, "current = {}", tab.current);
            out.push_str("zoom = ");
            write_toml_f64(&mut out, tab.zoom);
            out.push('\n');
            if tab.segments.is_empty() {
                out.push_str("segments = []\n");
                continue;
            }
            for seg in &tab.segments {
                out.push_str("\n[[tabs.segments]]\n");
                if let Some(engine) = &seg.engine {
                    out.push_str("engine = ");
                    write_toml_str(&mut out, engine);
                    out.push('\n');
                }
                out.push_str("entries = [");
                for (i, entry) in seg.entries.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    write_toml_str(&mut out, entry);
                }
                out.push_str("]\n");
                let _ = writeln!(out, "current = {}", seg.current);
                if let Some(title) = &seg.title {
                    out.push_str("title = ");
                    write_toml_str(&mut out, title);
                    out.push('\n');
                }
            }
        }
        out
    }

    /// Reads a session written by [`Session::to_text`], checking everything in it and keeping
    /// what is usable: a damaged tab, and the tabs after the first [`MAX_TABS`], are left out,
    /// and fields it doesn't know are ignored, each with a notice in [`Session::notices`].
    /// `Err` only for text that is not a session of this [`VERSION`].
    pub fn parse(text: &str) -> Result<Self, String> {
        if let Some(session) = parse_fast(text) {
            return Ok(session);
        }
        parse_slow(text)
    }

    /// Checks that nothing in it is out of bounds or inconsistent.
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!("unknown session version {}", self.version));
        }
        if self.tabs.len() > MAX_TABS || (self.active >= self.tabs.len() && self.active > 0) {
            return Err("the tab list is damaged".into());
        }
        self.tabs.iter().try_for_each(SessionTab::check)
    }
}

/// Full TOML fallback parser: handles arbitrary valid TOML syntax, damaged-tab recovery,
/// unknown-field notices, and version error messages.
fn parse_slow(text: &str) -> Result<Session, String> {
    let mut file: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    match file.remove("version").as_ref().map(toml::Value::as_integer) {
        Some(Some(version)) if version == i64::from(VERSION) => {}
        Some(Some(version)) if version > i64::from(VERSION) => {
            return Err(format!(
                "it was written by a newer sig (session version {version})"
            ));
        }
        Some(Some(version)) => return Err(format!("unknown session version {version}")),
        Some(None) | None => return Err("it has no session version".into()),
    }
    let saved = match file.remove("tabs") {
        None => Vec::new(),
        Some(toml::Value::Array(tabs)) => tabs,
        Some(_) => return Err("its tab list is not a list".into()),
    };
    let active = file.remove("active");
    let active = active
        .as_ref()
        .and_then(toml::Value::as_integer)
        .and_then(|active| usize::try_from(active).ok())
        .unwrap_or(0);
    // One more than a notice names, to know there are others.
    let mut unknown: BTreeSet<String> = file.keys().take(MAX_UNKNOWN_NAMED + 1).cloned().collect();
    let mut session = Session {
        version: VERSION,
        active: 0,
        tabs: Vec::new(),
        notices: Vec::new(),
    };
    let (count, mut damaged) = (saved.len(), 0);
    for (i, value) in saved.into_iter().take(MAX_TABS).enumerate() {
        match saved_tab(value, &mut unknown) {
            Some(tab) => {
                // The active tab, or the nearest one before it that is kept.
                if i <= active {
                    session.active = session.tabs.len();
                }
                session.tabs.push(tab);
            }
            None => damaged += 1,
        }
    }
    if damaged > 0 {
        session.notices.push(match damaged {
            1 => "A saved tab was damaged and is left out.".into(),
            n => format!("{n} saved tabs were damaged and are left out."),
        });
    }
    if count > MAX_TABS {
        session.notices.push(format!(
            "Only the first {MAX_TABS} of the {count} saved tabs are restored."
        ));
    }
    if !unknown.is_empty() {
        let named: Vec<String> = unknown
            .iter()
            .take(MAX_UNKNOWN_NAMED)
            .map(|name| format!("{:?}", name.chars().take(40).collect::<String>()))
            .collect();
        let more = match unknown.len() > MAX_UNKNOWN_NAMED {
            true => " and others",
            false => "",
        };
        session.notices.push(format!(
            "The saved tabs have fields this sig doesn't know, ignored: {}{more}.",
            named.join(", ")
        ));
    }
    Ok(session)
}

/// Writes `value` as a TOML basic string (`"..."`).
fn write_toml_str(out: &mut String, value: &str) {
    out.push('"');
    let bytes = value.as_bytes();
    if !bytes
        .iter()
        .any(|&b| b < 0x20 || b == b'"' || b == b'\\' || b == 0x7f)
    {
        out.push_str(value);
        out.push('"');
        return;
    }
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Writes `value` in TOML float syntax (`1.0`, `1.25`, `nan`, `inf`, `-inf`).
fn write_toml_f64(out: &mut String, value: f64) {
    if value.is_nan() {
        out.push_str("nan");
    } else if value.is_infinite() {
        if value.is_sign_negative() {
            out.push_str("-inf");
        } else {
            out.push_str("inf");
        }
    } else {
        let start = out.len();
        let _ = write!(out, "{value}");
        if !out[start..].contains(['.', 'e', 'E']) {
            out.push_str(".0");
        }
    }
}

/// Parses a plain decimal non-negative TOML integer without signs or underscores.
fn parse_uint(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.is_empty() || (bytes.len() > 1 && bytes[0] == b'0') {
        return None;
    }
    if !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let v: i64 = s.parse().ok()?;
    usize::try_from(v).ok()
}

/// Parses a plain finite TOML float (`1.0`, `1.25`, etc.).
fn parse_float(s: &str) -> Option<f64> {
    let bytes = s.as_bytes();
    if bytes.is_empty()
        || !bytes
            .iter()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'))
        || !bytes.iter().any(|b| matches!(b, b'.' | b'e' | b'E'))
    {
        return None;
    }
    // Reject TOML-invalid shapes like `.5` or `5.` or `-.5` so `parse_slow` rejects them properly.
    if bytes[0] == b'.' || *bytes.last()? == b'.' {
        return None;
    }
    // A digit is required on both sides of a `.`, and an integer part of more than one digit
    // does not start with `0`; Rust's parser accepts `1.e5`, `-.5` and `01.5`, TOML does not.
    let unsigned = s.strip_prefix(['-', '+']).unwrap_or(s);
    let int_end = unsigned
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(unsigned.len());
    if int_end == 0 || (int_end > 1 && unsigned.starts_with('0')) {
        return None;
    }
    if let Some(at) = unsigned.find('.') {
        let after = &unsigned.as_bytes()[at + 1..];
        if !after.first().is_some_and(u8::is_ascii_digit) {
            return None;
        }
    }
    let v: f64 = s.parse().ok()?;
    v.is_finite().then_some(v)
}

/// Parses one TOML basic string `"..."` from the start of `input`, returning `(decoded, rest)`.
fn take_toml_str(input: &str) -> Option<(String, &str)> {
    let rest = input.strip_prefix('"')?;
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            return Some((rest[..i].to_owned(), &rest[i + 1..]));
        }
        if b == b'\\' {
            break;
        }
        if b < 0x20 || b == 0x7f {
            return None;
        }
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    // Escaped string slow path.
    let mut out = String::with_capacity(i + 16);
    out.push_str(&rest[..i]);
    let mut chars = rest[i..].char_indices();
    while let Some((offset, ch)) = chars.next() {
        match ch {
            '"' => return Some((out, &rest[i + offset + 1..])),
            '\\' => match chars.next()?.1 {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'b' => out.push('\u{08}'),
                'f' => out.push('\u{0c}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let mut code = 0u32;
                    for _ in 0..4 {
                        code = (code << 4) | chars.next()?.1.to_digit(16)?;
                    }
                    out.push(char::from_u32(code)?);
                }
                'U' => {
                    let mut code = 0u32;
                    for _ in 0..8 {
                        code = (code << 4) | chars.next()?.1.to_digit(16)?;
                    }
                    out.push(char::from_u32(code)?);
                }
                _ => return None,
            },
            c if (c as u32) < 0x20 || c == '\u{7f}' => return None,
            c => out.push(c),
        }
    }
    None
}

fn parse_toml_str(s: &str) -> Option<String> {
    let (decoded, rest) = take_toml_str(s)?;
    rest.is_empty().then_some(decoded)
}

fn parse_toml_str_array(s: &str) -> Option<Vec<String>> {
    let mut rest = s.strip_prefix('[')?.strip_suffix(']')?;
    let mut out = Vec::new();
    rest = rest.trim_matches([' ', '\t']);
    if rest.is_empty() {
        return Some(out);
    }
    loop {
        let (item, after) = take_toml_str(rest)?;
        out.push(item);
        rest = after.trim_start_matches([' ', '\t']);
        if rest.is_empty() {
            return Some(out);
        }
        rest = rest.strip_prefix(',')?.trim_start_matches([' ', '\t']);
        if rest.is_empty() {
            // Trailing comma: let full TOML parser decide.
            return None;
        }
    }
}

/// Single-pass parser for the canonical format emitted by [`Session::to_text`]. Returns `None`
/// on any unexpected syntax, unknown field, wrong version, excess tabs, or damaged tab so
/// [`parse_slow`] handles full TOML recovery and notices identically.
fn parse_fast(text: &str) -> Option<Session> {
    enum Section {
        Top,
        Tab,
        Segment,
    }
    struct TabBuilder {
        current: Option<usize>,
        zoom: Option<f64>,
        segments: Vec<SessionSegment>,
        segments_empty_seen: bool,
    }
    struct SegBuilder {
        engine: Option<String>,
        entries: Option<Vec<String>>,
        current: Option<usize>,
        title: Option<String>,
    }

    let mut section = Section::Top;
    let mut version_seen = false;
    let mut active: Option<usize> = None;
    let mut tabs_empty_seen = false;
    let mut tabs: Vec<SessionTab> = Vec::with_capacity((text.len() / 220).min(MAX_TABS));
    let mut cur_tab: Option<TabBuilder> = None;
    let mut cur_seg: Option<SegBuilder> = None;

    let finish_seg =
        |cur_tab: &mut Option<TabBuilder>, cur_seg: &mut Option<SegBuilder>| -> Option<()> {
            if let Some(seg) = cur_seg.take() {
                let tab = cur_tab.as_mut()?;
                tab.segments.push(SessionSegment {
                    engine: seg.engine,
                    entries: seg.entries?,
                    current: seg.current?,
                    title: seg.title,
                });
            }
            Some(())
        };
    let finish_tab = |tabs: &mut Vec<SessionTab>,
                      cur_tab: &mut Option<TabBuilder>,
                      cur_seg: &mut Option<SegBuilder>|
     -> Option<()> {
        finish_seg(cur_tab, cur_seg)?;
        if let Some(tab) = cur_tab.take() {
            if tabs.len() >= MAX_TABS {
                return None;
            }
            tabs.push(SessionTab {
                current: tab.current?,
                zoom: tab.zoom?,
                segments: tab.segments,
            });
        }
        Some(())
    };

    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        if line == "[[tabs]]" {
            if tabs_empty_seen {
                return None;
            }
            finish_tab(&mut tabs, &mut cur_tab, &mut cur_seg)?;
            cur_tab = Some(TabBuilder {
                current: None,
                zoom: None,
                segments: Vec::new(),
                segments_empty_seen: false,
            });
            section = Section::Tab;
            continue;
        }
        if line == "[[tabs.segments]]" {
            finish_seg(&mut cur_tab, &mut cur_seg)?;
            let tab = cur_tab.as_ref()?;
            if tab.segments_empty_seen {
                return None;
            }
            cur_seg = Some(SegBuilder {
                engine: None,
                entries: None,
                current: None,
                title: None,
            });
            section = Section::Segment;
            continue;
        }
        match section {
            Section::Top => {
                if let Some(val) = line.strip_prefix("version = ") {
                    if version_seen || parse_uint(val)? != VERSION as usize {
                        return None;
                    }
                    version_seen = true;
                } else if let Some(val) = line.strip_prefix("active = ") {
                    if active.is_some() {
                        return None;
                    }
                    active = Some(parse_uint(val)?);
                } else if line == "tabs = []" {
                    if tabs_empty_seen {
                        return None;
                    }
                    tabs_empty_seen = true;
                } else {
                    return None;
                }
            }
            Section::Tab => {
                let tab = cur_tab.as_mut()?;
                if let Some(val) = line.strip_prefix("current = ") {
                    if tab.current.is_some() {
                        return None;
                    }
                    tab.current = Some(parse_uint(val)?);
                } else if let Some(val) = line.strip_prefix("zoom = ") {
                    if tab.zoom.is_some() {
                        return None;
                    }
                    tab.zoom = Some(parse_float(val)?);
                } else if line == "segments = []" {
                    if tab.segments_empty_seen || !tab.segments.is_empty() {
                        return None;
                    }
                    tab.segments_empty_seen = true;
                } else {
                    return None;
                }
            }
            Section::Segment => {
                let seg = cur_seg.as_mut()?;
                if let Some(val) = line.strip_prefix("engine = ") {
                    if seg.engine.is_some() {
                        return None;
                    }
                    seg.engine = Some(parse_toml_str(val)?);
                } else if let Some(val) = line.strip_prefix("entries = ") {
                    if seg.entries.is_some() {
                        return None;
                    }
                    seg.entries = Some(parse_toml_str_array(val)?);
                } else if let Some(val) = line.strip_prefix("current = ") {
                    if seg.current.is_some() {
                        return None;
                    }
                    seg.current = Some(parse_uint(val)?);
                } else {
                    let val = line.strip_prefix("title = ")?;
                    if seg.title.is_some() {
                        return None;
                    }
                    seg.title = Some(parse_toml_str(val)?);
                }
            }
        }
    }
    finish_tab(&mut tabs, &mut cur_tab, &mut cur_seg)?;
    if !version_seen {
        return None;
    }
    let active = if tabs.is_empty() {
        0
    } else {
        active.unwrap_or(0).min(tabs.len() - 1)
    };
    let session = Session {
        version: VERSION,
        active,
        tabs,
        notices: Vec::new(),
    };
    session.check().is_ok().then_some(session)
}

impl SessionTab {
    /// Checks that nothing in it is out of bounds or inconsistent.
    fn check(&self) -> Result<(), String> {
        let current_ok =
            self.current < self.segments.len() || (self.segments.is_empty() && self.current == 0);
        if !current_ok || self.segments.len() > MAX_SEGMENTS || !self.zoom.is_finite() {
            return Err("a tab is damaged".into());
        }
        for segment in &self.segments {
            // A record without entries had a URL too long to keep.
            let current_ok = segment.current < segment.entries.len()
                || (segment.entries.is_empty() && segment.current == 0);
            let valid = current_ok
                && segment.entries.len() <= MAX_HISTORY_ENTRIES
                && segment.entries.iter().all(|url| url.len() <= MAX_URL)
                && segment.title.as_ref().is_none_or(|t| t.len() <= MAX_TEXT)
                && (segment.engine.is_some() || segment.entries.len() == 1);
            if !valid {
                return Err("a tab's history is damaged".into());
            }
        }
        Ok(())
    }
}

/// One saved tab, if it is usable, without the fields it doesn't know (added to `unknown`,
/// one more than a notice names).
fn saved_tab(value: toml::Value, unknown: &mut BTreeSet<String>) -> Option<SessionTab> {
    let toml::Value::Table(mut table) = value else {
        return None;
    };
    let mut strip = |table: &mut toml::Table, known: &[&str]| {
        table.retain(|key, _| {
            let keep = known.contains(&key);
            if !keep && unknown.len() <= MAX_UNKNOWN_NAMED {
                unknown.insert(key.to_owned());
            }
            keep
        });
    };
    strip(&mut table, &TAB_FIELDS);
    if let Some(toml::Value::Array(segments)) = table.get_mut("segments") {
        for segment in segments {
            if let toml::Value::Table(segment) = segment {
                strip(segment, &SEGMENT_FIELDS);
            }
        }
    }
    let tab: SessionTab = toml::Value::Table(table).try_into().ok()?;
    tab.check().is_ok().then_some(tab)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session {
            version: VERSION,
            active: 1,
            tabs: vec![
                SessionTab {
                    current: 1,
                    zoom: 1.25,
                    segments: vec![
                        SessionSegment {
                            engine: None,
                            entries: vec!["sig://home".into()],
                            current: 0,
                            title: None,
                        },
                        SessionSegment {
                            engine: Some("servo".into()),
                            entries: vec!["https://a.test/".into(), "https://a.test/#b".into()],
                            current: 1,
                            title: Some("A \"quoted\" title".into()),
                        },
                    ],
                },
                SessionTab {
                    current: 0,
                    zoom: 1.0,
                    segments: Vec::new(),
                },
            ],
            notices: Vec::new(),
        }
    }

    #[test]
    fn a_session_survives_being_saved() {
        let session = session();
        assert_eq!(Session::parse(&session.to_text()), Ok(session));
    }

    #[test]
    fn a_zoom_that_is_not_a_toml_float_is_refused_as_the_toml_parser_does() {
        let text = session().to_text();
        assert!(text.contains("zoom = 1.25"), "{text}");
        for bad in ["1.e5", "-.5", "01.5"] {
            let damaged = text.replacen("zoom = 1.25", &format!("zoom = {bad}"), 1);
            assert!(Session::parse(&damaged).is_err(), "{bad}");
        }
        for (good, value) in [
            ("1.0", 1.0),
            ("0.5", 0.5),
            ("-1.5", -1.5),
            ("1e3", 1000.0),
            ("1.5e-3", 0.0015),
        ] {
            let ok = text.replacen("zoom = 1.25", &format!("zoom = {good}"), 1);
            assert_eq!(Session::parse(&ok).unwrap().tabs[0].zoom, value, "{good}");
        }
    }

    #[test]
    fn what_is_not_a_session_of_this_version_is_refused_whole() {
        let mut newer = session();
        newer.version = VERSION + 1;
        let error = Session::parse(&newer.to_text()).unwrap_err();
        assert!(error.contains("newer sig"), "{error}");
        let mut older = session();
        older.version = 0;
        assert!(Session::parse(&older.to_text()).is_err());
        assert!(Session::parse("active = 0").is_err());
        assert!(Session::parse("version = 1\ntabs = 3").is_err());
        assert!(Session::parse("not toml [").is_err());
        assert_eq!(Session::parse("version = 1").unwrap().tabs, []);
    }

    #[test]
    fn a_damaged_tab_is_left_out_and_the_rest_kept() {
        let mut bad = session();
        bad.tabs[0].segments[1].current = 2;
        let read = Session::parse(&bad.to_text()).unwrap();
        assert_eq!(read.tabs, session().tabs[1..]);
        assert_eq!(read.active, 0);
        assert_eq!(read.notices, ["A saved tab was damaged and is left out."]);

        let mut bad = session();
        bad.tabs[0].segments[0].entries.push("sig://other".into());
        bad.tabs[1].zoom = f64::NAN;
        let read = Session::parse(&bad.to_text().replace("nan", "\"x\"")).unwrap();
        assert!(read.tabs.is_empty());
        assert_eq!(
            read.notices,
            ["2 saved tabs were damaged and are left out."]
        );

        // A tab without history that names a current segment: going back in it would show
        // a segment it does not have.
        let mut bad = session();
        bad.tabs[1].current = 5;
        assert_eq!(
            Session::parse(&bad.to_text()).unwrap().tabs,
            session().tabs[..1]
        );

        // An active index past the end selects the last tab kept.
        let mut far = session();
        far.active = 7;
        assert_eq!(Session::parse(&far.to_text()).unwrap().active, 1);
    }

    #[test]
    fn unknown_fields_are_ignored_with_a_notice() {
        let text = session().to_text().replace(
            "current = 1\nzoom = 1.25",
            "current = 1\nzoom = 1.25\nsurprise = true",
        );
        let text = format!("later = 2\n{text}");
        let read = Session::parse(&text).unwrap();
        assert_eq!(read.tabs, session().tabs);
        assert_eq!(read.active, 1);
        assert_eq!(
            read.notices,
            ["The saved tabs have fields this sig doesn't know, ignored: \"later\", \"surprise\"."]
        );
    }

    #[test]
    fn at_most_max_tabs_are_read() {
        let mut many = session();
        many.tabs = vec![many.tabs[1].clone(); MAX_TABS + 2];
        many.active = MAX_TABS + 1;
        let read = Session::parse(&many.to_text()).unwrap();
        assert_eq!(read.tabs.len(), MAX_TABS);
        assert_eq!(read.active, MAX_TABS - 1);
        assert_eq!(read.notices.len(), 1, "{:?}", read.notices);
    }

    #[test]
    fn fast_serializer_and_parser_match_toml_fallback() {
        let mut tricky = session();
        tricky.tabs[0].segments[1].title = Some("Quote \" \\ \t \n \u{07} — blåbär".into());
        let text = tricky.to_text();
        assert_eq!(parse_fast(&text), Some(tricky.clone()));
        assert_eq!(parse_slow(&text), Ok(tricky));
    }
}
