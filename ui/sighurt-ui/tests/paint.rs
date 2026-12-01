//! The standard chrome's drawing, rendered by the CPU backend: golden images of chrome states at
//! 100 %, 125 %, 150 % and 200 %, and the buffer rules (whole repaints, strides with padding,
//! sizes, an unchanged scene).
//!
//! Golden images are in tests/golden/. They use the bundled test font, so they don't depend on
//! the machine's fonts. After an intended change of the look, regenerate them with
//! `SIGHURT_BLESS=1 cargo test -p sighurt-ui --test paint` and look at every changed image.

mod common;

use std::path::PathBuf;

use common::*;
use sighurt_api::geometry::{SurfacePoint, WindowPoint, WindowRect};
use sighurt_api::input::{
    ButtonState, FocusEvent, Key, KeyCode, KeyEvent, KeyboardFocus, Modifiers, PointerButton,
    PointerEvent, Preedit, TextInputEvent,
};
use sighurt_api::keymap::Frontend;
use sighurt_api::ui::{Anchor, Component, Density, Kind, Label, Node, Show, Side, Span, Tone};
use sighurt_render::{Backend, RenderError, RenderOutcome};
use sighurt_ui::accessibility::NodeId;
use sighurt_ui::chrome::{CHROME, PAGE, STATUS, TABS};
use sighurt_ui::extension::{ChromeAction, Completion};
use sighurt_ui::hit_test::Target;
use sighurt_ui::layout::{Status, Tabs};
use sighurt_ui::{Arrangement, Colors, FindSnapshot, LayoutOptions, Model, TabContent};
use tiny_skia::{IntSize, Pixmap};

fn key(key: Key, text: Option<&str>) -> KeyEvent {
    KeyEvent {
        code: KeyCode(30),
        key,
        state: ButtonState::Pressed,
        repeat: false,
        modifiers: Modifiers::default(),
        consumed: Modifiers::default(),
        text: text.map(Into::into),
    }
}

fn type_text(chrome: &mut Model, text: &str) {
    for c in text.chars() {
        let c = c.to_string();
        chrome.key(&key(Key::Character(c.clone()), Some(&c)));
    }
}

fn hover(chrome: &mut Model, rect: WindowRect) {
    let surface = chrome.layout().chrome;
    let at = WindowPoint {
        x: f64::from(rect.x) + f64::from(rect.width) / 2.0,
        y: f64::from(rect.y) + f64::from(rect.height) / 2.0,
    };
    chrome.pointer(
        surface,
        &PointerEvent::Motion {
            position: SurfacePoint { x: at.x, y: at.y },
            modifiers: Modifiers::default(),
        },
    );
}

fn focused(width: u32) -> Model {
    let mut chrome = chrome(width, 600, three_tabs());
    chrome.window_focus(FocusEvent::Activated);
    chrome.set_focus(KeyboardFocus::Chrome);
    chrome
}

/// Three tabs, the second loading, a hovered reload button and a disabled back button.
#[test]
fn golden_tabs() {
    let mut chrome = chrome(900, 600, three_tabs());
    let reload = chrome.layout().reload;
    hover(&mut chrome, reload);
    golden("tabs-100", &paint(&mut chrome, CHROME, 120));
    golden("tabs-200", &paint(&mut chrome, CHROME, 240));
}

/// The address line focused with everything selected, as after location.focus.
#[test]
fn golden_selected_address() {
    let mut chrome = focused(700);
    golden("selected-125", &paint(&mut chrome, CHROME, 150));
}

/// Typing an address the visited pages complete: the rest of it after the caret, muted.
#[test]
fn golden_completion() {
    let mut chrome = focused(700);
    let mut asked = None;
    for c in "exa".chars() {
        let c = c.to_string();
        for action in chrome.key(&key(Key::Character(c.clone()), Some(&c))) {
            if let ChromeAction::Complete { request, .. } = action {
                asked = Some(request);
            }
        }
    }
    let url = "https://www.example.com/page".to_owned();
    let matches = [Completion::new(url, "Example".into())];
    chrome.completions(asked.expect("typing asks"), &matches);
    golden("completion-150", &paint(&mut chrome, CHROME, 180));
}

