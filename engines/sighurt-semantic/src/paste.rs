//! The script that gives a page the files of a paste (`Pasted::Files`), for the Servo and WPE
//! WebKit adapters: neither engine's own paste can carry a `File`, a script can.
//!
//! The script first checks that it runs in the document the paste was for ([`Expect`]), and
//! returns [`Outcome::Gone`] before touching the bytes if not: the page may navigate between the
//! browser's answer and the script, and only this check is in the same realm as the bytes. Then
//! it decodes each file's base64 with `atob`, makes a `File` per file in a new `DataTransfer`,
//! and dispatches a `paste` `ClipboardEvent` (bubbling, cancelable, composed) holding it at the
//! document's active element, through open shadow roots, or `document.body`. It returns
//! [`Outcome::Claimed`] when the page cancelled the event, [`Outcome::Unclaimed`] otherwise. The
//! event is a script's: `isTrusted` is false. [`outcome`] turns the script's result into what the
//! adapter reports (`EngineEvent::PasteOutcome`); a script that has not answered within
//! [`SCRIPT_WAIT`] is reported as failed.
//!
//! The expected document is taken when the paste key starts the paste: the origin the request
//! carried, or, for an opaque origin, the URL (compared with `location.href`, since WebKit and
//! Servo do not write an opaque origin alike).
//!
//! Owns: the script and its result's words. Must not own: running it, or deciding what a paste
//! carries.

use std::time::Duration;

use sighurt_api::events::PasteOutcome;
use sighurt_api::services::PastedFile;

use crate::world::js_string_literal;

/// How long an adapter waits for the script's answer before it reports the paste failed and
/// lets the view paste again.
pub const SCRIPT_WAIT: Duration = Duration::from_secs(10);

/// The document a paste's script must find itself in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expect {
    /// A document of this origin, as `location.origin` writes it (`https://a.test`).
    Origin(String),
    /// A document whose origin is opaque, at this URL (`location.href`).
    Url(String),
}

impl Expect {
    /// The document of `origin` (a tuple origin, serialized), or, when it has none, of `url`.
    pub fn of(origin: Option<String>, url: Option<&str>) -> Option<Self> {
        origin
            .map(Self::Origin)
            .or_else(|| url.map(|url| Self::Url(url.to_owned())))
    }
}

/// What the script's `result` says became of the files: its word, or [`PasteOutcome::Failed`]
/// for an error or another value.
pub fn outcome(result: &Result<String, String>) -> PasteOutcome {
    match result.as_deref().ok().and_then(Outcome::parse) {
        Some(Outcome::Claimed) => PasteOutcome::Claimed,
        Some(Outcome::Unclaimed) => PasteOutcome::Unclaimed,
        Some(Outcome::Gone) => PasteOutcome::Gone,
        None => PasteOutcome::Failed,
    }
}

/// What the script saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It ran in another document, and gave it nothing.
    Gone,
    /// The page cancelled the paste event.
    Claimed,
    /// The page did not cancel it (it may still have used the files).
    Unclaimed,
}

impl Outcome {
    /// The word the script returns.
    pub fn word(self) -> &'static str {
        match self {
            Self::Gone => "gone",
            Self::Claimed => "claimed",
            Self::Unclaimed => "unclaimed",
        }
    }

    /// The outcome the script's result names, if it is one.
    pub fn parse(result: &str) -> Option<Self> {
        [Self::Gone, Self::Claimed, Self::Unclaimed]
            .into_iter()
            .find(|outcome| outcome.word() == result)
    }
}

