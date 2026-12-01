//! The default experience: Sighurt's keys, written with nothing but this crate's prelude (a
//! test holds this file to it), as a configuration would write them.
//!
//! - **normal**, the mode a session starts in: while the page has the keyboard, keys are
//!   commands and none reaches the page, whether or not a text field of it has the keyboard
//!   (decision 134). A bound key runs its command (the arrows, PageUp, PageDown, Home, End,
//!   Space, Tab, Enter and their shifted forms send that key to the page); a key no binding has
//!   is taken. Space, Shift+Space and Enter, which would type or submit, are bound only outside
//!   fields, so in a field they are taken too. No text reaches the page: no input method, no
//!   paste. Its indicator is empty.
//! - **insert**: every key and all text reach the page; Escape leaves it. Its indicator is
//!   `INSERT MODE`.
//! - **Escape** switches mode, except while the page shown holds an element fullscreen (a
//!   video): then it leaves that, and the mode stays.
//! - **The line** (the address line and the find field) has the keys that work wherever the
//!   keyboard is: Ctrl+O, Ctrl+R, F11, F1, Alt+1 to Alt+9, and in the terminal Ctrl+L. Every
//!   other key is the line's.
//! - **sig://terminal and sig://config**: Escape is the program's in insert (nvim needs it),
//!   and Ctrl+Escape or F12 leaves insert. Ctrl+Escape works in the window and in terminals
//!   that speak the kitty keyboard protocol; a terminal with legacy key encoding (and tmux by
//!   default) sends it as a plain Escape, so F12, which every terminal sends, is the key there.
//! - **help**, a command of this experience: `sig://help` in a new tab (`?`, F1, `:help`).
//! - Four actions computed from the browser: `y y` copies the page's address, `y t` its title,
//!   `y f` the link under the pointer (in the terminal's text mode, the link its focus is on),
//!   `c o` closes the other tabs. `y s`, and Ctrl+C in the window, copy what is selected in the
//!   page (`page.copy`); Ctrl+V in the window pastes the clipboard into the page (`page.paste`).
//!   Ctrl+S in NORMAL saves the page shown (`page.save`).
//! - **Link hints**: `f` labels what one can click in the visible page and follows the label
//!   typed, `F` opens a labelled link in a new tab, `y l` copies a labelled link's address.
//! - **The interface** is the standard one: tabs at the top, the toolbar, the page and the status
//!   strip in the window; the summary line, the page and the command line in the terminal.
//!
//! Must not own: anything but this experience's data and its four functions, which read only
//! the `Browser` they are given.

use crate::prelude::*;