/// Typing: Swedish letters, the caret after them, then an input method's preedit.
#[test]
fn golden_typing() {
    let mut chrome = focused(700);
    type_text(&mut chrome, "räksmörgås och blåbär");
    golden("typing-150", &paint(&mut chrome, CHROME, 180));
    chrome.text_input(&TextInputEvent {
        preedit: Some(Preedit {
            text: "ö".into(),
            cursor: Some(2..2),
        }),
        ..TextInputEvent::default()
    });
    golden("preedit-150", &paint(&mut chrome, CHROME, 180));
}

/// A long address scrolled so its caret stays visible, in a narrow window.
#[test]
fn golden_scrolled_address() {
    let mut chrome = focused(420);
    type_text(
        &mut chrome,
        "https://exempel.se/en/mycket/lång/adress?med=många&delar=ö",
    );
    golden("scrolled-125", &paint(&mut chrome, CHROME, 150));
}

/// The status strip: a hovered link, and a failed command.
#[test]
fn golden_status() {
    let mut chrome = chrome(700, 300, three_tabs());
    golden("status-150", &paint(&mut chrome, STATUS, 180));
    let mut chrome = focused(700);
    type_text(&mut chrome, ":tab.explode");
    chrome.key(&key(Key::Named("Enter".into()), None));
    assert!(chrome.state().command_error.is_some());
    golden("status-error-100", &paint(&mut chrome, STATUS, 120));
    golden("command-error-100", &paint(&mut chrome, CHROME, 120));
}

/// The find field: the `/` prompt, the search's text and what it found; once the field is
/// closed, what it found before the engine button; and an engine that can't find.
#[test]
fn golden_find() {
    let mut snapshot = labelled(three_tabs(), &["servo", "wasm", ""]);
    let mut find = FindSnapshot {
        text: "blåbär".into(),
        found: Some(true),
        current: Some(3),
        total: Some(12),
        supported: true,
    };
    snapshot.find = Some(find.clone());
    let mut chrome = chrome(700, 600, snapshot.clone());
    chrome.window_focus(FocusEvent::Activated);
    chrome.set_focus(KeyboardFocus::Chrome);
    chrome.find_field("blå");
    type_text(&mut chrome, "blåbär");
    golden("find-125", &paint(&mut chrome, CHROME, 150));
    chrome.key(&key(Key::Named("Enter".into()), None));
    golden("find-closed-100", &paint(&mut chrome, CHROME, 120));
    find.supported = false;
    snapshot.find = Some(find);
    chrome.set_snapshot(snapshot);
    golden("find-unsupported-100", &paint(&mut chrome, CHROME, 120));
}

/// sig://home (with room for the pages and keys, and for every section, a link under the
/// pointer) and an error page, which the chrome draws in the page area.
#[test]
fn golden_pages() {
    let mut chrome = chrome(800, 600, showing("sig://home", TabContent::Internal));
    golden("home-100", &paint(&mut chrome, PAGE, 120));
    let mut chrome = common::chrome(800, 900, showing("sig://home", TabContent::Internal));
    let page = chrome.layout().page;
    let tree = chrome.accessibility();
    let link = tree
        .node(NodeId::Page)
        .unwrap()
        .children
        .iter()
        .map(|id| tree.node(*id).unwrap())
        .find(|node| node.name == "Configuration")
        .unwrap()
        .bounds;
    let position = SurfacePoint {
        x: f64::from(link.x - page.x) + 4.0,
        y: f64::from(link.y - page.y) + 4.0,
    };
    let modifiers = Modifiers::default();
    chrome.pointer(
        page,
        &PointerEvent::Motion {
            position,
            modifiers,
        },
    );
    golden("home-tall-100", &paint(&mut chrome, PAGE, 120));
    let message = "The server at unknown.example could not be found.".to_owned();
    let error = showing("https://unknown.example/", TabContent::Error(message));
    let mut chrome = common::chrome(640, 480, error);
    golden("error-125", &paint(&mut chrome, PAGE, 150));
}

