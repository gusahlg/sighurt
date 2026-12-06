# Sighurt's patch of servo-fonts 0.7.0

This directory is the crates.io source of servo-fonts 0.7.0 (Servo 0.7's font matching, the
version in `Cargo.lock`), including the MPL-2.0 notices on its sources, without the fonts of
its own tests (`tests/support`, 14 MB; the three test sources stay, since the manifest names
them, and are not built here). The workspace uses it through `[patch.crates-io]`. One lookup
is added, on Linux and FreeBSD only.

## A family the system has a stand-in for (`platform/freetype/font_list.rs`, `system_font_service.rs`)

`SystemFontService::find_font_templates` looked a family name up among the installed families
by that very name. A Linux system rarely has the fonts pages name: Arial, Helvetica, Times New
Roman, Courier New. Its fontconfig configuration says what stands in for them (Liberation Sans
or Arimo for Arial, TeX Gyre Heros for Helvetica, a desktop's choice for "system-ui"), and
Firefox, Chromium and WebKit take that. Servo found nothing and went on to the next family of
the list, which is harmless while a generic family follows. chatgpt.com's root font has none:

    -apple-system-body, ui-sans-serif, -apple-system, "system-ui", Segoe UI, Helvetica,
    Apple Color Emoji, Arial, "sans-serif", Segoe UI Emoji, Segoe UI Symbol

(`"system-ui"` and `"sans-serif"` in quotes are names, not the generic families, and
`ui-sans-serif` is no generic family of Servo's), so its headings, buttons and the text of its
input were set in Servo's last-resort font, DejaVu Serif (`fallback_font_families`).

`substitute_family_names` asks fontconfig the way Firefox does
(`gfxFcPlatformFontList::FindAndAddFamilies`): the name is substituted together with a
sentinel name after it, and the families the configuration then lists before the first one it
gives the sentinel alone are its stand-ins for this name; the defaults it appends to every
name come after and are not taken. `find_font_templates` looks an uninstalled name up as the
first of those that is installed, and remembers the answer per name (at most 1 024 names). On
the user's machines (6 December 2026): Helvetica is TeX Gyre Heros, Arial Liberation Sans,
Times New Roman Liberation Serif, Courier New Liberation Mono, "system-ui" Noto Sans CJK KR,
"sans-serif" as a name the system's default sans; Segoe UI, Roboto, `-apple-system` and any
name fontconfig has no rule for have no stand-in and are passed over as before.

Only a `font-family` name is looked up this way. A `local()` source of a font face means that
very font and stays exact: it reaches `find_font_templates` without a descriptor.

Regression check: `apps/sighurt-browser/tests/engines.sh OUT style` (`pages/fonts.html`: text
in `Arial, monospace` is not as wide as in `monospace`, and a face whose only source is
`local("Arial")` is; skipped where fontconfig has no stand-in for Arial). On chatgpt.com
itself (louise-pc, 6 December 2026, a private sway): the release build without the change sets
"Where should we begin?", the buttons and the input in DejaVu Serif; the build with it sets
them in the face and the layout WPE WebKit shows.

Changing this crate rebuilds servo-fonts and what of Servo is above it (layout, script, servo).