/// The default experience.
pub fn experience() -> Experience {
    let mut sig = Experience::empty();
    let keys = &mut sig.keys;
    keys.add_mode(Mode::strict("normal"))
        .add_mode(Mode::new("insert").indicator("INSERT MODE"))
        .initial("normal")
        .remove_mode(PLAIN_MODE);

    // The terminal's keys of 0.9.0 for both frontends, the page's own navigation keys, help.
    keys.normal()
        .bind("q", "browser.quit")
        .bind("o", "location.focus")
        // The command line: the line opens holding ":". "/" opens the chrome's find field.
        .bind(":", "location.focus :")
        .bind("/", "page.find")
        .bind("n", "page.find-next")
        .bind("N", "page.find-previous");
    keys.tables(["normal", "line"])
        .bind("ctrl-o", "location.focus");
    keys.normal()
        .bind("t", "tab.new")
        .bind("x", "tab.close")
        .bind("d", "tab.close")
        .bind("u", "tab.reopen")
        .bind("J", "tab.next")
        .bind("K", "tab.previous")
        .bind("H", "page.back")
        .bind("L", "page.forward")
        .bind("r", "page.reload")
        .bind("R", "page.reload hard")
        .bind("s", "page.stop")
        .bind("D", "tab.duplicate")
        .bind("<", "tab.move left")
        .bind(">", "tab.move right")
        .bind("g $", "tab.last")
        .bind("g h", "browser.home")
        .bind("p", "page.open-clipboard")
        .bind("P", "tab.open-clipboard")
        // The tabs as a list to choose from: typing filters it.
        .bind("b", "tab.pick");
    keys.tables(["normal", "line"])
        .bind("ctrl-r", "page.reload")
        .bind("f11", "browser.fullscreen");
    // `help` is this experience's own command (and the built-in file's `[commands]`, with the
    // same meaning): sig://help in a new tab.
    sig.commands.define("help", "tab.new sig://help");
    let keys = &mut sig.keys;
    keys.normal().bind("?", "help");
    keys.tables(["normal", "line"]).bind("f1", "help");
    keys.normal()
        .bind("e", "page.switch-engine")
        .bind("j", "page.send-key down")
        .bind("k", "page.send-key up")
        .bind("ctrl-d", "page.scroll down half")
        .bind("ctrl-u", "page.scroll up half")
        .bind("h", "page.scroll left")
        .bind("l", "page.scroll right")
        .bind("g g", "page.scroll top")
        .bind("G", "page.scroll bottom")
        .bind("+", "page.zoom-in")
        .bind("-", "page.zoom-out")
        .bind("=", "page.zoom-reset")
        // The page's own keys for scrolling, moving between links and following one.
        .bind("down", "page.send-key down")
        .bind("up", "page.send-key up")
        .bind("left", "page.send-key left")
        .bind("right", "page.send-key right")
        .bind("pagedown", "page.send-key pagedown")
        .bind("pageup", "page.send-key pageup")
        .bind("home", "page.send-key home")
        .bind("end", "page.send-key end")
        .bind("tab", "page.send-key tab")
        .bind("shift-tab", "page.send-key shift-tab");
    // Space and Enter would type or submit in a field: there, normal takes them.
    keys.normal()
        .outside_fields()
        .bind("space", "page.send-key space")
        .bind("shift-space", "page.send-key shift-space")
        .bind("enter", "page.send-key enter");
    let mut both = keys.tables(["normal", "line"]);
    for n in 1..=9 {
        both.bind(&format!("alt-{n}"), format!("tab.select {n}"));
    }
    // Copying what is selected in the page: Ctrl+C in the window; in the terminal Ctrl+C quits.
    keys.normal().in_window().bind("ctrl-c", "page.copy");
    keys.normal().bind("y s", "page.copy");
    // Pasting the clipboard where the page's focus is, in NORMAL, where the page gets no key:
    // Ctrl+V in the window; the terminal delivers its own pastes.
    keys.normal().in_window().bind("ctrl-v", "page.paste");
    // Saving the page shown (a download of its address): NORMAL only, so a web application's own
    // Ctrl+S keeps working in INSERT.
    keys.normal().bind("ctrl-s", "page.save");
    // Terminal only: its chrome's commands, and Ctrl+C, a terminal's usual way out.
    keys.normal()
        .in_terminal()
        .bind("ctrl-c", "browser.quit")
        .bind("m", "chrome.toggle-mode");
    keys.tables(["normal", "line"])
        .in_terminal()
        .bind("ctrl-l", "chrome.refresh");
    // The mode switch, unless a page's element is fullscreen: then Escape leaves that.
    keys.normal().bind(
        "escape",
        custom("INSERT mode (or leave a page's fullscreen)", |browser| {
            leave_fullscreen_or("insert", browser)
        }),
    );
    // Defined by this experience against the state API.
    keys.normal()
        .bind("y y", custom("copy the page's address", copy_address))
        .bind("y f", custom("copy the link under the pointer", copy_link))
        .bind("y t", custom("copy the page's title", copy_title))
        .bind("c o", custom("close the other tabs", close_other_tabs));
    // Link hints: label what one can click, type a label (docs/rewrite/hints-2026-11-29.md).
    keys.normal()
        .bind("f", "page.hint")
        .bind("F", "page.hint tab")
        .bind("y l", "page.hint copy")
        .bind("y i", "page.hint image");

    keys.mode("insert").bind(
        "escape",
        custom("NORMAL mode (or leave a page's fullscreen)", |browser| {
            leave_fullscreen_or("normal", browser)
        }),
    );
    // The pages that run a program in a terminal: Escape is the program's.
    for page in ["sig://terminal", "sig://config"] {
        keys.mode("insert")
            .on(page)
            .unbind("escape")
            .bind("ctrl-escape", "input.mode normal")
            .bind("f12", "input.mode normal");
    }

    // The interface: in the window, the tabs at the top, the toolbar with back, forward and
    // reload, the page, the status strip; in the terminal, the summary line, the page and the
    // command line.
    let ui = &mut sig.ui;
    ui.address
        .position(Side::Top)
        .buttons(&[Button::Back, Button::Forward, Button::Reload]);
    ui.tabs.position(Side::Top);
    ui.status.strip();
    ui.terminal.summary.position(Side::Top);
    ui.terminal.line.position(Side::Bottom);
    sig
}