/// `[chrome.standard]`: a compact strip and toolbar with a hovered close button and a keymap's
/// indicator in the address field, no buttons
/// with the line focused, the status overlay, and the tab list on the left with a loading and
/// a hovered tab.
#[test]
fn golden_options() {
    let default = LayoutOptions::default();
    let colors = Colors::default();
    let compact = LayoutOptions {
        compact: true,
        ..default
    };
    let mut snapshot = three_tabs();
    snapshot.keymap = Some("NORMAL g".into());
    let mut chrome = arranged(900, 600, snapshot, colors, compact);
    let close = chrome.layout().tabs[1].close.unwrap();
    hover(&mut chrome, close);
    golden("compact-100", &paint(&mut chrome, CHROME, 120));

    let bare = LayoutOptions {
        buttons: false,
        ..default
    };
    let mut chrome = arranged(700, 600, three_tabs(), colors, bare);
    chrome.window_focus(FocusEvent::Activated);
    chrome.set_focus(KeyboardFocus::Chrome);
    type_text(&mut chrome, "blåbär");
    golden("no-buttons-125", &paint(&mut chrome, CHROME, 150));

    let overlay = LayoutOptions {
        status: Status::Overlay,
        ..default
    };
    let mut chrome = arranged(700, 400, three_tabs(), colors, overlay);
    golden("overlay-150", &paint(&mut chrome, STATUS, 180));

    let left = LayoutOptions {
        tabs: Tabs::Left,
        ..default
    };
    let mut chrome = arranged(700, 400, three_tabs(), colors, left);
    let tabs = chrome.layout().tab_list;
    let second = chrome.layout().tabs[1].rect;
    let at = WindowPoint {
        x: f64::from(second.x) + 20.0,
        y: f64::from(second.y) + 10.0,
    };
    chrome.pointer(
        tabs,
        &PointerEvent::Motion {
            position: SurfacePoint {
                x: at.x - f64::from(tabs.x),
                y: at.y - f64::from(tabs.y),
            },
            modifiers: Modifiers::default(),
        },
    );
    golden("tabs-left-125", &paint(&mut chrome, TABS, 150));
}

/// A tree for the window: the standard one with `change` made, at 14 px.
fn tree(change: impl FnOnce(&mut Node)) -> Arrangement {
    let mut tree = Node::standard();
    change(&mut tree);
    assert_eq!(tree.check(Frontend::Gui), Vec::<String>::new());
    Arrangement {
        tree,
        density: Density::Normal,
        font_size: 14,
    }
}

/// Placements the options never had, each one operation (or one tree) away: tabs in a list on
/// the right, tabs in a strip at the bottom, a full-height sidebar, the toolbar at the bottom
/// with a new-tab button. Each separator is on the edge that faces the page.
#[test]
fn golden_placements() {
    let colors = Colors::default();
    let place = |kind, side| tree(move |t: &mut Node| t.position(kind, side));
    let mut chrome = arranged(
        700,
        400,
        three_tabs(),
        colors,
        place(Kind::TabBar, Side::Right),
    );
    assert!(chrome.layout().tabs_vertical);
    assert_eq!(chrome.layout().tab_list.x, 700 - 220);
    golden("tabs-right-125", &paint(&mut chrome, TABS, 150));

    let mut chrome = arranged(
        700,
        400,
        three_tabs(),
        colors,
        place(Kind::TabBar, Side::Bottom),
    );
    let strip = chrome.layout().tab_strip;
    assert_eq!((strip.y, strip.height), (400 - 20 - 40, 40));
    golden("tabs-bottom-125", &paint(&mut chrome, TABS, 150));

    let sidebar = tree(|t| {
        *t = Node::Row(vec![
            Node::Leaf(Component::new(Kind::TabBar)),
            Node::Column(vec![
                Node::Leaf(Component::new(Kind::AddressBar)),
                Node::Leaf(Component::new(Kind::PageView)),
                Node::Leaf(Component::new(Kind::StatusBar)),
            ]),
        ])
    });
    let mut chrome = arranged(700, 400, three_tabs(), colors, sidebar);
    let layout = chrome.layout().clone();
    assert_eq!(layout.tab_list.height, 400, "the full height");
    assert_eq!((layout.chrome.x, layout.status.x), (220, 220));
    golden("sidebar-tabs-100", &paint(&mut chrome, TABS, 120));
    golden("sidebar-chrome-100", &paint(&mut chrome, CHROME, 120));

    let mut chrome = arranged(
        700,
        400,
        three_tabs(),
        colors,
        place(Kind::AddressBar, Side::Bottom),
    );
    // The toolbar's surface is at the bottom: positions are its own.
    let surface = chrome.layout().chrome;
    assert_eq!((surface.y, surface.height), (400 - 20 - 44, 44));
    let button = chrome.layout().reload;
    let position = SurfacePoint {
        x: f64::from(button.x - surface.x) + f64::from(button.width) / 2.0,
        y: f64::from(button.y - surface.y) + f64::from(button.height) / 2.0,
    };
    let modifiers = Modifiers::default();
    chrome.pointer(
        surface,
        &PointerEvent::Motion {
            position,
            modifiers,
        },
    );
    assert_eq!(chrome.state().hover, Some(Target::ReloadOrStop));
    golden("toolbar-bottom-125", &paint(&mut chrome, CHROME, 150));
}