/// The script that pastes `files` into the page, if it runs in the `expect`ed document. Its size
/// is about four thirds of the files' bytes.
pub fn script(expect: &Expect, files: &[PastedFile]) -> String {
    let bytes: usize = files.iter().map(|f| f.data.len()).sum();
    let mut script = String::with_capacity(bytes / 3 * 4 + 1024);
    script.push_str("(function () {\n");
    match expect {
        Expect::Origin(origin) => {
            script.push_str("if (location.origin !== ");
            script.push_str(&js_string_literal(origin));
        }
        Expect::Url(url) => {
            script.push_str("if (location.href !== ");
            script.push_str(&js_string_literal(url));
        }
    }
    script.push_str(") return \"gone\";\nvar files = [\n");
    for file in files {
        script.push('[');
        script.push_str(&js_string_literal(&file.name));
        script.push(',');
        script.push_str(&js_string_literal(&file.mime_type));
        // Base64 is quote-free ASCII: it needs no escaping.
        script.push_str(",\"");
        encode_base64(&file.data, &mut script);
        script.push_str("\"],\n");
    }
    script.push_str(
        "];\n\
         var transfer = new DataTransfer();\n\
         for (var i = 0; i < files.length; i++) {\n\
         \x20 var binary = atob(files[i][2]);\n\
         \x20 var bytes = new Uint8Array(binary.length);\n\
         \x20 for (var j = 0; j < binary.length; j++) bytes[j] = binary.charCodeAt(j);\n\
         \x20 files[i][2] = null;\n\
         \x20 transfer.items.add(new File([bytes], files[i][0], { type: files[i][1] }));\n\
         }\n\
         var target = document.activeElement;\n\
         while (target && target.shadowRoot && target.shadowRoot.activeElement) {\n\
         \x20 target = target.shadowRoot.activeElement;\n\
         }\n\
         if (!target || target === document.documentElement) target = document.body || document.documentElement;\n\
         var event = new ClipboardEvent(\"paste\", { clipboardData: transfer, bubbles: true, cancelable: true, composed: true });\n\
         return target.dispatchEvent(event) ? \"unclaimed\" : \"claimed\";\n\
         })()",
    );
    script
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Appends `data` to `out` as standard base64 (RFC 4648 section 4), with `=` padding.
fn encode_base64(data: &[u8], out: &mut String) {
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base64(data: &[u8]) -> String {
        let mut out = String::new();
        encode_base64(data, &mut out);
        out
    }

    #[test]
    fn base64_is_rfc_4648() {
        let cases: [(&[u8], &str); 7] = [
            (b"", ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
        ];
        for (input, wanted) in cases {
            assert_eq!(base64(input), wanted, "{input:?}");
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xbf]), "+/+/");
        let all: Vec<u8> = (0..=255).collect();
        let out = base64(&all);
        assert_eq!(out.len(), 344);
        assert!(out.starts_with("AAECAwQFBgcICQoLDA0ODxAR") && out.ends_with("/P3+/w=="));
        for n in 0..100usize {
            assert_eq!(base64(&vec![0xa5; n]).len(), n.div_ceil(3) * 4);
        }
    }

    fn file(name: &str, data: &[u8]) -> PastedFile {
        PastedFile {
            name: name.into(),
            mime_type: "image/png".into(),
            data: data.to_vec(),
        }
    }

    #[test]
    fn the_origin_is_checked_before_the_bytes() {
        let source = super::script(
            &Expect::Origin("https://a.test".into()),
            &[file("a.png", b"foo")],
        );
        let check = source
            .find("location.origin !== \"https://a.test\") return \"gone\"")
            .unwrap();
        let bytes = source.find("Zm9v").unwrap();
        assert!(check < bytes);
        assert!(
            source.contains("[\"a.png\",\"image/png\",\"Zm9v\"]"),
            "{source}"
        );
        assert!(source.trim_end().ends_with("})()"));
        // An opaque origin: the URL is the document.
        let source = super::script(&Expect::Url("data:text/html,x".into()), &[]);
        assert!(source.contains("if (location.href !== \"data:text/html,x\") return \"gone\""));
    }

    #[test]
    fn names_and_origins_cannot_break_out_of_their_strings() {
        let hostile = "\"); alert(1); (\"\u{2028}</script>\\";
        let source = super::script(&Expect::Origin(hostile.into()), &[file(hostile, b"x")]);
        // Every quote of it is escaped.
        assert_eq!(
            source.matches("\"); alert(1)").count(),
            source.matches("\\\"); alert(1)").count(),
            "{source}"
        );
        assert!(
            source.contains("\\\"); alert(1); (\\\"\\u2028</script>\\\\"),
            "{source}"
        );
        assert!(!source.contains('\u{2028}'));
    }

    #[test]
    fn the_results_are_outcomes() {
        assert_eq!(outcome(&Ok("claimed".into())), PasteOutcome::Claimed);
        assert_eq!(outcome(&Ok("unclaimed".into())), PasteOutcome::Unclaimed);
        assert_eq!(outcome(&Ok("gone".into())), PasteOutcome::Gone);
        assert_eq!(outcome(&Ok("true".into())), PasteOutcome::Failed);
        assert_eq!(outcome(&Err("TypeError".into())), PasteOutcome::Failed);
        assert_eq!(
            Expect::of(Some("https://a.test".into()), Some("https://a.test/x")),
            Some(Expect::Origin("https://a.test".into()))
        );
        assert_eq!(
            Expect::of(None, Some("data:text/html,x")),
            Some(Expect::Url("data:text/html,x".into()))
        );
        assert_eq!(Expect::of(None, None), None);
    }

    #[test]
    fn the_results_are_three_words() {
        for outcome in [Outcome::Gone, Outcome::Claimed, Outcome::Unclaimed] {
            assert_eq!(Outcome::parse(outcome.word()), Some(outcome));
            let source = super::script(&Expect::Origin("https://a.test".into()), &[]);
            assert!(source.contains(&format!("\"{}\"", outcome.word())));
        }
        assert_eq!(Outcome::parse("true"), None);
    }
}