/// `page.exit-fullscreen` while the page shown holds an element fullscreen, so Escape leaves
/// it as on the web; otherwise `input.mode <mode>`.
fn leave_fullscreen_or(mode: &str, browser: &dyn Browser) -> Command {
    match browser.active().is_some_and(|tab| tab.fullscreen) {
        true => Command::PageExitFullscreen,
        false => Command::InputMode(mode.into()),
    }
}

/// `y y`: copy the selected tab's address. Nothing to copy: the key is taken and nothing runs.
pub fn copy_address(browser: &dyn Browser) -> Outcome {
    let url = browser.active().and_then(|tab| tab.url);
    url.map(|url| Command::ClipboardCopy(url.to_owned())).into()
}

/// `y t`: copy the selected tab's title. No title: the key is taken and nothing runs.
pub fn copy_title(browser: &dyn Browser) -> Outcome {
    let title = browser.tab(browser.active_tab()).and_then(|tab| tab.title);
    Outcome::run(
        title
            .map(|title| Command::ClipboardCopy(title.to_owned()))
            .into_iter()
            .collect(),
    )
}

/// `y f`: copy the link the pointer is over in the selected tab (in the terminal's text mode,
/// the link its focus is on). No link: the key is taken and nothing runs.
pub fn copy_link(browser: &dyn Browser) -> Outcome {
    let link = browser.active().and_then(|tab| tab.link);
    link.map(|link| Command::ClipboardCopy(link.to_owned()))
        .into()
}

/// `c o`: close every tab but the selected one, highest number first so the numbers of the ones
/// still to close don't move.
pub fn close_other_tabs(browser: &dyn Browser) -> Outcome {
    close_tabs_where(browser, |index, active| index != active).into()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_defaults_use_only_the_prelude() {
        let source = include_str!("defaults.rs");
        let code = &source[..source.find("#[cfg(test)]").unwrap()];
        let uses: Vec<&str> = code
            .lines()
            .filter(|line| line.trim_start().starts_with("use "))
            .collect();
        assert_eq!(uses, ["use crate::prelude::*;"]);
        for word in ["sighurt_api", "crate::", "super::", "value_mut"] {
            let outside_use = code
                .lines()
                .filter(|line| !line.trim_start().starts_with("use "))
                .any(|line| line.contains(word));
            assert!(!outside_use, "the defaults name {word}");
        }
    }

    #[test]
    fn the_defaults_have_no_problem() {
        // On their own, in both frontends, with no configuration file: help is theirs.
        assert_eq!(super::experience().check(), Vec::<String>::new());
        let (keys, problems) = super::experience().finish();
        assert_eq!(problems, Vec::<String>::new());
        let help = ["help".to_owned()];
        let commands = sighurt_api::commands::CommandSet::ANY.with_custom(&help);
        for frontend in [
            sighurt_api::keymap::Frontend::Gui,
            sighurt_api::keymap::Frontend::Terminal,
        ] {
            let problems = keys.check(&commands, frontend);
            assert_eq!(problems, Vec::<String>::new(), "{frontend:?}");
        }
        assert_eq!(keys.initial, "normal");
        let names: Vec<&str> = keys.modes.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["normal", "insert"]);
    }
}