/// `[ui] font-size = 18`: the strip, toolbar and text 18/14 as big, and the home page's text.
#[test]
fn golden_font_size_18() {
    let options = LayoutOptions {
        font_size: 18,
        ..LayoutOptions::default()
    };
    let mut chrome = arranged(900, 600, three_tabs(), Colors::default(), options);
    golden("font-18-100", &paint(&mut chrome, CHROME, 120));
    let home = showing("sig://home", TabContent::Internal);
    let mut chrome = arranged(800, 600, home, Colors::default(), options);
    golden("font-18-home-100", &paint(&mut chrome, PAGE, 120));
}

/// Engine labels: in each engine page's tab (a Servo page, a loading WPE page, none on the home
/// page's) and at the address field's right end, at the top at 100 % and 200 %, compact beside
/// a keymap's indicator at 150 %, at 18 px, in the list on the left at 125 %, and in tabs too
/// narrow for a whole label at 150 %.
#[test]
fn golden_engine_labels() {
    let default = LayoutOptions::default();
    let colors = Colors::default();
    let snapshot = || labelled(three_tabs(), &["servo", "wpe", "servo"]);
    let mut chrome = common::chrome(900, 600, snapshot());
    golden("engine-tabs-100", &paint(&mut chrome, CHROME, 120));
    golden("engine-tabs-200", &paint(&mut chrome, CHROME, 240));

    let compact = LayoutOptions {
        compact: true,
        ..default
    };
    let mut indicated = snapshot();
    indicated.keymap = Some("NORMAL".into());
    let mut chrome = arranged(700, 600, indicated, colors, compact);
    golden("engine-compact-150", &paint(&mut chrome, CHROME, 180));

    let large = LayoutOptions {
        font_size: 18,
        ..default
    };
    let mut chrome = arranged(900, 600, snapshot(), colors, large);
    golden("engine-font-18-100", &paint(&mut chrome, CHROME, 120));

    let left = LayoutOptions {
        tabs: Tabs::Left,
        ..default
    };
    let mut chrome = arranged(700, 400, snapshot(), colors, left);
    golden("engine-left-125", &paint(&mut chrome, TABS, 150));

    // Six tabs: the first two again, and a Servo page whose short title doesn't earn it a label.
    let mut many = snapshot();
    for i in 0..2 {
        let mut again = many.tabs[i].clone();
        again.id = sighurt_api::ids::TabId::next();
        again.active = false;
        many.tabs.push(again);
    }
    let mut short = tab("A", "https://a.example/", TabContent::Engine);
    short.engine = Some("servo".into());
    many.tabs.push(short);
    let mut chrome = common::chrome(600, 400, many);
    golden("engine-narrow-150", &paint(&mut chrome, CHROME, 180));
}

/// The engine button at rest, under the pointer, held, and while switching, at 100 % and 200 %.
#[test]
fn golden_engine_switch_button() {
    let snapshot = labelled(three_tabs(), &["servo", "wpe", "servo"]);
    let colors = Colors::default();
    let options = LayoutOptions::default();
    let without = LayoutOptions {
        engine_label: false,
        ..options
    };
    let mut chrome = arranged(900, 600, snapshot.clone(), colors, options);
    let mut bare = arranged(900, 600, snapshot.clone(), colors, without);
    golden("engine-switch-100", &paint(&mut chrome, CHROME, 120));
    golden("engine-switch-200", &paint(&mut chrome, CHROME, 240));

    let rect = chrome.layout().chrome;
    let field = chrome.layout().address;
    let image = paint(&mut chrome, CHROME, 120);
    let plain = paint(&mut bare, CHROME, 120);
    let label: Vec<(u32, u32)> = differing_pixels(&image, &plain)
        .into_iter()
        .filter(|&(x, y)| field.contains(window_point(&image, rect, x, y)))
        .collect();
    let (left, right, top, bottom) = label
        .iter()
        .fold((u32::MAX, 0, u32::MAX, 0), |(l, r, t, b), &(x, y)| {
            (l.min(x), r.max(x), t.min(y), b.max(y))
        });
    let at = window_point(&image, rect, (left + right) / 2, (top + bottom) / 2);
    let surface = chrome.layout().chrome;
    chrome.pointer(
        surface,
        &PointerEvent::Motion {
            position: surface.to_surface(at),
            modifiers: Modifiers::default(),
        },
    );
    golden("engine-switch-hover-100", &paint(&mut chrome, CHROME, 120));
    golden("engine-switch-hover-200", &paint(&mut chrome, CHROME, 240));
    chrome.pointer(
        surface,
        &PointerEvent::Button {
            button: PointerButton::Left,
            state: ButtonState::Pressed,
            position: surface.to_surface(at),
            modifiers: Modifiers::default(),
        },
    );
    golden(
        "engine-switch-pressed-100",
        &paint(&mut chrome, CHROME, 120),
    );
    golden(
        "engine-switch-pressed-200",
        &paint(&mut chrome, CHROME, 240),
    );

    let mut switching = snapshot;
    switching.tabs[0].switching_to = Some("wpe".into());
    let mut chrome = arranged(900, 600, switching, colors, options);
    golden("engine-switch-busy-100", &paint(&mut chrome, CHROME, 120));
    golden("engine-switch-busy-200", &paint(&mut chrome, CHROME, 240));
}

