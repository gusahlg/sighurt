//! The experience compiled into `sig` when the build names no file of its own
//! (`SIGHURT_EXPERIENCE`): the default experience (`sighurt_config::defaults`), changed as this
//! file says. As it ships it changes nothing; the commented examples below show each kind of
//! change. A file of your own has the same shape: `pub fn experience() -> Experience`.
//!
//! Must not own: anything at run time. It is data and the pure functions it names.

#[allow(unused_imports)]
use sighurt_config::prelude::*;

/// The experience.
pub fn experience() -> Experience {
    #[allow(unused_mut)]
    let mut sig = Experience::default();

    // Change one key, keep the rest: a binding replaces only what it binds.
    //
    //     sig.keys.normal().bind("e", "page.switch-engine").unbind("x");
    //
    // A sequence, and a command written as a value rather than text:
    //
    //     sig.keys.normal()
    //         .bind("g g", "page.send-key home")
    //         .bind("ctrl-g", Command::PageOpen("https://github.com".into()));
    //
    // A key in the normal mode and the address line at once, and one in the terminal only:
    //
    //     sig.keys.tables(["normal", "line"]).bind("ctrl-t", "tab.new");
    //     sig.keys.normal().in_terminal().bind("ctrl-q", "browser.quit");
    //
    // Bindings for some addresses, layered over the mode's (an address chooses shortcuts and
    // grants nothing): here Escape goes to the page in insert, and F12 leaves insert.
    //
    //     sig.keys.mode("insert").on("https://mail.example.com")
    //         .unbind("escape")
    //         .bind("f12", "input.mode normal");
    //
    // A mode of your own, entered with a key and left with Escape; `strict` gives the page no
    // text and takes every key it doesn't bind:
    //
    //     sig.keys.add_mode(Mode::strict("zoom").indicator("ZOOM"));
    //     sig.keys.normal().bind("z", "input.mode zoom");
    //     sig.keys.mode("zoom")
    //         .bind("i", "page.zoom-in")
    //         .bind("o", "page.zoom-out")
    //         .bind("escape", "input.mode normal");
    //
    // Several commands at once, as the configuration file writes them:
    //
    //     sig.keys.normal().bind("D", ["tab.duplicate", "tab.move left"]);
    //
    // An action computed from what the browser shows (it reads only the view it is given and
    // passes page data on only as a command's operand). `None` takes the key and runs nothing:
    //
    //     fn copy_title(browser: &dyn Browser) -> Option<Command> {
    //         Some(Command::ClipboardCopy(browser.active()?.title?.to_owned()))
    //     }
    //     sig.keys.normal().bind("y t", custom("copy the page's title", copy_title));
    //
    // Commands of your own, typed as `:work` or `:gh owner/name`, bound here or in the file's
    // `[keys]`; a computed one gets the rest of the line and what the browser shows then:
    //
    //     sig.commands.define("work", ["tab.new https://example.org", "tab.new https://example.net"]);
    //     sig.commands.define_fn("gh", "a GitHub repository", |repository, _browser| {
    //         vec![Command::PageOpen(format!("https://github.com/{repository}"))]
    //     });
    //     sig.keys.normal().bind("alt-w", "work");
    //
    // A mode that starts by itself on some addresses, and gives way to the one you were in when
    // you leave them (unless you switched mode meanwhile):
    //
    //     sig.keys.add_mode(Mode::new("passthrough").indicator("PASSTHROUGH"));
    //     sig.keys.mode("passthrough")
    //         .auto_on("https://docs.google.com")
    //         .bind("f12", "input.mode normal");
    //
    // A line of your own text, computed from what the browser shows, at the bottom of the
    // window (above the status strip) and of the terminal (above the command line). It is
    // asked again whenever the browser's state changes, never on a timer; a tone is the
    // theme's, never a colour:
    //
    //     let place = label("place, mode and zoom", |b| {
    //         let zoom = b.active().map_or(1.0, |tab| tab.zoom);
    //         vec![
    //             Span::new(format!("[{}/{}] ", b.active_tab() + 1, b.tab_count()), Tone::Dim),
    //             Span::new(b.mode().to_uppercase(), Tone::Accent),
    //             Span::new(format!(" {:.0}%", zoom * 100.0), Tone::Muted),
    //         ]
    //     });
    //     sig.ui.label(Side::Bottom, place.clone());
    //     sig.ui.terminal.label(Side::Bottom, place);
    //
    // and text over the page's corner, shown only while it says something:
    //
    //     sig.ui.overlay_label(Anchor::TopRight, label("the insert mode", |b| match b.mode() {
    //         "insert" => vec![Span::new("INSERT", Tone::Error)],
    //         _ => Vec::new(),
    //     }));
    //
    // A gentler normal mode, which gives the page the keys it doesn't bind:
    //
    //     sig.keys.normal().unmatched(Fallback::Pass);
    //
    // Or start from nothing at all, as `keymap = "bindings"` does: `Experience::empty()`.

    sig
}