fn window_point(image: &Image, surface: WindowRect, x: u32, y: u32) -> WindowPoint {
    WindowPoint {
        x: f64::from(surface.x)
            + (f64::from(x) + 0.5) * f64::from(surface.width) / f64::from(image.width),
        y: f64::from(surface.y)
            + (f64::from(y) + 0.5) * f64::from(surface.height) / f64::from(image.height),
    }
}

fn differing_pixels(a: &Image, b: &Image) -> Vec<(u32, u32)> {
    let mut pixels = Vec::new();
    for y in 0..a.height {
        for x in 0..a.width {
            if a.pixel(x, y) != b.pixel(x, y) {
                pixels.push((x, y));
            }
        }
    }
    pixels
}

/// Every paint covers the whole buffer: a buffer holding an older frame or garbage comes out
/// the same as a fresh one, as alternating SHM buffers need.
#[test]
fn paints_cover_the_whole_buffer() {
    let mut chrome = chrome(640, 480, three_tabs());
    let rect = chrome.layout().chrome;
    let fresh = paint(&mut chrome, CHROME, 150);
    let metrics = metrics(rect, 150);
    let size = metrics.buffer();
    let mut data: Vec<u8> = (0..size.width * size.height * 4)
        .map(|i| (i * 7) as u8)
        .collect();
    let scene = scene(&mut chrome, CHROME, &metrics);
    let layout = (size.width, size.height, size.width as usize * 4);
    let mut backend = backend();
    let rendered = render_into(&mut backend, &scene, &metrics, &mut data, layout);
    assert_eq!(rendered, Ok(RenderOutcome::Submitted));
    assert!(argb_to_rgba(&data) == fresh.rgba, "garbage showed through");
    // The same scene for the same metrics again is the frame the surface shows: nothing is
    // rendered, and the buffer lent is untouched.
    let mut other = vec![0x5a; data.len()];
    let rendered = render_into(&mut backend, &scene, &metrics, &mut other, layout);
    assert_eq!(rendered, Ok(RenderOutcome::Unchanged));
    assert!(other.iter().all(|&b| b == 0x5a));
    // New metrics (another layout epoch), or a surface the backend forgot, render again.
    let moved = self::metrics(rect, 150);
    let rendered = render_into(&mut backend, &scene, &moved, &mut other, layout);
    assert_eq!(rendered, Ok(RenderOutcome::Submitted));
    backend.unbind(sighurt_render::SurfaceKey(1));
    let rendered = render_into(&mut backend, &scene, &moved, &mut other, layout);
    assert_eq!(rendered, Ok(RenderOutcome::Submitted));
    assert!(argb_to_rgba(&other) == fresh.rgba);
}

/// Rows with padding get the same pixels, and the padding is left alone.
#[test]
fn padded_strides() {
    let mut chrome = chrome(333, 200, three_tabs());
    let rect = chrome.layout().chrome;
    for scale in SCALES {
        let packed = paint(&mut chrome, CHROME, scale);
        let metrics = metrics(rect, scale);
        let size = metrics.buffer();
        let row = size.width as usize * 4;
        let stride = row + 12;
        // The last row needs no padding after it.
        let mut data = vec![0xab; stride * (size.height as usize - 1) + row];
        let scene = scene(&mut chrome, CHROME, &metrics);
        let layout = (size.width, size.height, stride);
        let rendered = render_into(&mut backend(), &scene, &metrics, &mut data, layout);
        assert_eq!(rendered, Ok(RenderOutcome::Submitted));
        for (y, line) in data.chunks(stride).enumerate() {
            let expected = &packed.rgba[y * row..(y + 1) * row];
            assert!(
                argb_to_rgba(&line[..row]) == expected,
                "row {y} at {scale}/120"
            );
            assert!(line[row..].iter().all(|&b| b == 0xab), "padding of row {y}");
        }
    }
}

#[test]
fn bad_buffers_are_refused() {
    let mut chrome = chrome(640, 480, three_tabs());
    let metrics = metrics(chrome.layout().chrome, 150);
    let size = metrics.buffer();
    let mut data = vec![0; size.width as usize * size.height as usize * 4];
    let scene = scene(&mut chrome, CHROME, &metrics);
    let mut backend = backend();
    let (width, height, row) = (size.width, size.height, size.width as usize * 4);
    let refused = |result: Result<RenderOutcome, RenderError>| {
        assert!(matches!(result, Err(RenderError::Output(_))), "{result:?}");
    };
    let mut render =
        |data: &mut [u8], layout| render_into(&mut backend, &scene, &metrics, data, layout);
    refused(render(&mut data, (width - 1, height, row)));
    refused(render(&mut data, (width, height, 4)));
    let len = data.len();
    refused(render(&mut data[..len - 1], (width, height, row)));
    // An empty target renders nothing, successfully.
    let empty = self::metrics(WindowRect::default(), 150);
    let rendered = render_into(&mut backend, &scene, &empty, &mut [], (0, 0, 0));
    assert_eq!(rendered, Ok(RenderOutcome::Submitted));
}

/// Odd window sizes paint at every scale without trouble, and the chrome is opaque.
#[test]
fn odd_sizes_paint() {
    for (width, height) in [(1, 1), (37, 39), (101, 85), (157, 104), (641, 481)] {
        for scale in SCALES {
            let mut chrome = chrome(width, height, three_tabs());
            for surface in [CHROME, STATUS, PAGE] {
                if rect_of(&chrome, surface).size().is_empty() {
                    continue;
                }
                let image = paint(&mut chrome, surface, scale);
                assert!(image
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| pixel[3] == 255));
            }
        }
    }
}

/// Edges fall on pixel boundaries at every scale: a column through the strips' borders and a
/// row across the address field's left edge hold only the exact background, border and field
/// colors, never a blend of two.
#[test]
fn edges_are_crisp_at_every_scale() {
    let colors = sighurt_ui::Colors::default();
    let exact = |color: sighurt_ui::Rgba| [color.r, color.g, color.b, 255];
    for scale in SCALES {
        for width in [640, 1001] {
            let mut chrome = chrome(width, 480, three_tabs());
            let layout = chrome.layout().clone();
            let image = paint(&mut chrome, CHROME, scale);
            let ratio = f64::from(image.width) / f64::from(width);
            let at = |logical: f64| (logical * ratio) as u32;
            // Left of the first tab and the back button: background and the two border lines.
            let column = at(2.0);
            let mut border_rows = 0;
            for y in 0..image.height {
                let pixel = image.pixel(column, y);
                assert!(
                    pixel == exact(colors.bg) || pixel == exact(colors.border),
                    "{width} at {scale}/120: pixel ({column}, {y}) is {pixel:?}"
                );
                border_rows += u32::from(pixel == exact(colors.border));
            }
            let line = (f64::from(scale) / 120.0).round().max(1.0) as u32;
            assert!(
                border_rows >= 2 && border_rows <= 2 * (line + 1),
                "{border_rows} rows"
            );
            // Across the address field's left edge, mid-height.
            let field = layout.address;
            let row = at(f64::from(field.y) + f64::from(field.height) / 2.0);
            let (from, to) = (at(f64::from(field.x) - 3.0), at(f64::from(field.x) + 8.0));
            let allowed = [
                exact(colors.bg),
                exact(colors.border),
                exact(colors.surface),
            ];
            for x in from..to {
                let pixel = image.pixel(x, row);
                assert!(
                    allowed.contains(&pixel),
                    "{width} at {scale}/120: ({x}, {row}) {pixel:?}"
                );
            }
        }
    }
}

/// Paint timings with this machine's fonts, and images to look at in the target directory:
/// `cargo test -p sighurt-ui --release --test paint -- --ignored --nocapture`. Ignored because
/// it depends on the installed fonts and says nothing when it passes.
#[test]
#[ignore]
fn measure_with_system_fonts() {
    use std::time::Instant;

    use sighurt_api::geometry::LogicalSize;
    use sighurt_ui::Fonts;

    let start = Instant::now();
    let fonts = Fonts::system();
    let handle = fonts.handle();
    println!(
        "Fonts::system: {:?}, family {:?}",
        start.elapsed(),
        fonts.family()
    );
    let mut chrome = Model::new(fonts, Colors::default(), LayoutOptions::default());
    chrome.resize(LogicalSize {
        width: 1920,
        height: 1080,
    });
    let mut snapshot = three_tabs();
    snapshot.tabs[1].title = "Emoji 👩‍👩‍👧‍👦 🇸🇪 och 日本語のタイトル".into();
    chrome.set_snapshot(snapshot.clone());
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    for scale in SCALES {
        let mut backend = sighurt_render::CpuBackend::new(handle.clone());
        let rect = chrome.layout().chrome;
        let size = metrics(rect, scale).buffer();
        let mut data = vec![0u8; size.width as usize * size.height as usize * 4];
        let mut time = |chrome: &mut Model, data: &mut Vec<u8>| {
            // A new layout epoch each time, so the scene is rendered, not found unchanged.
            let metrics = metrics(rect, scale);
            let start = Instant::now();
            let scene = scene(chrome, CHROME, &metrics);
            let layout = (size.width, size.height, size.width as usize * 4);
            let _ = render_into(&mut backend, &scene, &metrics, data, layout).unwrap();
            start.elapsed()
        };
        let cold = time(&mut chrome, &mut data);
        let warm = time(&mut chrome, &mut data);
        let (w, h) = (size.width, size.height);
        println!("chrome 1920 wide at {scale}/120 ({w}×{h}): cold {cold:?}, warm {warm:?}");
        let image = Image {
            width: size.width,
            height: size.height,
            rgba: argb_to_rgba(&data),
        };
        let pixmap = Pixmap::from_vec(image.rgba, IntSize::from_wh(w, h).unwrap()).unwrap();
        pixmap
            .save_png(out.join(format!("system-{scale}.png")))
            .unwrap();
    }
    let mut home = snapshot;
    home.tabs[0].active = false;
    home.tabs[2].active = true;
    chrome.set_snapshot(home);
    let start = Instant::now();
    let metrics = metrics(chrome.layout().page, 240);
    let scene = scene(&mut chrome, PAGE, &metrics);
    let size = metrics.buffer();
    let mut data = vec![0u8; size.width as usize * size.height as usize * 4];
    let layout = (size.width, size.height, size.width as usize * 4);
    let mut backend = sighurt_render::CpuBackend::new(handle);
    let _ = render_into(&mut backend, &scene, &metrics, &mut data, layout).unwrap();
    let image = Image {
        width: size.width,
        height: size.height,
        rgba: argb_to_rgba(&data),
    };
    println!(
        "home page at 200 % ({}×{}): {:?}",
        image.width,
        image.height,
        start.elapsed()
    );
    let size = IntSize::from_wh(image.width, image.height).unwrap();
    let pixmap = Pixmap::from_vec(image.rgba, size).unwrap();
    pixmap.save_png(out.join("system-home-240.png")).unwrap();
    println!("images in {}", out.display());
}

/// The cost of a chrome frame on the CPU, in a release build, with the bundled font: the scene
/// and the render of the standard chrome's surfaces in a 1280×800 window, each frame a new
/// layout so none is found unchanged (bench/HYPOTHESES.md H-CPU*):
/// `cargo test -p sighurt-ui --release --test paint -- --ignored --nocapture frame_cost`.
#[test]
#[ignore = "a timing, run by hand"]
fn frame_cost() {
    use std::time::{Duration, Instant};

    let median = |mut times: Vec<Duration>| {
        times.sort_unstable();
        times[times.len() / 2].as_secs_f64() * 1e6
    };
    let mut home = three_tabs();
    home.tabs[0].active = false;
    home.tabs[2].active = true;
    home.status = Some("https://example.com/a/link/being/hovered".into());
    for (name, surface, snapshot) in [
        ("chrome", CHROME, three_tabs()),
        ("status", STATUS, home.clone()),
        ("home", PAGE, home),
    ] {
        for scale in [120, 240] {
            let mut chrome = chrome(1280, 800, snapshot.clone());
            let mut backend = backend();
            let rect = rect_of(&chrome, surface);
            let size = metrics(rect, scale).buffer();
            let mut data = vec![0u8; size.width as usize * size.height as usize * 4];
            let layout = (size.width, size.height, size.width as usize * 4);
            let (mut scenes, mut renders) = (Vec::new(), Vec::new());
            for round in 0..220 {
                let metrics = metrics(rect, scale);
                let start = Instant::now();
                let scene = scene(&mut chrome, surface, &metrics);
                let drawn = start.elapsed();
                let start = Instant::now();
                let rendered = render_into(&mut backend, &scene, &metrics, &mut data, layout);
                let took = start.elapsed();
                assert_eq!(rendered, Ok(RenderOutcome::Submitted));
                if round >= 20 {
                    scenes.push(drawn);
                    renders.push(took);
                }
            }
            println!(
                "frame_cost {name} {}x{} at {scale}/120: scene {:.1} us, render {:.1} us",
                size.width,
                size.height,
                median(scenes),
                median(renders)
            );
        }
    }
}

/// A label line or layer saying `text`, with `id`.
fn label(id: u16, text: &str) -> Component {
    Component::Label(Label::new(id, text.into()))
}

/// `three_tabs` with `labels`.
fn saying(labels: Vec<(u16, Vec<Span>)>) -> sighurt_ui::Snapshot {
    sighurt_ui::Snapshot {
        labels,
        ..three_tabs()
    }
}

/// The three tones of a typical mode and zoom label, as the test hook in `sig` says it.
fn mode_zoom() -> Vec<Span> {
    vec![
        Span::new("[1/3] ", Tone::Dim),
        Span::new("NORMAL", Tone::Accent),
        Span::new(" 100%", Tone::Muted),
    ]
}

/// Labels: a bottom line with three tones above the status strip, a top line above the tabs, a
/// bottom line with the tabs on the left, a layer at the top right, and the same at 200 %.
#[test]
fn golden_labels() {
    let colors = Colors::default();
    let snapshot = || saying(vec![(1, mode_zoom())]);

    let bottom = tree(|t| t.place(label(1, ""), Side::Bottom));
    let mut chrome = arranged(700, 300, snapshot(), colors, bottom);
    assert_eq!(chrome.layout().label_surface(1), Some("label-1"));
    golden("label-bottom-100", &paint(&mut chrome, "label-1", 120));

    let top = tree(|t| t.place(label(1, ""), Side::Top));
    let mut chrome = arranged(700, 300, snapshot(), colors, top);
    let place = chrome.layout().labels[0].rect;
    assert_eq!((place.y, place.height), (0, 20), "above the tabs");
    golden("label-top-100", &paint(&mut chrome, "label-1", 120));

    let left = tree(|t| {
        t.position(Kind::TabBar, Side::Left);
        t.place(label(1, ""), Side::Bottom);
    });
    let mut chrome = arranged(700, 300, snapshot(), colors, left);
    golden("label-tabs-left-125", &paint(&mut chrome, "label-1", 150));
    golden("label-tabs-left-tabs-125", &paint(&mut chrome, TABS, 150));

    let layer = tree(|t| t.overlay(label(1, ""), Anchor::TopRight, Show::WhenNeeded));
    let warning = vec![Span::new("typing goes to the page", Tone::Error)];
    let mut chrome = arranged(700, 300, saying(vec![(1, warning)]), colors, layer);
    golden("label-layer-100", &paint(&mut chrome, "label-1", 120));

    let bottom = tree(|t| t.place(label(1, ""), Side::Bottom));
    let mut chrome = arranged(500, 300, snapshot(), colors, bottom);
    golden("label-bottom-200", &paint(&mut chrome, "label-1", 240));

    // What doesn't fit is cut with an ellipsis, and nothing after it is drawn.
    let long = vec![
        Span::new("a long first span that runs out of room ", Tone::Text),
        Span::new("never drawn", Tone::Error),
    ];
    let bottom = tree(|t| t.place(label(1, ""), Side::Bottom));
    let mut chrome = arranged(240, 300, saying(vec![(1, long)]), colors, bottom);
    golden("label-cut-200", &paint(&mut chrome, "label-1", 240));
}
