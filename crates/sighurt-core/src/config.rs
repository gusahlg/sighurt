//! The configuration: the user's `config.toml` over [`DEFAULT_CONFIG`], parsed once into typed
//! settings and validated completely.
//!
//! The format is versioned (`version = 1`) and documented by the default file itself, which
//! `sig --default-config` prints. Parsing collects the problems of every part of the file, so
//! one reload reports them all (a part whose keys or types are wrong is reported once and
//! checked no further); a configuration with any problem is an error and is never partly used.
//! Engines are compiled into `sig`, so the configuration only says which of them may open pages
//! and which URLs go to which; there are no commands or processes to configure.
//!
//! [`Config::parse`] checks the file against the build it runs in ([`Environment`]): its
//! keymaps and chromes, whose own checks read their tables (`[keys]` and `[keymap.<name>]`,
//! `[chrome.<name>]`), handed over as `sighurt_api::settings`, and the chrome's color names. A
//! table for a keymap, chrome or engine the build doesn't have is not an error, so that one file
//! serves several builds: it is accepted with a notice ([`Config::notices`]) that names what the
//! build has, and so is a key table no keymap reads. Only the user's file gets these notices.
//! The routing rules of an engine the build lacks are checked and left out, so what they claim
//! goes to the default engine; the user's `[engines] default` must name an engine of the build.
//! [`set_starting_engine`] (and [`Environment::starting_engine`]) names the engine this run
//! starts with instead. Parsing applies it on top of a valid file, and again on every later
//! parse, so reloading the file does not put `[engines] default` back.
//!
//! `[input] keymap` chooses the keymap. The built-in file names `example`, Sighurt's default
//! keys; a build that lacks it uses `bindings`, which reads `[keys]` and binds nothing until
//! the file does. A user's file that names a keymap this build lacks is an error.
//! `[input] scroll-speed` scales the scrolling pages get, and `[input.buttons]` binds the
//! mouse's side buttons to commands. `[ui]` is what every chrome shares: which chrome draws
//! the window (`chrome`, used from the next start), which renderer draws the chrome
//! (`renderer`, one of the project's names in [`Environment::renderers`], also from the next
//! start; a build without that renderer says so and uses `auto`), its font and size, and
//! `[ui.colors]`.
//!
//! `[tui]` is the terminal's: how it shows pages, and its own `[tui.keys]`, which `bindings`
//! installs over `[keys]` in the terminal only. `[tui] default-keys` is accepted and does
//! nothing; a user's file that sets it gets a notice. The windowed frontend accepts the table
//! and does not use it, so one file serves both. `[tui.keys]` is checked against the terminal
//! chrome's commands in either frontend. `[keys]`, `[keymap.<name>]` and `[input.buttons]`
//! are checked against the chrome of the frontend that is running
//! ([`Environment::frontend`]). Every `[tui]` field applies when the file is loaded.
//!
//! `zoom` is the page zoom new tabs start at and `page.zoom-reset` returns to, and
//! `[keywords]` names search templates for the address line ([`crate::router::fixup`]).
//! `[engines.<engine>]` holds an engine's settings from a small neutral vocabulary
//! ([`EngineSettings`]), each checked here for its form, and against what the build says that
//! engine honors (`Environment::engine_settings`): setting what an engine can't honor is an
//! error, never ignored. `experimental-features` turns on Servo's experimental web-platform
//! preferences (off by default, which is Servo's own default). `smooth-scroll` (off by default)
//! plays Servo's wheel notches out as several small wheel events. `preferences` then sets
//! individual Servo 0.7 preferences by field name; an unknown name or a value of the wrong
//! type is an error. `[downloads] directory`, `[session] restore` and `[history] remember` are
//! the executable's, checked here.
//!
//! `[commands]` defines the configuration's own commands ([`Command::Custom`]): a bare
//! kebab-case word that runs one to [`MAX_COMMAND_STEPS`] built-in commands, with no
//! argument. The experience defines some too ([`Environment::commands`], computed ones taking
//! an argument); by name the built-in file's yield to the experience's, and those to the user's
//! file's ([`Config::command`], [`Config::custom_commands`]). They are checked whole when the
//! file loads, and `[keys]`, `[keymap.<name>]`, `[tui.keys]` and `[input.buttons]` may bind
//! them; a bare word defined nowhere is an unknown command there. `[pages.terminal]` holds
//! `sig://terminal`'s settings: `enabled`, whether it may start programs, and `command`, the
//! shell it runs. `[pages.config]` holds `sig://config`'s: `enabled`, whether it may run the
//! editor (on unless the file turns it off), and `editor`, the editor it runs.
//!
//! Must not own: reading or watching files, which the executable does, or deciding what a
//! reload means for open pages ([`crate::state`]).

use std::cell::RefCell;
use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Deserialize;
use sighurt_api::commands::{Command, CommandSet, CustomCommand, Definition};
use sighurt_api::input::PointerButton;
use sighurt_api::keymap::{Frontend as KeyFrontend, Keys};
use sighurt_api::settings::{Table, Value};
use sighurt_api::ui::Interface;

use crate::commands::ZOOM_STEPS;
use crate::keys;
use crate::state::{Environment, Frontend};

// A submodule of this file would be `config/servo_prefs.rs`. The catalog stays beside it.
#[path = "servo_prefs.rs"]
mod servo_prefs;

/// The built-in configuration, which also documents the format.
pub const DEFAULT_CONFIG: &str = include_str!("default-config.toml");

/// The format version this code reads.
pub const VERSION: i64 = 1;

/// The chrome of `[ui] chrome` when the file names none: sighurt-ui's, in every build.
pub const DEFAULT_CHROME: &str = "standard";

/// Every renderer `[ui] renderer` can name, whether this build has it or not
/// (docs/rewrite/RENDER.md): `auto` lets the window choose, `cpu` is in every build, `wgpu`
/// and `vulkan` are GPU backends behind features. What a frontend puts in
/// [`Environment::renderers`].
pub const RENDERERS: &[&str] = &["auto", "cpu", "wgpu", "vulkan"];

/// The renderer of `[ui] renderer` when the file names none.
pub const DEFAULT_RENDERER: &str = "auto";

/// The terminal chrome's `chrome.<action>` commands, without the `chrome.` prefix.
///
/// The terminal frontend has no chrome crate of its own yet, so the core checks bindings
/// against this list when the running frontend is the terminal, and whenever it reads
/// `[tui.keys]` (that table is the terminal's, in either frontend).
pub const TERMINAL_CHROME_COMMANDS: &[&str] =
    &["toggle-mode", "text-mode", "graphics-mode", "refresh"];

/// The chrome's font size, in logical pixels, when `[ui] font-size` is left out.
pub const DEFAULT_FONT_SIZE: u16 = 14;

/// Schemes whose routing is fixed: `sig` is Sighurt's, http(s) and file follow the rules for
/// them.
const FIXED_SCHEMES: [&str; 4] = ["sig", "http", "https", "file"];

/// How one setting of `[engines.<engine>]` is read into [`EngineSettings`].
type ReadSetting = fn(&toml::Value, &mut EngineSettings) -> Result<(), String>;

/// The settings `[engines.<engine>]` may hold. An unknown key reports this list. A new setting
/// is a name here, a line of [`ENGINE_SETTINGS`] (or [`read_preferences`], which reports one
/// error per preference), a field of [`EngineSettings`], and the names in the registry of the
/// engines that honor it.
const ENGINE_SETTING_NAMES: &[&str] = &[
    "user-agent",
    "storage",
    "experimental-features",
    "smooth-scroll",
    "preferences",
];

/// How each setting except `preferences` is read. `preferences` is its own table, so one bad
/// preference is its own error ([`read_preferences`]).
const ENGINE_SETTINGS: [(&str, ReadSetting); 4] = [
    ("user-agent", |value, settings| {
        // Printable ASCII is what an HTTP header may hold; Servo's network code unwraps the
        // parse of its user agent as a header.
        let printable = |text: &str| text.bytes().all(|b| (b' '..=b'~').contains(&b));
        match value.as_str() {
            Some(agent) if (1..=512).contains(&agent.len()) && printable(agent) => {
                settings.user_agent = Some(agent.to_owned());
                Ok(())
            }
            _ => Err(format!(
                "expected 1 to 512 printable ASCII characters, not {value}"
            )),
        }
    }),
    ("storage", |value, settings| {
        settings.storage = match value.as_str() {
            Some("profile") => Storage::Profile,
            Some("ephemeral") => Storage::Ephemeral,
            _ => {
                return Err(format!(
                    "expected \"profile\" or \"ephemeral\", not {value}"
                ))
            }
        };
        Ok(())
    }),
    ("experimental-features", |value, settings| {
        match value.as_bool() {
            Some(enabled) => {
                settings.experimental_features = enabled;
                Ok(())
            }
            None => Err(format!("expected true or false, not {value}")),
        }
    }),
    ("smooth-scroll", |value, settings| match value.as_bool() {
        Some(enabled) => {
            settings.smooth_scroll = enabled;
            Ok(())
        }
        None => Err(format!("expected true or false, not {value}")),
    }),
];

/// A value of `[engines.<engine>.preferences]`, of that Servo preference's type.
#[derive(Clone, Debug, PartialEq)]
pub enum ServoPrefValue {
    /// A `bool` preference.
    Bool(bool),
    /// An `i64` preference.
    Int(i64),
    /// A `u64` preference. The file writes an integer from 0 up.
    Uint(u64),
    /// A `String` preference.
    String(String),
    /// `shell_background_color_rgba`: red, green, blue and alpha.
    Rgba([f64; 4]),
}

/// What `[engines.<engine>]` sets for one engine. An engine of the build is started with these
/// once, so they apply when `sig` starts; the configuration never holds one the engine can't
/// honor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EngineSettings {
    /// `user-agent`: the user agent the engine's requests send and its pages see, instead of
    /// its own.
    pub user_agent: Option<String>,
    /// `storage`: whether the engine keeps cookies and site data.
    pub storage: Storage,
    /// `experimental-features`: turn on the web-platform preferences Servo marks experimental.
    /// `false`, the default, is Servo's own default for that switch.
    pub experimental_features: bool,
    /// `smooth-scroll`: play a wheel notch out as a run of smaller wheel events (Servo).
    /// `false`, the default: a notch is one wheel event.
    pub smooth_scroll: bool,
    /// `preferences`: Servo preference overrides by field name, applied after
    /// `experimental-features`. Empty when the file sets none.
    pub preferences: BTreeMap<String, ServoPrefValue>,
}

/// Where an engine keeps cookies, site data and caches (`[engines.<engine>] storage`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Storage {
    /// In its profile, from one start of `sig` to the next.
    #[default]
    Profile,
    /// Nowhere that outlives `sig`: nothing is kept.
    Ephemeral,
}

/// `[tui]`: the terminal frontend's settings. The windowed frontend accepts the table and
/// does not use it, so one file serves both. Every field applies when the file is loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TuiConfig {
    /// `mode`: how the terminal shows pages.
    pub mode: TuiMode,
    /// `graphics`: which graphics protocol to use when the mode shows pixels.
    pub graphics: GraphicsProtocol,
    /// `fps`: page frames a second in graphics mode, from 1 to 60.
    pub fps: u32,
    /// `input-fps`: page frames a second in graphics mode for a second after the user's last
    /// key, mouse event or paste, from 1 to 60.
    pub input_fps: u32,
    /// `mouse`: whether the terminal's mouse is sent to the page.
    pub mouse: bool,
    /// `default-keys`: accepted, and ignored since 0.10. The terminal's default keys are the
    /// example configuration's. A user's file that sets this gets a notice.
    pub default_keys: bool,
}

impl Default for TuiConfig {
    fn default() -> Self {
        Self {
            mode: TuiMode::Auto,
            graphics: GraphicsProtocol::Auto,
            fps: 10,
            input_fps: 30,
            mouse: true,
            default_keys: true,
        }
    }
}

/// How the terminal shows pages (`[tui] mode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TuiMode {
    /// `"auto"`: graphics where the terminal can show them, text otherwise.
    #[default]
    Auto,
    /// `"text"`: reflowed text.
    Text,
    /// `"graphics"`: the page's pixels.
    Graphics,
}

/// Which graphics protocol the terminal uses (`[tui] graphics`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphicsProtocol {
    /// `"auto"`: kitty where the terminal speaks it, otherwise sixel, otherwise text.
    #[default]
    Auto,
    /// `"kitty"`.
    Kitty,
    /// `"sixel"`.
    Sixel,
    /// `"none"`: text only.
    None,
}

/// A complete, valid configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    home: String,
    search: String,
    zoom: f64,
    keywords: BTreeMap<String, String>,
    default_engine: String,
    enabled: Option<Vec<String>>,
    /// `[engines.<engine>]` of each engine that has one.
    engines: BTreeMap<String, EngineSettings>,
    routes: Vec<EngineRoutes>,
    /// `[input] keymap`: what the keys start from, `example` or `bindings`.
    keymap: String,
    /// The keys the engine runs: that starting point with the key tables applied over it.
    pub(crate) keys: Keys,
    scroll_speed: f64,
    /// `[input.buttons]`: the side buttons, and Ctrl with the wheel, bound to commands.
    buttons: Vec<(Bound, Command)>,
    chrome: String,
    renderer: String,
    font: Option<String>,
    font_size: u16,
    colors: BTreeMap<String, String>,
    /// `[chrome.<name>]` of each chrome of the build that has one.
    chrome_settings: BTreeMap<String, Table>,
    /// The interface: the experience's, with the layout tables applied.
    interface: Interface,
    downloads: Option<PathBuf>,
    restore_session: bool,
    remember_history: bool,
    /// `[hints] alphabet`: what link hints' labels are made of.
    hint_alphabet: Vec<char>,
    /// `[tui]`. The windowed frontend leaves it unused.
    tui: TuiConfig,
    /// The configuration's own commands, by name: the built-in file's `[commands]`, the
    /// experience's over them, the user's file's over both.
    commands: BTreeMap<String, Definition>,
    /// `[pages]`.
    pages: PagesConfig,
    /// The internal pages this build has ([`Environment::pages`]), which routing opens.
    internal_pages: Vec<String>,
    notices: Vec<String>,
}

/// `[pages.*]`: the internal pages' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PagesConfig {
    /// `[pages.terminal] enabled`: whether `sig://terminal` may start programs. Off by default.
    pub terminal: bool,
    /// `[pages.terminal] command`: the program `sig://terminal` runs instead of `$SHELL`, if
    /// set, as written (the runtime splits it into a program and its arguments).
    pub terminal_command: Option<String>,
    /// `[pages.config] enabled`: whether `sig://config` may run the editor. On by default.
    pub config: bool,
    /// `[pages.config] editor`: the editor `sig://config` runs instead of `$VISUAL`, `$EDITOR`
    /// or one found on `PATH`, if set, as written (the runtime splits it into a program and its
    /// arguments, and adds the configuration file).
    pub editor: Option<String>,
}

/// The most commands `[commands]` may define.
pub const MAX_COMMANDS: usize = 64;

/// The most built-in commands one command of `[commands]` runs.
pub const MAX_COMMAND_STEPS: usize = 8;

/// The URLs one engine opens besides those that go to the default engine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EngineRoutes {
    /// The engine's name.
    pub engine: String,
    /// URL schemes it opens, in lower case.
    pub schemes: Vec<String>,
    /// File extensions it opens, in lower case and without the dot.
    pub extensions: Vec<String>,
    /// Web origins (`scheme://host[:port]`) whose files with one of `extensions` it opens.
    pub origins: Vec<String>,
    /// The hosts whose http(s) URLs it opens, as patterns: a host (`docs.example.com`, an IP
    /// address), or `*.` and a host name for every host under that one. Lower-case and
    /// IDNA-normalized, as the `url` crate normalizes a URL's host.
    pub hosts: Vec<String>,
}

/// Why a configuration can't be used: every problem found in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    problems: Vec<String>,
}

impl ConfigError {
    fn one(problem: impl Into<String>) -> Self {
        Self {
            problems: vec![problem.into()],
        }
    }

    /// What is wrong, one line (or TOML error message) each.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid configuration")?;
        for problem in &self.problems {
            write!(f, "\n- {problem}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ConfigError {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    version: Option<i64>,
    home: Option<String>,
    search: Option<String>,
    zoom: Option<f64>,
    keywords: Option<toml::Table>,
    #[serde(default)]
    engines: RawEngines,
    #[serde(default)]
    routing: BTreeMap<String, RawRoutes>,
    #[serde(default)]
    input: RawInput,
    keys: Option<toml::Table>,
    #[serde(default)]
    keymap: BTreeMap<String, toml::Table>,
    ui: Option<toml::Table>,
    #[serde(default)]
    chrome: BTreeMap<String, toml::Table>,
    #[serde(default)]
    downloads: RawDownloads,
    #[serde(default)]
    session: RawSession,
    #[serde(default)]
    history: RawHistory,
    #[serde(default)]
    hints: RawHints,
    /// `[commands]`, as TOML parsed it: the user's file's, once the built-in file's are split
    /// out into `bundled_commands`.
    commands: Option<toml::Table>,
    /// The built-in file's `[commands]`, which the experience's commands override.
    #[serde(skip)]
    bundled_commands: Option<toml::Table>,
    /// `[pages]`.
    #[serde(default)]
    pages: RawPages,
    /// `[tui]`, including `[tui.keys]` until that table is split out.
    #[serde(default)]
    tui: toml::Table,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawEngines {
    default: Option<String>,
    enabled: Option<Vec<String>>,
    /// `[engines.<engine>]`, by engine: the user's alone (the built-in file sets none).
    #[serde(skip)]
    settings: BTreeMap<String, toml::Table>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawDownloads {
    directory: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawSession {
    restore: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawHistory {
    remember: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawHints {
    alphabet: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawPages {
    #[serde(default)]
    terminal: RawTerminalPage,
    #[serde(default)]
    config: RawConfigPage,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawConfigPage {
    enabled: Option<bool>,
    editor: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawTerminalPage {
    enabled: Option<bool>,
    command: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawRoutes {
    schemes: Option<Vec<String>>,
    extensions: Option<Vec<String>>,
    origins: Option<Vec<String>>,
    hosts: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawInput {
    keymap: Option<String>,
    #[serde(rename = "scroll-speed")]
    scroll_speed: Option<f64>,
    #[serde(default)]
    buttons: RawButtons,
}

/// What `[input.buttons]` binds a command to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bound {
    /// A side button of the mouse.
    Button(PointerButton),
    /// A notch of the wheel with Ctrl held, up or down.
    CtrlWheel { up: bool },
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawButtons {
    back: Option<String>,
    forward: Option<String>,
    #[serde(rename = "ctrl-wheel-up")]
    ctrl_wheel_up: Option<String>,
    #[serde(rename = "ctrl-wheel-down")]
    ctrl_wheel_down: Option<String>,
}

thread_local! {
    /// `--engine`, for this process. [`Environment::starting_engine`] wins when it is set, so
    /// a test can name an override without touching this.
    static STARTING_ENGINE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Why the user's file rejected `--engine`. The executable's fallback parse of the
    /// built-in file would otherwise accept an engine that file turned off.
    static STARTING_REJECTED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The engine `sig --engine` named, or `None` to use `[engines] default`.
///
/// [`Config::parse`] applies it on top of the file, including every reload during the run.
/// An engine the build lacks, or one the configuration does not enable, is an error that
/// names the engines available. The windowed frontend retries a failed user file with the
/// built-in configuration; a rejection of a file that was otherwise valid fails that retry
/// too, so `sig` does not start on the built-in file with an engine the user turned off.
pub fn set_starting_engine(engine: Option<String>) {
    STARTING_ENGINE.with(|slot| *slot.borrow_mut() = engine);
    STARTING_REJECTED.with(|slot| slot.borrow_mut().take());
}

/// Puts the process-wide `--engine` aside so [`Config::default`] stays the built-in file.
struct HiddenStarting {
    engine: Option<String>,
    rejected: Option<String>,
}

impl HiddenStarting {
    fn hide() -> Self {
        Self {
            engine: STARTING_ENGINE.with(|slot| slot.borrow_mut().take()),
            rejected: STARTING_REJECTED.with(|slot| slot.borrow_mut().take()),
        }
    }
}

impl Drop for HiddenStarting {
    fn drop(&mut self) {
        let engine = self.engine.take();
        let rejected = self.rejected.take();
        STARTING_ENGINE.with(|slot| *slot.borrow_mut() = engine);
        STARTING_REJECTED.with(|slot| *slot.borrow_mut() = rejected);
    }
}

fn process_starting() -> Option<String> {
    STARTING_ENGINE.with(|slot| slot.borrow().clone())
}

fn take_rejection() -> Option<String> {
    STARTING_REJECTED.with(|slot| slot.borrow_mut().take())
}

fn set_rejection(message: String) {
    STARTING_REJECTED.with(|slot| *slot.borrow_mut() = Some(message));
}

impl Default for Config {
    /// The built-in configuration, for a build with no engines: so with no routing rules.
    fn default() -> Self {
        // `--engine` belongs to a real build's parse, not to this empty environment.
        let _hidden = HiddenStarting::hide();
        Self::parse(None, &Environment::default()).expect("the built-in configuration is valid")
    }
}

impl Config {
    /// Parses `user`, the text of the user's file (`None` if there is none), over
    /// [`DEFAULT_CONFIG`], for a build with what `env` lists.
    ///
    /// [`Environment::starting_engine`], or else [`set_starting_engine`], replaces
    /// `[engines] default` once the file is otherwise valid. A file that was valid except
    /// for that engine leaves a rejection: the next parse of the built-in file (`user` is
    /// `None`, and `env` names no starting engine of its own) returns it, so a fallback to
    /// the built-in configuration does not accept the engine.
    pub fn parse(user: Option<&str>, env: &Environment) -> Result<Self, ConfigError> {
        if user.is_some() || env.starting_engine.is_some() {
            take_rejection();
        } else if let Some(message) = take_rejection() {
            if process_starting().is_some() {
                return Err(ConfigError::one(message));
            }
        }
        let mut defaults: Raw = toml::from_str(DEFAULT_CONFIG).map_err(toml_error)?;
        defaults.bundled_commands = defaults.commands.take();
        let builtin_keys = take_keys(&mut defaults.tui);
        let Some(user) = user else {
            return validate(
                defaults,
                builtin_keys,
                None,
                env,
                Vec::new(),
                Vec::new(),
                UserKeyChoice::default(),
            );
        };
        let table: toml::Table = toml::from_str(user).map_err(toml_error)?;
        match table.get("version") {
            Some(toml::Value::Integer(VERSION)) => {}
            Some(other) => {
                return Err(ConfigError::one(format!(
                    "version {other} is not a configuration format this sig reads (it reads \
                     version {VERSION})"
                )))
            }
            None => {
                return Err(ConfigError::one(format!(
                    "the file needs `version = {VERSION}` at the top. Without it, it is in the \
                     format of an older sig, which this one doesn't read; `sig \
                     --default-config` prints the current format"
                )))
            }
        }
        let mut problems = Vec::new();
        let mut user = sections(table, &mut problems);
        let default = user
            .engines
            .default
            .as_deref()
            .filter(|name| is_engine_name(name));
        if let Some(engine) = default.filter(|engine| !env.engines.contains_key(*engine)) {
            let has = list(env.engines.keys().map(String::as_str));
            problems.push(format!(
                "[engines] default: this build has no engine {engine:?} (it has: {has})"
            ));
        }
        let notices = engine_notices(&user, env);
        // Before the built-in file fills these in: only a value the user's file wrote counts.
        let from_user = UserKeyChoice {
            set_default_keys: user.tui.contains_key("default-keys"),
        };
        let user_keys = take_keys(&mut user.tui);
        validate(
            merge(defaults, user),
            builtin_keys,
            user_keys,
            env,
            problems,
            notices,
            from_user,
        )
    }

    /// The page shown at startup and in new tabs: an absolute URL.
    pub fn home(&self) -> &str {
        &self.home
    }

    /// The search URL template, with `{}` where the query goes.
    pub fn search(&self) -> &str {
        &self.search
    }

    /// `zoom`: the page zoom new tabs start at and `page.zoom-reset` returns to, 0.5 to 3
    /// (1.0 is 100 %). Open tabs keep their own.
    pub fn zoom(&self) -> f64 {
        self.zoom
    }

    /// `[keywords]`: search templates by keyword, each an http(s) URL with `{}` where the query
    /// goes, or without one to open as it is.
    pub fn keywords(&self) -> &BTreeMap<String, String> {
        &self.keywords
    }

    /// The engine for http(s) URLs and whatever no rule claims.
    pub fn default_engine(&self) -> &str {
        &self.default_engine
    }

    /// `[engines.<engine>]`: what `engine` is started with. Only settings the engine honors are
    /// ever set.
    pub fn engine_settings(&self, engine: &str) -> EngineSettings {
        self.engines.get(engine).cloned().unwrap_or_default()
    }

    /// Whether `engine` may open new views.
    pub fn is_enabled(&self, engine: &str) -> bool {
        self.enabled
            .as_ref()
            .is_none_or(|enabled| enabled.iter().any(|name| name == engine))
    }

    /// The routing rules, by engine name: those of the build's engines.
    pub fn routes(&self) -> &[EngineRoutes] {
        &self.routes
    }

    /// `[input] scroll-speed`: how many times as far pages scroll as the wheel or touchpad
    /// says, 0.1 to 10.
    pub fn scroll_speed(&self) -> f64 {
        self.scroll_speed
    }

    /// The command `[input.buttons]` binds `button` to, if any: the side buttons (`Back`,
    /// `Forward`) only.
    pub fn button(&self, button: PointerButton) -> Option<&Command> {
        let mut buttons = self.buttons.iter();
        buttons
            .find(|(b, _)| *b == Bound::Button(button))
            .map(|(_, command)| command)
    }

    /// The command `[input.buttons] ctrl-wheel-up` (`up`) or `ctrl-wheel-down` binds: what one
    /// notch of the wheel with Ctrl held runs over the page, if anything.
    pub fn ctrl_wheel(&self, up: bool) -> Option<&Command> {
        let mut buttons = self.buttons.iter();
        buttons
            .find(|(b, _)| *b == Bound::CtrlWheel { up })
            .map(|(_, command)| command)
    }

    /// The chrome that draws the window: `[ui] chrome`, a chrome of the build. It is chosen
    /// when `sig` starts.
    pub fn chrome(&self) -> &str {
        &self.chrome
    }

    /// The renderer that draws the chrome: `[ui] renderer`, one of [`RENDERERS`], which this
    /// build need not have (the window then uses `auto` and says so). It is chosen when `sig`
    /// starts.
    pub fn renderer(&self) -> &str {
        &self.renderer
    }

    /// `[ui] font`: the family the chrome's text is set in, if the file names one. It need not
    /// be installed.
    pub fn font(&self) -> Option<&str> {
        self.font.as_deref()
    }

    /// `[ui] font-size`: the chrome's text size in logical pixels, 9 to 32.
    pub fn font_size(&self) -> u16 {
        self.font_size
    }

    /// `[ui.colors]`: the chrome's colors the file sets, by name, each `#rrggbb` or `#rrggbbaa`
    /// and named as the build's chrome names them.
    pub fn colors(&self) -> &BTreeMap<String, String> {
        &self.colors
    }

    /// `[chrome.<chrome>]`, which `chrome`'s check accepted; `None` if the file has none.
    pub fn chrome_settings(&self, chrome: &str) -> Option<&Table> {
        self.chrome_settings.get(chrome)
    }

    /// The interface the frontends lay out: the experience's trees with `[chrome.standard]`,
    /// `[ui.layout]` and `[tui.layout]` applied, which
    /// pass `Interface::check` ([`crate::interface`]). The line chrome (`[ui] chrome = "line"`)
    /// does not use the window's.
    pub fn interface(&self) -> &Interface {
        &self.interface
    }

    /// `[downloads] directory`: where downloads go, an absolute path (`~/` expanded with the
    /// home directory), or `None` for the desktop's download folder.
    pub fn downloads(&self) -> Option<&Path> {
        self.downloads.as_deref()
    }

    /// `[session] restore`: whether `sig` restores the saved tabs at start and saves them. Off,
    /// it starts with the home page and leaves the session file as it is.
    pub fn restore_session(&self) -> bool {
        self.restore_session
    }

    /// `[history] remember`: whether `sig` records the http and https pages the user visits, to
    /// complete addresses from, and saves them. Off, nothing is recorded, what was loaded is
    /// dropped, and the history file is left as it is (`history.clear` still empties it).
    pub fn remember_history(&self) -> bool {
        self.remember_history
    }

    /// `[hints] alphabet`: the characters link hints' labels are made of
    /// ([`crate::hints::labels`]).
    pub fn hint_alphabet(&self) -> &[char] {
        &self.hint_alphabet
    }

    /// `[tui]`: the terminal's settings. The windowed frontend accepts them and does not use
    /// them.
    pub fn tui(&self) -> &TuiConfig {
        &self.tui
    }

    /// `[input] keymap`: what the keys start from: `example` (the experience, the default) or
    /// `bindings` (no experience at all).
    pub fn keymap_name(&self) -> &str {
        &self.keymap
    }

    /// The keys the key engine runs: the starting point `[input] keymap` names, with
    /// `[keys]` and `[tui.keys]` applied over it.
    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    /// What the command `name` of the configuration's own runs, if there is one.
    pub fn command(&self, name: &str) -> Option<&Definition> {
        self.commands.get(name)
    }

    /// Every command of the configuration's own, by name: the built-in file's `[commands]`,
    /// the experience's over them ([`Environment::commands`]), the user's file's over both.
    pub fn commands(&self) -> &BTreeMap<String, Definition> {
        &self.commands
    }

    /// The configuration's own commands as a parser knows them ([`CommandSet::with_custom_commands`]).
    pub fn custom_commands(&self) -> Vec<CustomCommand> {
        descriptors(&self.commands)
    }

    /// `[pages]`: the internal pages' settings.
    pub fn pages(&self) -> &PagesConfig {
        &self.pages
    }

    /// The internal pages of the build this configuration was checked for, by name
    /// (`help` for `sig://help`): what routing opens in the wasm engine.
    pub fn internal_pages(&self) -> &[String] {
        &self.internal_pages
    }

    /// What the user should know about the file although it is valid: tables for keymaps,
    /// chromes and engines this build doesn't have, and key tables no keymap reads. One line
    /// each.
    pub fn notices(&self) -> &[String] {
        &self.notices
    }
}

fn toml_error(error: toml::de::Error) -> ConfigError {
    ConfigError::one(error.to_string().trim_end())
}

/// Reads each part of the user's file on its own, so that a misspelt or mistyped key in one
/// doesn't hide the problems of the others. A part with such a problem is reported and keeps
/// its default.
fn sections(mut table: toml::Table, problems: &mut Vec<String>) -> Raw {
    fn section<T: DeserializeOwned>(
        table: &mut toml::Table,
        key: &str,
        problems: &mut Vec<String>,
    ) -> Option<T> {
        let value = table.remove(key)?;
        let name = match value.is_table() {
            true => format!("[{key}]"),
            false => key.to_owned(),
        };
        let error = |error: toml::de::Error| {
            problems.push(format!("{name}: {}", error.to_string().trim_end()));
        };
        value.try_into().map_err(error).ok()
    }
    // The tables the core hands on are taken as TOML parsed them, not through serde, which
    // turns dates into strings.
    fn user_table(
        table: &mut toml::Table,
        key: &str,
        problems: &mut Vec<String>,
    ) -> Option<toml::Table> {
        match table.remove(key)? {
            toml::Value::Table(table) => Some(table),
            other => {
                problems.push(format!("{key}: expected a [{key}] table, not {other}"));
                None
            }
        }
    }
    fn user_tables(
        table: &mut toml::Table,
        key: &str,
        problems: &mut Vec<String>,
    ) -> BTreeMap<String, toml::Table> {
        let tables = user_table(table, key, problems).unwrap_or_default();
        let mut found = BTreeMap::new();
        for (name, value) in tables {
            match value {
                toml::Value::Table(table) => _ = found.insert(name, table),
                other => problems.push(format!(
                    "[{key}] {name}: expected a [{key}.{name}] table, not {other}"
                )),
            }
        }
        found
    }
    // `[engines]`'s own keys, and its tables, `[engines.<engine>]`, apart.
    fn engines(table: &mut toml::Table, problems: &mut Vec<String>) -> RawEngines {
        let Some(mut engines) = user_table(table, "engines", problems) else {
            return RawEngines::default();
        };
        let names: Vec<String> = engines
            .iter()
            .filter(|(_, value)| value.is_table())
            .map(|(name, _)| name.clone())
            .collect();
        let mut settings = BTreeMap::new();
        for name in names {
            if let Some(toml::Value::Table(table)) = engines.remove(&name) {
                settings.insert(name, table);
            }
        }
        let raw = toml::Value::Table(engines).try_into().map_err(|e| {
            problems.push(format!("[engines]: {}", e.to_string().trim_end()));
        });
        RawEngines {
            settings,
            ..raw.unwrap_or_default()
        }
    }
    table.remove("version");
    let raw = Raw {
        version: Some(VERSION),
        home: section(&mut table, "home", problems),
        search: section(&mut table, "search", problems),
        zoom: section(&mut table, "zoom", problems),
        keywords: user_table(&mut table, "keywords", problems),
        engines: engines(&mut table, problems),
        routing: section(&mut table, "routing", problems).unwrap_or_default(),
        input: section(&mut table, "input", problems).unwrap_or_default(),
        keys: user_table(&mut table, "keys", problems),
        keymap: user_tables(&mut table, "keymap", problems),
        ui: user_table(&mut table, "ui", problems),
        chrome: user_tables(&mut table, "chrome", problems),
        downloads: section(&mut table, "downloads", problems).unwrap_or_default(),
        session: section(&mut table, "session", problems).unwrap_or_default(),
        history: section(&mut table, "history", problems).unwrap_or_default(),
        hints: section(&mut table, "hints", problems).unwrap_or_default(),
        commands: user_table(&mut table, "commands", problems),
        bundled_commands: None,
        pages: section(&mut table, "pages", problems).unwrap_or_default(),
        tui: user_table(&mut table, "tui", problems).unwrap_or_default(),
    };
    for key in table.keys() {
        problems.push(match key.as_str() {
            "default_engine" => "default_engine: it is `default` in [engines] now".into(),
            _ => format!("unknown key `{key}`"),
        });
    }
    raw
}

/// `user`'s settings over `defaults`. `[keywords]`, `[keys]`, `[keymap.*]`, `[ui]` and
/// `[chrome.*]` are the user's alone, and so is `[engines.*]`, which the built-in file can't
/// hold. `[commands]`, `[pages]` and `[tui]` merge key by key; `[tui.keys]` was split out of both tables first, because
/// the user's is a layer of its own over `[keys]`, not a field of `[tui]`.
fn merge(defaults: Raw, user: Raw) -> Raw {
    let mut routing = defaults.routing;
    for (engine, user) in user.routing {
        match routing.entry(engine) {
            Entry::Vacant(entry) => _ = entry.insert(user),
            Entry::Occupied(mut entry) => {
                let base = entry.get_mut();
                base.schemes = user.schemes.or(base.schemes.take());
                base.extensions = user.extensions.or(base.extensions.take());
                base.origins = user.origins.or(base.origins.take());
                base.hosts = user.hosts.or(base.hosts.take());
            }
        }
    }
    Raw {
        version: user.version,
        home: user.home.or(defaults.home),
        search: user.search.or(defaults.search),
        zoom: user.zoom.or(defaults.zoom),
        keywords: user.keywords,
        engines: RawEngines {
            default: user.engines.default.or(defaults.engines.default),
            enabled: user.engines.enabled.or(defaults.engines.enabled),
            settings: user.engines.settings,
        },
        routing,
        input: RawInput {
            keymap: user.input.keymap.or(defaults.input.keymap),
            scroll_speed: user.input.scroll_speed.or(defaults.input.scroll_speed),
            buttons: RawButtons {
                back: user.input.buttons.back.or(defaults.input.buttons.back),
                forward: user
                    .input
                    .buttons
                    .forward
                    .or(defaults.input.buttons.forward),
                ctrl_wheel_up: user
                    .input
                    .buttons
                    .ctrl_wheel_up
                    .or(defaults.input.buttons.ctrl_wheel_up),
                ctrl_wheel_down: user
                    .input
                    .buttons
                    .ctrl_wheel_down
                    .or(defaults.input.buttons.ctrl_wheel_down),
            },
        },
        keys: user.keys,
        keymap: user.keymap,
        ui: user.ui,
        chrome: user.chrome,
        downloads: RawDownloads {
            directory: user.downloads.directory.or(defaults.downloads.directory),
        },
        session: RawSession {
            restore: user.session.restore.or(defaults.session.restore),
        },
        history: RawHistory {
            remember: user.history.remember.or(defaults.history.remember),
        },
        hints: RawHints {
            alphabet: user.hints.alphabet.or(defaults.hints.alphabet),
        },
        commands: user.commands,
        bundled_commands: defaults.bundled_commands,
        pages: RawPages {
            terminal: RawTerminalPage {
                enabled: user
                    .pages
                    .terminal
                    .enabled
                    .or(defaults.pages.terminal.enabled),
                command: user
                    .pages
                    .terminal
                    .command
                    .or(defaults.pages.terminal.command),
            },
            config: RawConfigPage {
                enabled: user.pages.config.enabled.or(defaults.pages.config.enabled),
                editor: user.pages.config.editor.or(defaults.pages.config.editor),
            },
        },
        tui: merge_table(defaults.tui, user.tui),
    }
}

/// `user`'s keys over `base`'s. A key the user sets replaces the default; the rest stay.
fn merge_table(mut base: toml::Table, user: toml::Table) -> toml::Table {
    for (key, value) in user {
        base.insert(key, value);
    }
    base
}

/// Removes `[tui.keys]` from `tui` when it is a table. Anything else stays, so [`check_tui`]
/// can say it is not a table.
fn take_keys(tui: &mut toml::Table) -> Option<toml::Table> {
    match tui.remove("keys") {
        Some(toml::Value::Table(keys)) => Some(keys),
        Some(other) => {
            tui.insert("keys".into(), other);
            None
        }
        None => None,
    }
}

/// Notices about the engines the user's file names that the build doesn't have.
fn engine_notices(user: &Raw, env: &Environment) -> Vec<String> {
    let has = list(env.engines.keys().map(String::as_str));
    let missing = |engine: &&String| !env.engines.contains_key(engine.as_str());
    let table = |kind: &str, engine: &String| {
        format!("[{kind}.{engine}] is for an engine this build doesn't have (it has: {has})")
    };
    let settings = user.engines.settings.keys().filter(missing);
    let settings = settings.map(|engine| table("engines", engine));
    let routes = user.routing.keys().filter(missing);
    let routes =
        routes.map(|engine| format!("{}; its rules are not used", table("routing", engine)));
    let enabled = user.engines.enabled.iter().flatten().filter(missing);
    let enabled = enabled.map(|engine| {
        format!("[engines] enabled: this build has no engine {engine:?} (it has: {has})")
    });
    settings.chain(routes).chain(enabled).collect()
}

/// What the user's file said about keys, captured before the built-in file fills it in.
#[derive(Default)]
struct UserKeyChoice {
    /// Whether the user's file sets `[tui] default-keys`.
    set_default_keys: bool,
}

/// Checks everything in `raw` and turns it into a [`Config`] for a build with what `env`
/// lists, unless it or reading it (`problems`) found a problem. `builtin_keys` is the default
/// file's `[tui.keys]`, checked and not installed. `user_tui_keys` is the user's, when they
/// wrote one. `from_user` is what that file said about `[tui] default-keys`.
fn validate(
    raw: Raw,
    builtin_keys: Option<toml::Table>,
    user_tui_keys: Option<toml::Table>,
    env: &Environment,
    mut problems: Vec<String>,
    mut notices: Vec<String>,
    from_user: UserKeyChoice,
) -> Result<Config, ConfigError> {
    let home = raw.home.unwrap_or_default();
    if let Err(error) = url::Url::parse(&home) {
        problems.push(format!("home: {home:?} is not a URL ({error})"));
    }
    let search = raw.search.unwrap_or_default();
    if !search.contains("{}") {
        problems.push(format!("search: {search:?} has no {{}} for the query"));
    } else if !is_web_template(&search) {
        problems.push(format!("search: {search:?} is not an http(s) URL"));
    }
    let zoom = raw.zoom.unwrap_or(1.0);
    let (least, most) = (ZOOM_STEPS[0], ZOOM_STEPS[ZOOM_STEPS.len() - 1]);
    if !(f64::from(least) / 100.0..=f64::from(most) / 100.0).contains(&zoom) {
        problems.push(format!(
            "zoom: expected a number from {} to {}, not {zoom}",
            f64::from(least) / 100.0,
            f64::from(most) / 100.0
        ));
    }
    let keywords = check_keywords(raw.keywords.unwrap_or_default(), &mut problems);

    let default_engine = raw.engines.default.unwrap_or_default();
    check_name("[engines] default", &default_engine, &mut problems);
    if let Some(enabled) = &raw.engines.enabled {
        for (i, name) in enabled.iter().enumerate() {
            check_name("[engines] enabled", name, &mut problems);
            if enabled[..i].contains(name) {
                problems.push(format!("[engines] enabled: {name:?} is listed twice"));
            }
        }
        if !enabled.contains(&default_engine) {
            problems.push(format!(
                "[engines] enabled: the default engine {default_engine:?} must be enabled"
            ));
        }
    }
    let engines = check_engines(raw.engines.settings, env, &mut problems);

    let mut routes = Vec::new();
    // Who claimed each scheme, extension and host pattern, to find the ones claimed twice.
    let mut schemes = BTreeMap::new();
    let mut extensions = BTreeMap::new();
    let mut hosts = BTreeMap::new();
    for (engine, raw) in raw.routing {
        let section = format!("[routing.{engine}]");
        check_name(&section, &engine, &mut problems);
        let lower = |list: Option<Vec<String>>| {
            list.unwrap_or_default()
                .into_iter()
                .map(|item| item.trim().to_lowercase())
                .collect::<Vec<_>>()
        };
        let route = EngineRoutes {
            schemes: lower(raw.schemes),
            extensions: lower(raw.extensions)
                .into_iter()
                .map(|e| e.trim_start_matches('.').to_owned())
                .collect(),
            origins: raw
                .origins
                .unwrap_or_default()
                .iter()
                .filter_map(|origin| match web_origin(origin) {
                    Ok(origin) => Some(origin),
                    Err(error) => {
                        problems.push(format!("{section} origins: {error}"));
                        None
                    }
                })
                .collect(),
            hosts: raw
                .hosts
                .unwrap_or_default()
                .iter()
                .filter_map(|pattern| match host_pattern(pattern) {
                    Ok(pattern) => Some(pattern),
                    Err(error) => {
                        problems.push(format!("{section} hosts: {error}"));
                        None
                    }
                })
                .collect(),
            engine,
        };
        for pattern in &route.hosts {
            claim(&mut hosts, "host", pattern, &route.engine, &mut problems);
        }
        for scheme in &route.schemes {
            if FIXED_SCHEMES.contains(&scheme.as_str()) {
                problems.push(format!(
                    "{section} schemes: {scheme:?} can't be routed (sig, http, https and file \
                     have fixed rules)"
                ));
            } else if !is_scheme(scheme) {
                problems.push(format!("{section} schemes: {scheme:?} is not a URL scheme"));
            }
            claim(&mut schemes, "scheme", scheme, &route.engine, &mut problems);
        }
        for extension in &route.extensions {
            let valid = !extension.is_empty()
                && extension
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '-' || c == '_');
            if !valid {
                problems.push(format!(
                    "{section} extensions: {extension:?} is not a file extension"
                ));
            }
            claim(
                &mut extensions,
                "extension",
                extension,
                &route.engine,
                &mut problems,
            );
        }
        if !route.origins.is_empty() && route.extensions.is_empty() {
            problems.push(format!(
                "{section} origins: they need `extensions`, the files they open"
            ));
        }
        // An engine the build lacks opens nothing: what its rules claim goes where it would
        // without them, typed or clicked alike.
        if env.engines.contains_key(&route.engine) {
            routes.push(route);
        }
    }

    let mut ui_table = raw.ui.unwrap_or_default();
    let ui_layout = layout_table(ui_table.remove("layout"), "[ui.layout]", &mut problems);
    let mut tui_table = raw.tui;
    let tui_layout = layout_table(tui_table.remove("layout"), "[tui.layout]", &mut problems);
    let ui = check_ui(ui_table, env, &mut problems);
    let tui = check_tui(tui_table, &mut problems);
    if from_user.set_default_keys {
        notices.push(
            "[tui] default-keys has no effect since 0.10: the terminal's default keys are the \
             example configuration's"
                .into(),
        );
    }
    // `[keys]` and the buttons use the running frontend's chrome. `[tui.keys]` is the
    // terminal's in either frontend, so it is checked against the terminal chrome. Both may
    // bind the commands `[commands]` defines, which run built-in ones only.
    // Provenance (decision of 1.2.0, customization-2026-11-29.md D): the built-in file's
    // `[commands]` < the experience's < the user's file's, by name, arity included.
    let builtin = running_commands(env, &ui.chrome);
    let bundled = check_commands(
        raw.bundled_commands.unwrap_or_default(),
        &builtin,
        &mut problems,
    );
    let user_commands = check_commands(raw.commands.unwrap_or_default(), &builtin, &mut problems);
    let mut custom: BTreeMap<String, Definition> = (bundled.into_iter())
        .map(|(name, run)| (name, Definition::Alias(run)))
        .collect();
    custom.extend(env.commands.clone());
    custom.extend((user_commands.into_iter()).map(|(name, run)| (name, Definition::Alias(run))));
    let known = descriptors(&custom);
    let commands = running_commands(env, &ui.chrome).with_custom_commands(&known);
    let terminal =
        CommandSet::new("terminal", TERMINAL_CHROME_COMMANDS).with_custom_commands(&known);
    // The built-in file no longer ships a key table. One that appears is still checked, and
    // not installed: the experience owns the default keys.
    let _ = read_keys(builtin_keys, &terminal, &mut problems);
    let user_tui_keys = read_keys(user_tui_keys, &terminal, &mut problems);
    let chrome_settings = check_chromes(raw.chrome, env, &mut problems, &mut notices);
    // Whatever `[ui] chrome` names: the chrome changes at the next start, and the standard one
    // may be running until then; it alone reads the window's tree.
    let standard = chrome_settings.get("standard");
    let interface = crate::interface::configure(
        &env.interface,
        standard,
        ui_layout.as_ref(),
        tui_layout.as_ref(),
        &mut problems,
    );
    let scroll_speed = raw.input.scroll_speed.unwrap_or(1.0);
    if !(0.1..=10.0).contains(&scroll_speed) {
        problems.push(format!(
            "[input] scroll-speed: expected a number from 0.1 to 10, not {scroll_speed}"
        ));
    }
    let buttons = [
        (
            Bound::Button(PointerButton::Back),
            "back",
            raw.input.buttons.back,
        ),
        (
            Bound::Button(PointerButton::Forward),
            "forward",
            raw.input.buttons.forward,
        ),
        (
            Bound::CtrlWheel { up: true },
            "ctrl-wheel-up",
            raw.input.buttons.ctrl_wheel_up,
        ),
        (
            Bound::CtrlWheel { up: false },
            "ctrl-wheel-down",
            raw.input.buttons.ctrl_wheel_down,
        ),
    ];
    let buttons: Vec<(Bound, &str, Command)> = buttons
        .into_iter()
        .filter_map(|(button, name, text)| {
            let text = text.filter(|text| !text.trim().is_empty())?;
            let command = commands.parse(&text).map_err(|e| {
                problems.push(format!("[input.buttons] {name} = {text:?}: {e}"));
            });
            Some((button, name, command.ok()?))
        })
        .collect();
    let key_tables = KeyTables {
        selected: raw.input.keymap,
        keys: raw.keys,
        tables: raw.keymap,
    };
    let (keymap, keys) =
        key_tables.check(env, &commands, user_tui_keys, &mut problems, &mut notices);
    // Every `input.mode` written in the configuration names a mode of the keys it ends with: the
    // key tables' were checked with them (`Keys::check`), and so are the commands of
    // `[commands]`, used or not, and the buttons'.
    let missing_mode = |command: &Command| match command {
        Command::InputMode(name) if keys.mode(name).is_none() => Some(name.clone()),
        _ => None,
    };
    for (alias, definition) in &custom {
        let Definition::Alias(run) = definition else {
            continue;
        };
        for command in run {
            if let Some(mode) = missing_mode(command) {
                problems.push(format!(
                    "[commands] {alias} runs {command}, but there is no mode {mode:?}"
                ));
            }
        }
    }
    for (_, name, command) in &buttons {
        if let Some(mode) = missing_mode(command) {
            problems.push(format!(
                "[input.buttons] {name} = \"{command}\": there is no mode {mode:?}"
            ));
        }
    }
    let buttons = buttons
        .into_iter()
        .map(|(button, _, command)| (button, command))
        .collect();
    notices.extend(env.notices.iter().cloned());
    let pages = PagesConfig {
        terminal: raw.pages.terminal.enabled.unwrap_or(false),
        terminal_command: raw.pages.terminal.command.filter(|command| {
            let fits = !command.trim().is_empty() && command.len() <= 4096;
            if !fits {
                problems.push(format!(
                    "[pages.terminal] command: expected a program, at most 4096 bytes, not \
                     {command:?}"
                ));
            }
            fits
        }),
        config: raw.pages.config.enabled.unwrap_or(true),
        editor: raw.pages.config.editor.filter(|editor| {
            let fits = !editor.trim().is_empty() && editor.len() <= 4096;
            if !fits {
                problems.push(format!(
                    "[pages.config] editor: expected a program, at most 4096 bytes, not {editor:?}"
                ));
            }
            fits
        }),
    };
    let hint_alphabet = crate::hints::alphabet(
        raw.hints
            .alphabet
            .as_deref()
            .unwrap_or(crate::hints::DEFAULT_ALPHABET),
    )
    .unwrap_or_else(|problem| {
        problems.push(problem);
        Vec::new()
    });
    let downloads = raw.downloads.directory.and_then(|directory| {
        directory_path(&directory, env.home_dir.as_deref())
            .map_err(|e| problems.push(format!("[downloads] directory: {e}")))
            .ok()
    });

    if !problems.is_empty() {
        return Err(ConfigError { problems });
    }
    let mut config = Config {
        home,
        search,
        zoom,
        keywords,
        default_engine,
        enabled: raw.engines.enabled,
        engines,
        routes,
        keymap,
        keys,
        scroll_speed,
        buttons,
        chrome: ui.chrome,
        renderer: ui.renderer,
        font: ui.font,
        font_size: ui.font_size,
        colors: ui.colors,
        chrome_settings,
        interface,
        downloads,
        restore_session: raw.session.restore.unwrap_or(true),
        remember_history: raw.history.remember.unwrap_or(true),
        hint_alphabet,
        tui,
        commands: custom,
        pages,
        internal_pages: env.pages.keys().cloned().collect(),
        notices,
    };
    if let Err(problem) = apply_starting_engine(&mut config, env) {
        return Err(ConfigError::one(problem));
    }
    Ok(config)
}

/// The engine this run starts with, and whether it came from [`set_starting_engine`] rather
/// than [`Environment::starting_engine`].
fn starting_override(env: &Environment) -> Option<(String, bool)> {
    if let Some(name) = env.starting_engine.clone() {
        return Some((name, false));
    }
    process_starting().map(|name| (name, true))
}

/// Sets `config`'s default engine to the run's override. A name the build lacks, or one
/// `config` does not enable, is the error, and names the engines that can be chosen.
fn apply_starting_engine(config: &mut Config, env: &Environment) -> Result<(), String> {
    let Some((name, from_process)) = starting_override(env) else {
        return Ok(());
    };
    let available = list(
        env.engines
            .keys()
            .map(String::as_str)
            .filter(|engine| config.is_enabled(engine)),
    );
    let problem = if !env.engines.contains_key(&name) {
        Some(format!(
            "--engine {name:?}: this build has no engine {name:?} (available: {available})"
        ))
    } else if !config.is_enabled(&name) {
        Some(format!(
            "--engine {name:?}: the {name} engine is not enabled (available: {available})"
        ))
    } else {
        None
    };
    match problem {
        None => {
            config.default_engine = name;
            if from_process {
                take_rejection();
            }
            Ok(())
        }
        Some(problem) => {
            if from_process {
                set_rejection(problem.clone());
            }
            Err(problem)
        }
    }
}

/// `[commands]`: each name 1 to 32 lower-case letters, digits and dashes with no dot, and not
/// an area of the built-in commands ([`sighurt_api::commands::is_custom_name`]); each value a
/// built-in command, or a list of one to [`MAX_COMMAND_STEPS`], parsed with `builtin`, which
/// names no command of `[commands]` (so none runs another: there is no recursion). At most
/// [`MAX_COMMANDS`].
fn check_commands(
    table: toml::Table,
    builtin: &CommandSet<'_>,
    problems: &mut Vec<String>,
) -> BTreeMap<String, Vec<Command>> {
    if table.len() > MAX_COMMANDS {
        problems.push(format!(
            "[commands]: at most {MAX_COMMANDS} commands, not {}",
            table.len()
        ));
    }
    let mut commands = BTreeMap::new();
    for (name, value) in table.into_iter().take(MAX_COMMANDS) {
        if !sighurt_api::commands::is_custom_name(&name) {
            problems.push(format!(
                "[commands] {name:?}: a command's name is 1 to 32 lower-case letters, digits and \
                 dashes, with no dot, and not {}",
                sighurt_api::commands::AREAS.join(", ")
            ));
            continue;
        }
        let texts: Vec<Option<String>> = match value {
            toml::Value::String(text) => vec![Some(text)],
            toml::Value::Array(list) if (1..=MAX_COMMAND_STEPS).contains(&list.len()) => list
                .into_iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect(),
            _ => vec![None],
        };
        if texts.iter().any(Option::is_none) {
            problems.push(format!(
                "[commands] {name}: expected a command in quotes, or a list of 1 to \
                 {MAX_COMMAND_STEPS}"
            ));
            continue;
        }
        let mut parsed = Vec::new();
        for text in texts.into_iter().flatten() {
            match builtin.parse(&text) {
                Ok(command) => parsed.push(command),
                Err(error) => problems.push(format!(
                    "[commands] {name} = {text:?}: {error} (a command of [commands] runs \
                     built-in commands)"
                )),
            }
        }
        commands.insert(name, parsed);
    }
    commands
}

/// The configuration's own commands as a parser knows them: an alias takes no argument, a
/// computed command one.
fn descriptors(commands: &BTreeMap<String, Definition>) -> Vec<CustomCommand> {
    (commands.iter())
        .map(|(name, definition)| CustomCommand {
            name: name.clone(),
            argument: definition.takes_argument(),
        })
        .collect()
}

/// The commands `[keys]` and `[input.buttons]` may bind for the frontend that is running.
fn running_commands<'a>(env: &'a Environment, chrome: &'a str) -> CommandSet<'a> {
    match env.frontend {
        Frontend::Terminal => CommandSet::new("terminal", TERMINAL_CHROME_COMMANDS),
        Frontend::Gui => {
            let found = env
                .chromes
                .iter()
                .find(|candidate| candidate.name == chrome);
            CommandSet::new(chrome, found.map_or(&[], |chrome| chrome.commands))
        }
    }
}

/// `[tui.keys]` read, against the terminal chrome, as bindings for the terminal only. An
/// absent table is empty.
fn read_keys(
    table: Option<toml::Table>,
    commands: &CommandSet<'_>,
    problems: &mut Vec<String>,
) -> keys::Tables {
    let settings = settings(table.unwrap_or_default(), "[tui.keys]", problems);
    let terminal = Some(KeyFrontend::Terminal);
    keys::Tables::from_table(&settings, "tui.keys", commands, terminal, problems)
}

/// `[tui]`, key by key, so one bad value does not hide the others. A bad value keeps the
/// default and is reported; any problem rejects the whole configuration.
fn check_tui(table: toml::Table, problems: &mut Vec<String>) -> TuiConfig {
    let mut checked = TuiConfig::default();
    for (key, value) in table {
        match key.as_str() {
            "mode" => match value.as_str() {
                Some("auto") => checked.mode = TuiMode::Auto,
                Some("text") => checked.mode = TuiMode::Text,
                Some("graphics") => checked.mode = TuiMode::Graphics,
                _ => problems.push(format!(
                    "[tui] mode: expected \"auto\", \"text\" or \"graphics\", not {value}"
                )),
            },
            "graphics" => match value.as_str() {
                Some("auto") => checked.graphics = GraphicsProtocol::Auto,
                Some("kitty") => checked.graphics = GraphicsProtocol::Kitty,
                Some("sixel") => checked.graphics = GraphicsProtocol::Sixel,
                Some("none") => checked.graphics = GraphicsProtocol::None,
                _ => problems.push(format!(
                    "[tui] graphics: expected \"auto\", \"kitty\", \"sixel\" or \"none\", not \
                     {value}"
                )),
            },
            "fps" => match value.as_integer() {
                Some(fps @ 1..=60) => checked.fps = fps as u32,
                _ => problems.push(format!(
                    "[tui] fps: expected a whole number from 1 to 60, not {value}"
                )),
            },
            "input-fps" => match value.as_integer() {
                Some(fps @ 1..=60) => checked.input_fps = fps as u32,
                _ => problems.push(format!(
                    "[tui] input-fps: expected a whole number from 1 to 60, not {value}"
                )),
            },
            "mouse" => match value.as_bool() {
                Some(mouse) => checked.mouse = mouse,
                None => problems.push(format!("[tui] mouse: expected true or false, not {value}")),
            },
            "default-keys" => match value.as_bool() {
                Some(enabled) => checked.default_keys = enabled,
                None => problems.push(format!(
                    "[tui] default-keys: expected true or false, not {value}"
                )),
            },
            "keys" => problems.push(format!(
                "[tui] keys: expected a [tui.keys] table, not {value}"
            )),
            other => problems.push(format!(
                "[tui] {other}: unknown key ([tui] has mode, graphics, fps, input-fps, mouse, \
                 default-keys, [tui.keys] and [tui.layout])"
            )),
        }
    }
    checked
}

/// Whether `template`, with `{}` filled in, is an http(s) URL.
fn is_web_template(template: &str) -> bool {
    let example = template.replace("{}", "sighurt");
    url::Url::parse(&example).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

/// `[keywords]`: names of 1 to 32 lower-case letters, digits and dashes (so never a host name
/// or a URL), but not `localhost`, each an http(s) URL template.
fn check_keywords(table: toml::Table, problems: &mut Vec<String>) -> BTreeMap<String, String> {
    let mut keywords = BTreeMap::new();
    for (name, value) in table {
        let word = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if !(1..=32).contains(&name.len()) || !name.chars().all(word) || name == "localhost" {
            problems.push(format!(
                "[keywords] {name:?}: a keyword is 1 to 32 lower-case letters, digits and dashes, \
                 and not localhost"
            ));
            continue;
        }
        match value.as_str() {
            Some(template) if is_web_template(template) => {
                keywords.insert(name, template.to_owned());
            }
            _ => problems.push(format!(
                "[keywords] {name}: expected an http(s) URL, with {{}} where the query goes, not \
                 {value}"
            )),
        }
    }
    keywords
}

/// `[engines.<engine>]` of each engine: the settings of [`ENGINE_SETTINGS`] that the build says
/// the engine honors, and for what an old file kept there, where it went. A table for an engine
/// the build doesn't have is checked for its form only; it gets a notice ([`engine_notices`]).
fn check_engines(
    tables: BTreeMap<String, toml::Table>,
    env: &Environment,
    problems: &mut Vec<String>,
) -> BTreeMap<String, EngineSettings> {
    let names = list(ENGINE_SETTING_NAMES.iter().copied());
    let mut checked = BTreeMap::new();
    for (engine, table) in tables {
        let section = format!("[engines.{engine}]");
        check_name(&section, &engine, problems);
        let honors = env
            .engine_settings
            .get(&engine)
            .copied()
            .unwrap_or_default();
        let in_build = env.engines.contains_key(&engine);
        let mut settings = EngineSettings::default();
        for (key, value) in &table {
            if key == "preferences" {
                read_preferences(
                    &section,
                    &engine,
                    in_build,
                    honors,
                    value,
                    &mut settings,
                    problems,
                );
                continue;
            }
            let setting = ENGINE_SETTINGS.iter().find(|(name, _)| name == key);
            let problem = match (setting, key.as_str()) {
                (Some(_), _) if in_build && !honors.contains(&key.as_str()) => format!(
                    "the {engine} engine can't honor it (it honors: {})",
                    list(honors.iter().copied())
                ),
                (Some((_, read)), _) => match read(value, &mut settings) {
                    Ok(()) => continue,
                    Err(problem) => problem,
                },
                // What a file of the GPUI-based sig kept here.
                (None, "command") => {
                    "engines are compiled into sig now, so there is no command to run".into()
                }
                (None, "schemes" | "extensions") => format!("they are in [routing.{engine}] now"),
                (None, "mime") => format!(
                    "there is no MIME probe any more; use [routing.{engine}] extensions and \
                     origins"
                ),
                (None, _) => format!("unknown key (an engine's settings are {names})"),
            };
            problems.push(format!("{section} {key}: {problem}"));
        }
        checked.insert(engine, settings);
    }
    checked
}

/// `[engines.<engine>.preferences]`: Servo 0.7 preference names and values. One bad preference
/// is one error. A table for an engine the build lacks is still checked, like the other
/// settings; what an engine of the build does not honor is an error and is not read further.
fn read_preferences(
    section: &str,
    engine: &str,
    in_build: bool,
    honors: &[&str],
    value: &toml::Value,
    settings: &mut EngineSettings,
    problems: &mut Vec<String>,
) {
    if in_build && !honors.contains(&"preferences") {
        problems.push(format!(
            "{section} preferences: the {engine} engine can't honor it (it honors: {})",
            list(honors.iter().copied())
        ));
        return;
    }
    let Some(table) = value.as_table() else {
        problems.push(format!(
            "{section} preferences: expected a [preferences] table, not {value}"
        ));
        return;
    };
    let mut prefs = BTreeMap::new();
    let mut found = Vec::new();
    for (name, pref) in table {
        match parse_preference(name, pref) {
            Ok(parsed) => {
                prefs.insert(name.clone(), parsed);
            }
            Err(problem) => found.push(format!("[engines.{engine}.preferences] {problem}")),
        }
    }
    if found.is_empty() {
        settings.preferences = prefs;
    } else {
        problems.extend(found);
    }
}

/// One Servo preference. The name and the value's type are Servo 0.7's `Preferences` fields
/// ([`servo_prefs`], regenerated from `prefs.rs` when Servo is upgraded).
fn parse_preference(name: &str, value: &toml::Value) -> Result<ServoPrefValue, String> {
    let kind = servo_prefs::kind_of(name).ok_or_else(|| {
        format!(
            "{name}: unknown Servo preference (names are the fields of Servo 0.7's Preferences)"
        )
    })?;
    match kind {
        servo_prefs::ServoPrefKind::Bool => match value.as_bool() {
            Some(flag) => Ok(ServoPrefValue::Bool(flag)),
            None => Err(format!("{name}: expected true or false, not {value}")),
        },
        servo_prefs::ServoPrefKind::Int => match value.as_integer() {
            Some(number) => Ok(ServoPrefValue::Int(number)),
            None => Err(format!("{name}: expected an integer, not {value}")),
        },
        servo_prefs::ServoPrefKind::Uint => match value.as_integer() {
            Some(number) if number >= 0 => Ok(ServoPrefValue::Uint(number as u64)),
            _ => Err(format!(
                "{name}: expected an integer from 0 up, not {value}"
            )),
        },
        servo_prefs::ServoPrefKind::String => match value.as_str() {
            Some(text) => Ok(ServoPrefValue::String(text.to_owned())),
            None => Err(format!("{name}: expected a string, not {value}")),
        },
        servo_prefs::ServoPrefKind::Rgba => parse_rgba(name, value),
    }
}

/// `shell_background_color_rgba`: four numbers. An integer is that number exactly.
fn parse_rgba(name: &str, value: &toml::Value) -> Result<ServoPrefValue, String> {
    let bad = || format!("{name}: expected an array of 4 numbers, not {value}");
    let Some(values) = value.as_array() else {
        return Err(bad());
    };
    if values.len() != 4 {
        return Err(bad());
    }
    let mut rgba = [0.0; 4];
    for (index, item) in values.iter().enumerate() {
        rgba[index] = match item {
            toml::Value::Float(number) => *number,
            toml::Value::Integer(number) => *number as f64,
            _ => return Err(bad()),
        };
    }
    Ok(ServoPrefValue::Rgba(rgba))
}

/// `[downloads] directory` as a path: absolute, or `~/…` in `home`.
fn directory_path(text: &str, home: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(rest) = text.strip_prefix("~/") {
        return home
            .map(|home| home.join(rest))
            .ok_or_else(|| format!("{text:?} is in the home directory, which sig doesn't know"));
    }
    match Path::new(text).is_absolute() {
        true => Ok(text.into()),
        false => Err(format!(
            "{text:?} is not an absolute path or one starting with ~/"
        )),
    }
}

/// `names`, comma-separated, or "none".
fn list<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<_> = names.collect();
    match names.is_empty() {
        true => "none".into(),
        false => names.join(", "),
    }
}

/// `table` as settings for the implementation it belongs to. A date anywhere in it is a
/// problem: settings have no dates.
pub(crate) fn settings(table: toml::Table, section: &str, problems: &mut Vec<String>) -> Table {
    fn convert(value: toml::Value) -> Option<Value> {
        Some(match value {
            toml::Value::String(text) => Value::String(text),
            toml::Value::Integer(number) => Value::Integer(number),
            toml::Value::Float(number) => Value::Float(number),
            toml::Value::Boolean(boolean) => Value::Boolean(boolean),
            toml::Value::Datetime(_) => return None,
            toml::Value::Array(values) => {
                Value::Array(values.into_iter().map(convert).collect::<Option<_>>()?)
            }
            toml::Value::Table(table) => Value::Table(
                table
                    .into_iter()
                    .map(|(key, value)| Some((key, convert(value)?)))
                    .collect::<Option<_>>()?,
            ),
        })
    }
    let mut settings = Table::new();
    for (key, value) in table {
        match convert(value) {
            Some(value) => _ = settings.insert(key, value),
            None => problems.push(format!("{section} {key}: dates are not settings")),
        }
    }
    settings
}

/// `problems` of a check of `section`, each prefixed with it.
fn prefixed(section: &str, problems: Vec<String>) -> impl Iterator<Item = String> + '_ {
    problems
        .into_iter()
        .map(move |problem| format!("{section} {problem}"))
}

/// What `[input] keymap` may name: where the keys start from.
pub const KEYMAPS: [&str; 2] = ["example", "bindings"];

/// The key tables of a file: `[input] keymap`, `[keys]` and `[keymap.<name>]`.
struct KeyTables {
    selected: Option<String>,
    keys: Option<toml::Table>,
    tables: BTreeMap<String, toml::Table>,
}

impl KeyTables {
    /// The starting point `[input] keymap` names and the keys the engine runs: that starting
    /// point (`example`, the experience the build has, [`Environment::keys`]; `bindings`, no
    /// experience at all, `Keys::plain`) with `[keys]` and then `tui` applied over it, each
    /// entry one `bind` or `unbind`, and the result checked whole (`Keys::check`) against the
    /// running frontend's commands. A `[keymap.<name>]` table is for no keymap any more and
    /// gets a notice.
    fn check(
        self,
        env: &Environment,
        commands: &CommandSet<'_>,
        tui: keys::Tables,
        problems: &mut Vec<String>,
        notices: &mut Vec<String>,
    ) -> (String, Keys) {
        let name = self.selected.unwrap_or_else(|| KEYMAPS[0].into());
        let mut keys = match name.as_str() {
            "example" => env.keys.clone(),
            "bindings" => Keys::plain(),
            other => {
                problems.push(format!(
                    "[input] keymap: {other:?} is not where keys start from (it is \"example\", \
                     the experience, or \"bindings\", no experience at all)"
                ));
                Keys::plain()
            }
        };
        for table_name in self.tables.keys() {
            notices.push(format!(
                "[keymap.{table_name}] is for a keymap this build doesn't have (it has: {}); it \
                 was not checked. Keys are bound in [keys] over the keymap's starting point",
                KEYMAPS.join(", ")
            ));
        }
        let user = settings(self.keys.unwrap_or_default(), "[keys]", problems);
        let user = keys::Tables::from_table(&user, "keys", commands, None, problems);
        let before = problems.len();
        user.apply(&mut keys, problems);
        tui.apply(&mut keys, problems);
        if problems.len() == before {
            let found = keys.check(commands, env.frontend);
            problems.extend(found.into_iter().map(|problem| format!("keys: {problem}")));
        }
        (name, keys)
    }
}

/// `[ui.layout]` or `[tui.layout]` (`section`), as settings, if the file has it.
fn layout_table(
    value: Option<toml::Value>,
    section: &str,
    problems: &mut Vec<String>,
) -> Option<Table> {
    match value? {
        toml::Value::Table(table) => Some(settings(table, section, problems)),
        other => {
            problems.push(format!("{section}: expected a table, not {other}"));
            None
        }
    }
}

/// `[chrome.<name>]` of each chrome of the build, checked by that chrome. A table for a chrome
/// the build doesn't have gets a notice.
fn check_chromes(
    tables: BTreeMap<String, toml::Table>,
    env: &Environment,
    problems: &mut Vec<String>,
    notices: &mut Vec<String>,
) -> BTreeMap<String, Table> {
    let has = list(env.chromes.iter().map(|chrome| chrome.name));
    let mut checked = BTreeMap::new();
    for (name, table) in tables {
        let section = format!("[chrome.{name}]");
        let Some(chrome) = env.chromes.iter().find(|chrome| chrome.name == name) else {
            notices.push(format!(
                "{section} is for a chrome this build doesn't have (it has: {has}); it was not \
                 checked"
            ));
            continue;
        };
        let table = settings(table, &section, problems);
        problems.extend(prefixed(&section, (chrome.check)(&table)));
        checked.insert(name, table);
    }
    checked
}

/// Whether `name` is an engine's name: lower-case letters, digits and dashes, starting with a
/// letter.
fn is_engine_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn check_name(section: &str, name: &str, problems: &mut Vec<String>) {
    if !is_engine_name(name) {
        problems.push(format!("{section}: {name:?} is not an engine name"));
    }
}

/// Whether `scheme` is a (lower-case) URL scheme.
fn is_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+-.".contains(c))
}

/// Records that `engine` claims `item`, or reports that another engine already does.
fn claim(
    claims: &mut BTreeMap<String, String>,
    kind: &str,
    item: &str,
    engine: &str,
    problems: &mut Vec<String>,
) {
    match claims.entry(item.to_owned()) {
        Entry::Vacant(entry) => _ = entry.insert(engine.to_owned()),
        Entry::Occupied(entry) if entry.get() == engine => {}
        Entry::Occupied(entry) => problems.push(format!(
            "[routing] the {kind} {item:?} belongs to both {} and {engine}",
            entry.get()
        )),
    }
}

/// `text` as a web origin, `scheme://host[:port]`, or why it isn't one.
fn web_origin(text: &str) -> Result<String, String> {
    let url = url::Url::parse(text).map_err(|error| format!("{text:?} is not a URL ({error})"))?;
    let bare = url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() || !bare {
        return Err(format!(
            "{text:?} is not an http(s) origin such as \"http://localhost:8080\""
        ));
    }
    Ok(url.origin().ascii_serialization())
}

/// `text` as a host pattern: a host name or IP address, or `*.` and a host name, normalized as
/// the `url` crate normalizes a URL's host (lower case, IDNA); or why it isn't one.
fn host_pattern(text: &str) -> Result<String, String> {
    let (wildcard, host) = match text.strip_prefix("*.") {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let parsed = match host.contains('*') {
        true => None,
        false => url::Host::parse(host).ok(),
    };
    match (wildcard, parsed) {
        (true, Some(url::Host::Domain(domain))) => Ok(format!("*.{domain}")),
        (false, Some(host)) => Ok(host.to_string()),
        _ => Err(format!(
            "{text:?} is not a host pattern such as \"docs.example.com\" or \"*.example.com\": \
             a host name or IP address with no scheme, port, path or user, and * only as the \
             whole first label of a host name"
        )),
    }
}

/// What `[ui]` sets.
struct Ui {
    chrome: String,
    renderer: String,
    font: Option<String>,
    font_size: u16,
    colors: BTreeMap<String, String>,
}

/// `[ui]`, which every chrome shares: the chrome (one of the build's), the renderer (one of the
/// project's), its font and size, and its colors (names the build's chrome has, values `#rrggbb` or `#rrggbbaa`). What an older
/// sig kept in `[ui]` is reported with where it went.
fn check_ui(ui: toml::Table, env: &Environment, problems: &mut Vec<String>) -> Ui {
    let mut checked = Ui {
        chrome: DEFAULT_CHROME.into(),
        renderer: DEFAULT_RENDERER.into(),
        font: None,
        font_size: DEFAULT_FONT_SIZE,
        colors: BTreeMap::new(),
    };
    for (key, value) in ui {
        match key.as_str() {
            "chrome" => match value.as_str() {
                Some(name) if env.chromes.iter().any(|chrome| chrome.name == name) => {
                    checked.chrome = name.into()
                }
                Some(name) => problems.push(format!(
                    "[ui] chrome: this build has no chrome {name:?} (it has: {})",
                    list(env.chromes.iter().map(|chrome| chrome.name))
                )),
                None => problems.push(format!(
                    "[ui] chrome: expected a chrome's name, not {value}"
                )),
            },
            "renderer" => match value.as_str() {
                Some(name) if env.renderers.contains(&name) => checked.renderer = name.into(),
                Some(name) => problems.push(format!(
                    "[ui] renderer: there is no renderer {name:?} (there are: {})",
                    list(env.renderers.iter().copied())
                )),
                None => problems.push(format!(
                    "[ui] renderer: expected a renderer's name, not {value}"
                )),
            },
            "font" => match value.as_str() {
                Some(family) if (1..=128).contains(&family.len()) => {
                    checked.font = Some(family.into())
                }
                _ => problems.push(format!(
                    "[ui] font: expected a font family's name of 1 to 128 bytes, not {value}"
                )),
            },
            "font-size" => match value.as_integer() {
                Some(size @ 9..=32) => checked.font_size = size as u16,
                _ => problems.push(format!(
                    "[ui] font-size: expected a whole number from 9 to 32, not {value}"
                )),
            },
            "colors" => match value {
                toml::Value::Table(colors) => checked.colors = check_colors(colors, env, problems),
                _ => problems.push("[ui] colors: expected a [ui.colors] table".into()),
            },
            "home" | "search" => problems.push(format!(
                "[ui] {key}: it is a top-level setting now, `{key} = ...` before the first table"
            )),
            "keys" => problems.push(
                "[ui.keys]: key bindings are in [keys], [keys.page] and [keys.location] now".into(),
            ),
            other => problems.push(format!(
                "[ui] {other}: unknown key ([ui] has chrome, renderer, font, font-size, \
                 [ui.colors] and [ui.layout])"
            )),
        }
    }
    checked
}

/// `[ui.colors]`: each a color the build's chrome has, `#rrggbb` or `#rrggbbaa`.
fn check_colors(
    colors: toml::Table,
    env: &Environment,
    problems: &mut Vec<String>,
) -> BTreeMap<String, String> {
    let mut checked = BTreeMap::new();
    for (name, value) in colors {
        let hex = value.as_str().and_then(|v| v.strip_prefix('#'));
        let valid = hex.is_some_and(|hex| {
            matches!(hex.len(), 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit())
        });
        if !env.color_names.contains(&name.as_str()) {
            problems.push(format!(
                "[ui.colors] {name}: unknown color (the colors are {})",
                list(env.color_names.iter().copied())
            ));
        } else if let (true, Some(text)) = (valid, value.as_str()) {
            checked.insert(name, text.to_owned());
        } else {
            problems.push(format!(
                "[ui.colors] {name}: expected \"#rrggbb\" or \"#rrggbbaa\", not {value}"
            ));
        }
    }
    checked
}

#[cfg(test)]
mod tests {
    use sighurt_api::engine::EngineCapabilities;

    use super::*;
    use crate::state::{ChromeChecks, Frontend};

    /// The experience of the build: `normal` (no page text, takes what it doesn't bind) and
    /// `insert`, binding nothing.
    fn experience() -> Keys {
        use sighurt_api::keymap::{Fallback, Mode};
        Keys {
            modes: vec![
                Mode::new("normal")
                    .page_text(false)
                    .unmatched(Fallback::Take),
                Mode::new("insert").indicator("INSERT"),
            ],
            initial: "normal".into(),
            line: Vec::new(),
        }
    }

    /// Whether `keys` binds `text` in `frontend`, as the help page lists it.
    fn binds(keys: &Keys, frontend: Frontend, text: &str) -> bool {
        keys.describe(frontend).iter().any(|b| b.keys == text)
    }

    /// The standard chrome as the core sees it, with no options yet.
    const STANDARD: ChromeChecks = ChromeChecks {
        name: "standard",
        check: |table| {
            table
                .keys()
                .map(|key| format!("{key}: unknown key"))
                .collect()
        },
        commands: &[],
    };

    /// sighurt-ui's color names, which the default file documents.
    const COLORS: [&str; 11] = [
        "bg",
        "surface",
        "hover",
        "tab",
        "border",
        "focus",
        "text",
        "text_muted",
        "text_dim",
        "selection",
        "error",
    ];

    /// A build with three engines (Servo honoring its settings, Wasm only `storage`, the demo
    /// engine none), its experience, the standard chrome and its colors, for a user whose
    /// home is /home/me.
    fn env() -> Environment {
        let engines =
            ["servo", "wasm", "demo"].map(|e| (e.to_owned(), EngineCapabilities::default()));
        let settings: [(_, &'static [&'static str]); 2] = [
            (
                "servo",
                &[
                    "user-agent",
                    "storage",
                    "experimental-features",
                    "smooth-scroll",
                    "preferences",
                ],
            ),
            ("wasm", &["storage"]),
        ];
        Environment {
            engines: engines.into(),
            engine_settings: settings.map(|(e, s)| (e.to_owned(), s)).into(),
            home_dir: Some("/home/me".into()),
            keys: experience(),
            notices: Vec::new(),
            interface: Interface::standard(),
            commands: BTreeMap::new(),
            chromes: vec![STANDARD],
            color_names: &COLORS,
            renderers: RENDERERS,
            frontend: Frontend::Gui,
            web_engines: Vec::new(),
            starting_engine: None,
            pages: Default::default(),
            after_crash: None,
        }
    }

    fn parse(user: &str) -> Result<Config, ConfigError> {
        Config::parse(Some(user), &env())
    }

    /// `[ui] renderer`: any of the project's renderers, whatever this build has (the window
    /// says when it lacks one); an unknown name or a value of another kind is an error.
    #[test]
    fn the_renderer_is_one_of_the_projects() {
        assert_eq!(parse("version = 1").unwrap().renderer(), DEFAULT_RENDERER);
        for name in RENDERERS {
            let config = parse(&format!("version = 1\n[ui]\nrenderer = {name:?}")).unwrap();
            assert_eq!(config.renderer(), *name);
        }
        assert_eq!(
            problems("version = 1\n[ui]\nrenderer = \"metal\""),
            ["[ui] renderer: there is no renderer \"metal\" (there are: auto, cpu, wgpu, vulkan)"]
        );
        assert_eq!(
            problems("version = 1\n[ui]\nrenderer = 3"),
            ["[ui] renderer: expected a renderer's name, not 3"]
        );
    }

    fn problems(user: &str) -> Vec<String> {
        parse(user).expect_err("invalid").problems
    }

    fn assert_problem(user: &str, part: &str) {
        let problems = problems(user);
        assert!(
            problems.iter().any(|p| p.contains(part)),
            "{part:?} not in {problems:#?}"
        );
    }

    fn notices(user: &str) -> Vec<String> {
        parse(user).unwrap().notices
    }

    #[test]
    fn defaults_parse() {
        let config = Config::parse(None, &env()).unwrap();
        assert_eq!(config.home(), "sig://home");
        assert!(config.search().contains("{}"));
        assert_eq!(config.default_engine(), "servo");
        assert!(config.is_enabled("servo") && config.is_enabled("demo"));
        let wasm = config.routes().iter().find(|r| r.engine == "wasm").unwrap();
        assert_eq!(wasm.extensions, ["wasm"]);
        assert!(wasm.origins.is_empty());
        assert_eq!(config.keymap_name(), "example");
        assert_eq!(config.keys(), &experience(), "the file binds nothing");
        assert_eq!(config.tui(), &TuiConfig::default());
        assert_eq!(config.chrome(), DEFAULT_CHROME);
        assert_eq!(
            (config.font(), config.font_size()),
            (None, DEFAULT_FONT_SIZE)
        );
        assert!(config.colors().is_empty() && config.notices().is_empty());
        assert_eq!(config.zoom(), 1.0);
        assert!(config.keywords().is_empty());
        assert_eq!(config.engine_settings("servo"), EngineSettings::default());
        assert_eq!(config.downloads(), None);
        assert!(config.restore_session());
        assert_eq!(parse("version = 1"), Ok(config));
    }

    #[test]
    fn neither_frontend_has_default_bindings_keys() {
        for frontend in [Frontend::Gui, Frontend::Terminal] {
            let env = Environment { frontend, ..env() };
            let config = Config::parse(None, &env).unwrap();
            assert_eq!(
                config.keys(),
                &experience(),
                "{frontend:?} installs bindings"
            );
            assert!(config.notices().is_empty());
        }
        // The window still accepts the terminal's commands where only the terminal reads them,
        // and does not install [tui.keys].
        let window = parse(
            "version = 1\n[tui.keys]\n\"m\" = \"chrome.toggle-mode\"\n[keys]\n\"j\" = \"tab.next\"",
        )
        .unwrap();
        assert!(binds(window.keys(), Frontend::Gui, "j"));
        assert!(!binds(window.keys(), Frontend::Gui, "m"));
        assert!(binds(window.keys(), Frontend::Terminal, "m"));
    }

    #[test]
    fn a_build_without_an_experience_starts_from_none() {
        // `example` is the build's experience (experience-2026-11-15.md, §1.5): one without
        // any (`Environment::default`) has `Keys::plain`, and naming it is no error.
        let config = Config::parse(None, &Environment::default()).unwrap();
        assert_eq!(config.keys(), &Keys::plain());
        assert!(config.notices().is_empty());
        let named = Config::parse(
            Some("version = 1\n[input]\nkeymap = \"example\"\n"),
            &Environment::default(),
        );
        assert_eq!(named.unwrap().keys(), &Keys::plain());
    }

    #[test]
    fn default_keys_has_no_effect_and_says_so() {
        let builtin = Config::parse(None, &env()).unwrap();
        assert!(builtin.tui().default_keys);
        assert!(builtin.notices().is_empty());
        assert_eq!(builtin.keys(), &experience());
        let said = "[tui] default-keys has no effect since 0.10: the terminal's default keys are \
                    the example configuration's";
        let off = parse("version = 1\n[tui]\ndefault-keys = false\n").unwrap();
        assert!(!off.tui().default_keys);
        assert_eq!(off.keys(), &experience());
        assert_eq!(off.notices(), [said]);
        let on = parse("version = 1\n[tui]\ndefault-keys = true\n").unwrap();
        assert!(on.tui().default_keys);
        assert_eq!(on.notices(), [said]);
        // The flag does not remove keys the user bound.
        let keys =
            parse("version = 1\n[tui]\ndefault-keys = false\n[keys]\n\"j\" = \"tab.next\"\n")
                .unwrap();
        assert!(binds(keys.keys(), Frontend::Gui, "j"));
        assert_eq!(keys.notices(), [said]);
    }

    #[test]
    fn the_default_file_documents_every_command() {
        for name in Command::NAMES {
            assert!(DEFAULT_CONFIG.contains(name), "{name} is not documented");
        }
    }

    #[test]
    fn the_documented_examples_are_valid() {
        // The commented-out examples in the default file, uncommented.
        let examples: String = DEFAULT_CONFIG
            .lines()
            .filter_map(|line| line.strip_prefix("#   "))
            .filter(|line| line.starts_with(['[', '"']) || line.contains(" = "))
            .filter_map(|line| line.split("  #").next())
            .map(|line| format!("{line}\n"))
            .collect();
        let config = parse(&format!("version = 1\n{examples}")).unwrap();
        assert_eq!(config.colors()["selection"], "#60a5fa55");
        assert_eq!(config.chrome(), "standard");
        assert_eq!(config.keymap_name(), "example");
        assert_ne!(config.keys(), &experience());
        let enabled = "version = 1\n[engines]\nenabled = [\"servo\", \"wasm\"]\n";
        assert!(!parse(enabled).unwrap().is_enabled("demo"));
        let origins = "version = 1\n[routing.wasm]\norigins = [\"http://localhost:8080\"]\n";
        let config = parse(origins).unwrap();
        let wasm = config.routes().iter().find(|r| r.engine == "wasm").unwrap();
        assert_eq!(wasm.origins, ["http://localhost:8080"]);
        let mut wpe = env();
        wpe.engines
            .insert("wpe".into(), EngineCapabilities::default());
        let config = Config::parse(Some(&format!("version = 1\n{examples}")), &wpe).unwrap();
        let wpe = config.routes().iter().find(|r| r.engine == "wpe").unwrap();
        assert_eq!(wpe.hosts, ["*.google.com", "google.com"]);
        assert_eq!(config.keywords().len(), 2);
        assert_eq!(config.engine_settings("servo").storage, Storage::Ephemeral);
        assert!(config.engine_settings("servo").experimental_features);
        assert_eq!(
            config
                .engine_settings("servo")
                .preferences
                .get("dom_adoptedstylesheet_enabled"),
            Some(&ServoPrefValue::Bool(true))
        );
        assert_eq!(config.downloads(), Some(Path::new("/home/me/Downloads")));
    }

    #[test]
    fn user_values_merge_over_defaults() {
        let config = parse(
            r#"
            version = 1
            home = "https://example.com/"
            [engines]
            default = "wasm"
            [routing.servo]
            extensions = [".HTML", "Txt"]
            [routing.demo]
            schemes = ["Demo"]
            "#,
        )
        .unwrap();
        assert_eq!(config.home(), "https://example.com/");
        assert_eq!(config.search(), Config::default().search());
        assert_eq!(config.default_engine(), "wasm");
        let servo = config
            .routes()
            .iter()
            .find(|r| r.engine == "servo")
            .unwrap();
        // Fields left out keep their defaults; lists are normalized.
        assert_eq!(servo.schemes, ["data", "about"]);
        assert_eq!(servo.extensions, ["html", "txt"]);
        let demo = config.routes().iter().find(|r| r.engine == "demo").unwrap();
        assert_eq!(demo.schemes, ["demo"]);
    }

    /// A configuration of the GPUI-based sig.
    const OLD_FORMAT: &str = r##"
        default_engine = "servo"
        [engines.wasm]
        command = ["sig-wasm"]
        extensions = ["wasm"]
        [ui]
        home = "https://example.com/"
        search = "https://s.test/?q={}"
        [ui.keys]
        "secondary-t" = "tab.new"
        [ui.colors]
        bg = "#000000"
    "##;

    #[test]
    fn the_version_is_required() {
        assert_eq!(problems(""), problems(OLD_FORMAT));
        assert_problem(OLD_FORMAT, "needs `version = 1`");
        assert_problem(OLD_FORMAT, "older sig");
        assert_problem("version = 2", "version 2");
        assert_problem("version = \"1\"", "version \"1\"");
    }

    #[test]
    fn an_old_file_with_a_version_says_what_moved() {
        let problems = problems(&format!("version = 1\n{OLD_FORMAT}"));
        let expected = [
            "default_engine: it is `default` in [engines] now",
            "[engines.wasm] command: engines are compiled into sig now, so there is no command \
             to run",
            "[engines.wasm] extensions: they are in [routing.wasm] now",
            "[ui] home: it is a top-level setting now",
            "[ui] search: it is a top-level setting now",
            "[ui.keys]: key bindings are in [keys]",
        ];
        for part in expected {
            assert!(
                problems.iter().any(|p| p.contains(part)),
                "{part:?} not in {problems:#?}"
            );
        }
        assert_eq!(problems.len(), expected.len(), "{problems:#?}");
    }

    #[test]
    fn typos_are_errors() {
        assert_problem("version = 1\nhme = \"x\"", "unknown key `hme`");
        assert_problem(
            "version = 1\n[engines.servo]\ncommand = [\"sig-servo\"]",
            "servo",
        );
        assert_problem(
            "version = 1\n[routing.wasm]\nextension = [\"x\"]",
            "extension",
        );
        assert_problem("version = 1\nhome = 3", "home: invalid type");
        assert_problem("version = 1\nhome = [", "TOML parse error");
        assert_problem(
            "version = 1\n[input]\nkeymaps = \"fake\"",
            "[input]: unknown field",
        );
        // A broken part doesn't hide the others' problems.
        let problems = problems(
            "version = 1\nhme = 1\n[engines]\ndefualt = \"servo\"\n[keys]\n\"ctrl-t\" = \"tab.nope\"",
        );
        assert_eq!(problems.len(), 3, "{problems:#?}");
    }

    #[test]
    fn every_problem_is_reported() {
        let problems = problems(
            r#"
            version = 1
            home = "not a url"
            search = "https://s.test/?q="
            [engines]
            default = "Servo"
            enabled = ["wasm", "wasm"]
            [routing.demo]
            schemes = ["https", "data", "a b"]
            extensions = ["wasm", "tar.gz"]
            origins = ["http://localhost:8080/app/"]
            [keys]
            "ctrl-t" = "tab.nope"
            [ui.colors]
            bg = "black"
            "#,
        );
        let expected = [
            "home:",
            "no {} for the query",
            "\"Servo\" is not an engine name",
            "listed twice",
            "must be enabled",
            "\"https\" can't be routed",
            "the scheme \"data\" belongs to both demo and servo",
            "\"a b\" is not a URL scheme",
            "the extension \"wasm\" belongs to both demo and wasm",
            "\"tar.gz\" is not a file extension",
            "is not an http(s) origin",
            "unknown command",
            "[ui.colors] bg",
        ];
        for part in expected {
            assert!(
                problems.iter().any(|p| p.contains(part)),
                "{part:?} not in {problems:#?}"
            );
        }
        assert_eq!(problems.len(), expected.len(), "{problems:#?}");
    }

    #[test]
    fn origins_need_extensions() {
        assert_problem(
            "version = 1\n[routing.demo]\norigins = [\"https://a.test\"]",
            "need `extensions`",
        );
    }

    #[test]
    fn host_rules_are_host_names_or_wildcards_of_one_engine() {
        let config = parse(
            r#"
            version = 1
            [routing.wasm]
            hosts = ["Docs.Example.COM", "*.EXAMPLE.org", "Bücher.de", "*.bücher.de", "127.0.0.1",
                     "[0:0::1]", "docs.example.com"]
            [routing.servo]
            hosts = ["maps.example.org"]
            "#,
        )
        .unwrap();
        let route = |engine| config.routes().iter().find(|r| r.engine == engine).unwrap();
        // Lower-cased and IDNA-normalized like a URL's host; listed twice by one engine is fine.
        let wasm = &route("wasm").hosts;
        assert_eq!(
            wasm,
            &[
                "docs.example.com",
                "*.example.org",
                "xn--bcher-kva.de",
                "*.xn--bcher-kva.de",
                "127.0.0.1",
                "[::1]",
                "docs.example.com"
            ]
        );
        // Merged field by field over the built-in rules, as the others are.
        assert_eq!(route("servo").hosts, ["maps.example.org"]);
        assert_eq!(route("servo").schemes, ["data", "about"]);

        let refused = [
            "example.com:8080",
            "example.com/path",
            "https://example.com",
            "user@example.com",
            "exa mple.com",
            "",
            "*",
            "*.",
            "*.*.example.com",
            "a.*.example.com",
            "w*.example.com",
            "*.127.0.0.1",
            "*.[::1]",
        ];
        for pattern in refused {
            let user = format!("version = 1\n[routing.wasm]\nhosts = [{pattern:?}]");
            let problems = problems(&user);
            assert_eq!(problems.len(), 1, "{pattern:?}: {problems:#?}");
            assert!(
                problems[0].starts_with("[routing.wasm] hosts: ")
                    && problems[0].contains("is not a host pattern"),
                "{pattern:?}: {problems:#?}"
            );
        }
        // A pattern belongs to one engine, however it is written.
        assert_problem(
            "version = 1\n[routing.wasm]\nhosts = [\"*.Example.com\"]\n\
             [routing.demo]\nhosts = [\"*.example.COM\"]",
            "[routing] the host \"*.example.com\" belongs to both demo and wasm",
        );
    }

    #[test]
    fn keys_and_ui_are_the_users_alone() {
        let config = parse(
            r##"
            version = 1
            [keys]
            "ctrl-t" = "tab.new"
            [ui]
            font = "Inter"
            [ui.colors]
            bg = "#000000"
            "##,
        )
        .unwrap();
        assert!(binds(config.keys(), Frontend::Gui, "ctrl-t"));
        assert_eq!(config.colors()["bg"], "#000000");
        assert_eq!(config.font(), Some("Inter"));
        assert!(parse("version = 1\n[ui]\ncolors = 3").is_err());
        assert_problem(
            "version = 1\n[ui]\nfnt = \"Inter\"",
            "[ui] fnt: unknown key",
        );
    }

    // ── Keymaps, chromes and notices ──────────────────────────────────────────────────────

    // `[input] keymap` names where the keys start from, and `[keys]` applies over either
    // (experience-2026-11-15.md, §1.5): what these tests checked of keymaps that read their own
    // tables changed on purpose.

    #[test]
    fn the_keymap_is_where_the_keys_start_from() {
        let example = parse("version = 1\n[input]\nkeymap = \"example\"").unwrap();
        assert_eq!(example.keys(), &experience());
        // Saying so is the same as saying nothing.
        assert_eq!(Ok(example), parse("version = 1"));
        let bindings = parse("version = 1\n[input]\nkeymap = \"bindings\"").unwrap();
        assert_eq!(bindings.keymap_name(), "bindings");
        assert_eq!(bindings.keys(), &Keys::plain());
        // [keys] over each.
        let table = "[keys]\n\"ctrl-t\" = \"tab.new\"\n[keys.mode.normal]\n\"x\" = false";
        let example = parse(&format!("version = 1\n{table}")).unwrap();
        assert!(binds(example.keys(), Frontend::Gui, "ctrl-t"));
        assert_eq!(example.notices(), [] as [String; 0]);
        let on_plain = format!("version = 1\n[input]\nkeymap = \"bindings\"\n{table}");
        assert_problem(
            &on_plain,
            "[keys.mode.normal]: there is no mode \"normal\" (the modes are default)",
        );
    }

    #[test]
    fn an_unknown_keymap_is_an_error_that_names_the_two() {
        assert_problem(
            "version = 1\n[input]\nkeymap = \"modl\"",
            "[input] keymap: \"modl\" is not where keys start from (it is \"example\", the \
             experience, or \"bindings\", no experience at all)",
        );
    }

    #[test]
    fn a_keymaps_own_table_gets_a_notice() {
        for name in ["bindings", "example", "fake"] {
            assert_eq!(
                notices(&format!(
                    "version = 1\n[keymap.{name}]\n\"x\" = \"tab.nope\""
                )),
                [format!(
                    "[keymap.{name}] is for a keymap this build doesn't have (it has: example, \
                     bindings); it was not checked. Keys are bound in [keys] over the keymap's \
                     starting point"
                )]
            );
        }
    }

    #[test]
    fn key_problems_are_in_the_one_list() {
        let problems = problems(
            "version = 1\nhome = \"nope\"\n[keys]\n\"ctrl-t\" = \"tab.nwe\"\n\
             \"y\" = 3\n\"g\" = \"tab.new\"\n\"g g\" = \"tab.close\"\n\
             [keys.mode.visual]\n\"v\" = \"tab.new\"",
        );
        let expected = [
            "home:",
            "[keys] \"ctrl-t\" = \"tab.nwe\": unknown command",
            "[keys] \"y\": expected a command in quotes, or false to unbind the key",
            "[keys] \"g\" is the start of \"g g\": one table can't bind both",
            "[keys.mode.visual]: there is no mode \"visual\" (the modes are normal, insert)",
        ];
        for part in expected {
            assert!(
                problems.iter().any(|p| p.contains(part)),
                "{part:?} not in {problems:#?}"
            );
        }
        assert_eq!(problems.len(), expected.len(), "{problems:#?}");
        // What only the whole keys can say: a mode switch to a mode there is none of.
        assert_eq!(
            key_problems("[keys.mode.normal]\n\"i\" = \"input.mode visual\""),
            ["keys: mode normal: \"i\" runs input.mode visual, but there is no mode \"visual\""]
        );
        // And wherever else a command is written: an alias, used or not, and a button.
        assert_eq!(
            key_problems(
                "[commands]\nleave = [\"page.reload\", \"input.mode visual\"]\n\
                 [input.buttons]\nback = \"input.mode visual\"\nforward = \"input.mode insert\""
            ),
            [
                "[commands] leave runs input.mode visual, but there is no mode \"visual\"",
                "[input.buttons] back = \"input.mode visual\": there is no mode \"visual\""
            ]
        );
    }

    fn key_problems(table: &str) -> Vec<String> {
        problems(&format!("version = 1\n{table}"))
    }

    #[test]
    fn the_tables_apply_in_order_and_sequences_and_false_work() {
        let config = parse(
            r#"
            version = 1
            [keys]
            "ctrl-r" = "page.reload"
            "g t" = "tab.next"
            [keys.page]
            "ctrl-r" = "page.stop"
            [keys.mode.insert]
            "ctrl-r" = false
            [keys.url."https://a.test"]
            "ctrl-r" = "page.back"
            [keys.mode.normal.url."https://a.test"]
            "ctrl-r" = "page.forward"
            [tui.keys]
            "ctrl-r" = "tab.new"
            "#,
        )
        .unwrap();
        let keys = config.keys();
        let row = |frontend, mode: &str, applies: &str| {
            keys.describe(frontend)
                .into_iter()
                .find(|b| b.keys == "ctrl-r" && b.mode == mode && b.applies.starts_with(applies))
                .map(|b| b.action)
        };
        // [keys.page] replaced [keys] in the modes; the line keeps [keys]'s.
        assert_eq!(
            row(Frontend::Gui, "NORMAL", "in the page").as_deref(),
            Some("page.stop")
        );
        assert_eq!(
            row(Frontend::Gui, "", "in the address line").as_deref(),
            Some("page.reload")
        );
        // `false` unbound it in insert, where only the address's binding is left.
        assert_eq!(row(Frontend::Gui, "INSERT", "in the page"), None);
        assert_eq!(
            row(Frontend::Gui, "INSERT", "on https://a.test").as_deref(),
            Some("page.back")
        );
        // The mode's table for the address replaced the general one there, in normal only.
        assert_eq!(
            row(Frontend::Gui, "NORMAL", "on https://a.test").as_deref(),
            Some("page.forward")
        );
        // [tui.keys] binds in the terminal only, beside [keys]'s.
        assert!(keys
            .describe(Frontend::Gui)
            .iter()
            .all(|b| b.action != "tab.new"));
        assert!(keys
            .describe(Frontend::Terminal)
            .iter()
            .any(|b| b.action == "tab.new"));
        assert!(binds(keys, Frontend::Gui, "g t"));
    }

    #[test]
    fn tables_for_what_the_build_lacks_get_a_notice() {
        let notices = notices(
            r#"
            version = 1
            [engines]
            enabled = ["servo", "wpe"]
            [routing.wpe]
            schemes = ["wpe-test"]
            [keymap.modl]
            x = 1
            [chrome.line]
            position = 3
            "#,
        );
        assert_eq!(
            notices,
            [
                "[routing.wpe] is for an engine this build doesn't have (it has: demo, servo, \
                 wasm); its rules are not used",
                "[engines] enabled: this build has no engine \"wpe\" (it has: demo, servo, wasm)",
                "[chrome.line] is for a chrome this build doesn't have (it has: standard); it \
                 was not checked",
                "[keymap.modl] is for a keymap this build doesn't have (it has: example, \
                 bindings); it was not checked. Keys are bound in [keys] over the keymap's \
                 starting point",
            ]
        );
        // The built-in file's tables stay silent: it routes wasm in every build.
        let demo = Environment {
            engines: [("demo".to_owned(), EngineCapabilities::default())].into(),
            ..env()
        };
        let config = Config::parse(Some("version = 1\n[engines]\ndefault = \"demo\""), &demo);
        assert_eq!(config.unwrap().notices(), [] as [String; 0]);
    }

    #[test]
    fn an_engine_the_build_lacks_opens_nothing() {
        // Its rules are checked, and left out: what they claim goes to the default engine.
        let config =
            parse("version = 1\n[routing.wpe]\nhosts = [\"wpe.test\"]\nschemes = [\"wpe-test\"]")
                .unwrap();
        let engines: Vec<_> = config.routes().iter().map(|r| r.engine.as_str()).collect();
        assert_eq!(engines, ["servo", "wasm"]);
        assert_problem(
            "version = 1\n[routing.wpe]\nhosts = [\"https://wpe.test/\"]",
            "[routing.wpe] hosts: ",
        );
        assert_problem(
            "version = 1\n[routing.wpe]\nhosts = [\"a.test\"]\n[routing.wasm]\nhosts = [\"a.test\"]",
            "[routing] the host \"a.test\" belongs to both wasm and wpe",
        );
        // The default engine must be one of the build's: otherwise every web page would fail.
        assert_eq!(
            problems("version = 1\n[engines]\ndefault = \"wpe\""),
            ["[engines] default: this build has no engine \"wpe\" (it has: demo, servo, wasm)"]
        );
    }

    #[test]
    fn ui_is_checked_against_the_build() {
        let config = parse(
            "version = 1\n[ui]\nchrome = \"standard\"\nfont = \"Inter\"\nfont-size = 18\n\
             [chrome.standard]",
        )
        .unwrap();
        assert_eq!(config.chrome(), "standard");
        assert_eq!((config.font(), config.font_size()), (Some("Inter"), 18));
        assert_eq!(config.chrome_settings("standard"), Some(&Table::new()));
        let problems = problems(
            "version = 1\n[ui]\nchrome = \"nope\"\nfont = \"\"\nfont-size = 40\n\
             [ui.colors]\ntext = \"#ff0000\"\nbackground = \"#000000\"\n\
             [chrome.standard]\ntabs = \"left\"",
        );
        let expected = [
            "[ui] chrome: this build has no chrome \"nope\" (it has: standard)",
            "[ui] font: expected a font family's name of 1 to 128 bytes",
            "[ui] font-size: expected a whole number from 9 to 32, not 40",
            "[ui.colors] background: unknown color (the colors are bg, surface,",
            "[chrome.standard] tabs: unknown key",
        ];
        for part in expected {
            assert!(
                problems.iter().any(|p| p.contains(part)),
                "{part:?} not in {problems:#?}"
            );
        }
        assert_eq!(problems.len(), expected.len(), "{problems:#?}");
    }

    /// The layout tables change the experience's interface: `[chrome.standard]` while the
    /// standard chrome is chosen (review 5: a `[chrome.line]` beside it changes nothing),
    /// `[ui.layout]` after it, `[tui.layout]`; what the trees can't take is a problem, so a
    /// reload keeps the configuration before it.
    #[test]
    fn the_layout_tables_change_the_interface() {
        use sighurt_api::ui::{Component, Kind, Node, Side};
        let leaf = |kind| Node::Leaf(Component::new(kind));
        let mut left = Interface::standard();
        left.window.position(Kind::TabBar, Side::Left);
        let both = "version = 1\n[ui]\nchrome = \"standard\"\n[chrome.standard]\ntabs = \"left\"\n\
                    [chrome.line]\nposition = \"bottom\"";
        let env = Environment {
            chromes: vec![
                STANDARD_ACCEPTING,
                ChromeChecks {
                    name: "line",
                    ..STANDARD_ACCEPTING
                },
            ],
            ..env()
        };
        let parse = |user: &str| Config::parse(Some(user), &env);
        assert_eq!(parse(both).unwrap().interface(), &left);
        // Another chrome named: the tree is the same, since the standard chrome runs until the
        // next start (engines.sh, "the standard chrome stays meanwhile").
        let line = both.replace("chrome = \"standard\"", "chrome = \"line\"");
        assert_eq!(parse(&line).unwrap().interface(), &left);
        let config = parse(
            "version = 1\n[ui.layout]\ntabs = \"bottom\"\n[tui.layout]\nsummary = \"hidden\"",
        )
        .unwrap();
        assert_eq!(
            config.interface().window,
            Node::Column(vec![
                leaf(Kind::AddressBar),
                leaf(Kind::PageView),
                leaf(Kind::TabBar),
                leaf(Kind::StatusBar),
            ])
        );
        assert!(!config.interface().terminal.has(Kind::Summary));
        let problems = parse("version = 1\n[ui.layout]\nbuttons = [\"back\", \"back\"]")
            .unwrap_err()
            .problems;
        assert!(
            problems[0].contains("the Back button twice"),
            "{problems:?}"
        );
        let problems = parse("version = 1\n[ui.layout]\nline = \"top\"")
            .unwrap_err()
            .problems;
        assert!(
            problems[0].starts_with("[ui.layout] line: unknown key"),
            "{problems:?}"
        );
        // The experience's interface is what the tables change.
        let env = Environment {
            interface: left.clone(),
            ..env
        };
        assert_eq!(
            Config::parse(Some("version = 1"), &env)
                .unwrap()
                .interface(),
            &left
        );
    }

    /// A standard chrome that takes any table, as the terminal's checks do.
    const STANDARD_ACCEPTING: ChromeChecks = ChromeChecks {
        name: "standard",
        check: |_| Vec::new(),
        commands: &[],
    };

    #[test]
    fn unknown_color_names_are_errors() {
        let problems = problems(
            "version = 1\nhome = \"nope\"\n[ui.colors]\ntext = \"#ff0000\"\nbackground = \"#000000\"",
        );
        assert_eq!(problems.len(), 2, "{problems:#?}");
        assert!(problems[1].contains("[ui.colors] background: unknown color"));
        let config = parse("version = 1\n[ui.colors]\ntext = \"#ff0000\"").unwrap();
        assert_eq!(config.colors()["text"], "#ff0000");
    }

    #[test]
    fn chrome_commands_are_checked_against_the_selected_chrome() {
        let env = Environment {
            chromes: vec![
                ChromeChecks {
                    commands: &["toggle-tabs"],
                    ..STANDARD
                },
                ChromeChecks {
                    name: "line",
                    check: |_| Vec::new(),
                    commands: &[],
                },
            ],
            ..env()
        };
        let parse = |user: &str| Config::parse(Some(&format!("version = 1\n{user}")), &env);
        let tables = "[keys]\n\"ctrl-b\" = \"chrome.toggle-tab\"\n\
                      [input.buttons]\nforward = \"chrome.toggle-tab\"\n\
                      [keys.mode.normal]\nx = \"chrome.toggle-tab\"\n";
        let lacks = "the standard chrome has no command chrome.toggle-tab; it has \
                     chrome.toggle-tabs";
        let problems = parse(tables).unwrap_err().problems;
        let expected = [
            format!("[keys] \"ctrl-b\" = \"chrome.toggle-tab\": {lacks}"),
            format!("[input.buttons] forward = \"chrome.toggle-tab\": {lacks}"),
            format!("[keys.mode.normal] \"x\" = \"chrome.toggle-tab\": {lacks}"),
        ];
        assert_eq!(problems.len(), 3, "{problems:#?}");
        for problem in expected {
            assert!(
                problems.contains(&problem),
                "{problem:?} not in {problems:#?}"
            );
        }
        let good = tables.replace("toggle-tab\"", "toggle-tabs\"");
        let config = parse(&good).unwrap();
        let toggle = Command::Chrome("toggle-tabs".into());
        assert_eq!(config.button(PointerButton::Forward), Some(&toggle));
        // The same commands, for a chrome that has none.
        let line = format!("{good}[ui]\nchrome = \"line\"\n");
        let problems = parse(&line).unwrap_err().problems;
        assert_eq!(problems.len(), 3, "{problems:#?}");
        assert!(
            problems
                .iter()
                .all(|p| p
                    .ends_with("the line chrome has no command chrome.toggle-tabs; it has none"))
        );
    }

    #[test]
    fn input_settings_merge_key_by_key_and_are_checked() {
        let config = Config::default();
        assert_eq!(config.scroll_speed(), 1.0);
        assert_eq!(config.button(PointerButton::Back), Some(&Command::PageBack));
        assert_eq!(
            config.button(PointerButton::Forward),
            Some(&Command::PageForward)
        );
        assert_eq!(config.button(PointerButton::Middle), None);
        // "" unbinds a button; one left out keeps its default.
        let config =
            parse("version = 1\n[input]\nscroll-speed = 2\n[input.buttons]\nback = \"\"").unwrap();
        assert_eq!(config.scroll_speed(), 2.0);
        assert_eq!(config.button(PointerButton::Back), None);
        assert_eq!(
            config.button(PointerButton::Forward),
            Some(&Command::PageForward)
        );
        let config = parse("version = 1\n[input.buttons]\nback = \"tab.previous\"").unwrap();
        assert_eq!(
            config.button(PointerButton::Back),
            Some(&Command::TabPrevious)
        );
        assert_eq!(config.scroll_speed(), 1.0);

        let problems = problems(
            "version = 1\n[input]\nscroll-speed = 0.05\n[input.buttons]\nback = \"page.bak\"",
        );
        assert_eq!(
            problems,
            [
                "[input] scroll-speed: expected a number from 0.1 to 10, not 0.05",
                "[input.buttons] back = \"page.bak\": unknown command \"page.bak\"",
            ]
        );
        for speed in ["10.5", "nan", "inf", "-1", "\"fast\""] {
            assert_problem(
                &format!("version = 1\n[input]\nscroll-speed = {speed}"),
                "scroll-speed",
            );
        }
        assert!(parse("version = 1\n[input]\nscroll-speed = 10").is_ok());
        assert_problem(
            "version = 1\n[input.buttons]\nmiddle = \"tab.new\"",
            "unknown field `middle`",
        );
    }

    #[test]
    fn dates_are_not_settings() {
        assert_problem(
            "version = 1\n[keys]\n\"ctrl-t\" = 1979-05-27",
            "[keys] ctrl-t: dates are not settings",
        );
        assert_problem(
            "version = 1\n[keys.mode.normal]\nx = [{ at = 1979-05-27 }]",
            "[keys] mode: dates are not settings",
        );
        assert_problem(
            "version = 1\n[ui]\nfont = 1979-05-27",
            "[ui] font: expected",
        );
        assert_problem(
            "version = 1\nkeymap = 3",
            "keymap: expected a [keymap] table, not 3",
        );
        assert_problem(
            "version = 1\n[chrome]\nstandard = true",
            "[chrome] standard: expected a [chrome.standard] table, not true",
        );
    }

    // ── Zoom, keywords, engines and files ─────────────────────────────────────────────────

    #[test]
    fn zoom_is_within_the_ladders_ends() {
        assert_eq!(parse("version = 1\nzoom = 1.25").unwrap().zoom(), 1.25);
        assert_eq!(parse("version = 1\nzoom = 3").unwrap().zoom(), 3.0);
        assert_eq!(parse("version = 1\nzoom = 0.5").unwrap().zoom(), 0.5);
        // Off the ladder is fine: zooming in and out takes the next step.
        assert_eq!(parse("version = 1\nzoom = 1.3").unwrap().zoom(), 1.3);
        for zoom in ["0.49", "3.01", "nan", "-inf", "0"] {
            assert_problem(
                &format!("version = 1\nzoom = {zoom}"),
                "zoom: expected a number from 0.5 to 3, not ",
            );
        }
        assert_problem("version = 1\nzoom = \"110%\"", "zoom: invalid type");
    }

    #[test]
    fn keywords_are_names_for_web_templates() {
        let config = parse(
            r#"
            version = 1
            [keywords]
            w = "https://en.wikipedia.org/w/index.php?search={}"
            gh = "https://github.com/"
            rfc-9110 = "http://localhost:8000/rfc/{}.html"
            "#,
        )
        .unwrap();
        assert_eq!(config.keywords().len(), 3);
        assert_eq!(config.keywords()["gh"], "https://github.com/");
        let problems = problems(
            r#"
            version = 1
            [keywords]
            W = "https://w.test/{}"
            "a.b" = "https://w.test/{}"
            "a b" = "https://w.test/{}"
            "" = "https://w.test/{}"
            localhost = "https://w.test/{}"
            this-keyword-is-longer-than-32-ch = "https://w.test/{}"
            f = "file:///tmp/{}"
            g = "sig://home"
            h = "{}"
            i = 3
            "#,
        );
        let expected = [
            "[keywords] \"W\": a keyword is 1 to 32 lower-case letters",
            "[keywords] \"a.b\": a keyword",
            "[keywords] \"a b\": a keyword",
            "[keywords] \"\": a keyword",
            "[keywords] \"localhost\": a keyword",
            "[keywords] \"this-keyword-is-longer-than-32-ch\": a keyword",
            "[keywords] f: expected an http(s) URL, with {} where the query goes, not",
            "[keywords] g: expected an http(s) URL",
            "[keywords] h: expected an http(s) URL",
            "[keywords] i: expected an http(s) URL",
        ];
        for part in expected {
            assert!(
                problems.iter().any(|p| p.contains(part)),
                "{part:?} not in {problems:#?}"
            );
        }
        assert_eq!(problems.len(), expected.len(), "{problems:#?}");
        assert_problem(
            "version = 1\nkeywords = 3",
            "keywords: expected a [keywords] table",
        );
    }

    #[test]
    fn engine_settings_are_checked_against_what_each_engine_honors() {
        let config = parse(
            r#"
            version = 1
            [engines]
            default = "servo"
            [engines.servo]
            user-agent = "Mozilla/5.0 (X11; Linux x86_64) Sighurt/0.1"
            storage = "ephemeral"
            [engines.wasm]
            storage = "profile"
            "#,
        )
        .unwrap();
        let servo = config.engine_settings("servo");
        assert_eq!(
            servo.user_agent.as_deref(),
            Some("Mozilla/5.0 (X11; Linux x86_64) Sighurt/0.1")
        );
        assert_eq!(servo.storage, Storage::Ephemeral);
        assert_eq!(config.engine_settings("wasm"), EngineSettings::default());
        assert_eq!(config.engine_settings("demo"), EngineSettings::default());
        assert_eq!(config.notices(), [] as [String; 0]);

        let problems = problems(&format!(
            r#"
            version = 1
            [engines.servo]
            user-agent = "{}"
            storage = "kept"
            javascript = false
            [engines.wasm]
            user-agent = "Sighurt"
            [engines.demo]
            storage = "ephemeral"
            [engines.Servo]
            "#,
            "x".repeat(513)
        ));
        let expected = [
            "[engines.servo] user-agent: expected 1 to 512 printable ASCII characters, not",
            "[engines.servo] storage: expected \"profile\" or \"ephemeral\", not \"kept\"",
            "[engines.servo] javascript: unknown key (an engine's settings are user-agent, \
             storage, experimental-features, smooth-scroll, preferences)",
            "[engines.wasm] user-agent: the wasm engine can't honor it (it honors: storage)",
            "[engines.demo] storage: the demo engine can't honor it (it honors: none)",
            "[engines.Servo]: \"Servo\" is not an engine name",
        ];
        for part in expected {
            assert!(
                problems.iter().any(|p| p.contains(part)),
                "{part:?} not in {problems:#?}"
            );
        }
        assert_eq!(problems.len(), expected.len(), "{problems:#?}");
        // As TOML writes them: empty, a line break, a tab, a letter beyond ASCII, DEL.
        for agent in [r#""""#, r#""S\n""#, r#""S\t1""#, r#""S ä""#, r#""S\u007F""#] {
            assert_problem(
                &format!("version = 1\n[engines.servo]\nuser-agent = {agent}"),
                "[engines.servo] user-agent: expected 1 to 512 printable ASCII characters",
            );
        }
        // An engine the build doesn't have: the form is checked, and a notice says so.
        let wpe = "version = 1\n[engines.wpe]\nuser-agent = \"Sighurt\"\nstorage = \"ephemeral\"";
        assert_eq!(
            notices(wpe),
            ["[engines.wpe] is for an engine this build doesn't have (it has: demo, servo, wasm)"]
        );
        assert_problem(
            "version = 1\n[engines.wpe]\nstorage = 3",
            "[engines.wpe] storage: expected \"profile\" or \"ephemeral\", not 3",
        );
        // The rest of [engines] is checked as before.
        assert_problem(
            "version = 1\n[engines]\ndefualt = \"servo\"\n[engines.servo]\nstorage = \"profile\"",
            "[engines]: unknown field `defualt`",
        );
    }

    #[test]
    fn servo_preferences_are_checked_when_the_configuration_loads() {
        // Servo 0.7's `Preferences` field count. Update it when regenerating servo_prefs.rs.
        assert_eq!(servo_prefs::PREFERENCE_NAMES.len(), 172);
        assert_eq!(
            servo_prefs::PREFERENCE_NAMES.len(),
            servo_prefs::PREFERENCE_KINDS.len()
        );
        assert_eq!(servo_prefs::PREFERENCE_COUNT, 172);

        let config = parse(
            r#"
            version = 1
            [engines.servo]
            experimental-features = true
            [engines.servo.preferences]
            dom_adoptedstylesheet_enabled = true
            dom_intersection_observer_enabled = false
            layout_threads = 1
            thread_pool_workers_max = 4
            user_agent = "Sighurt"
            shell_background_color_rgba = [0, 0.0, 0, 1]
            "#,
        )
        .unwrap();
        let servo = config.engine_settings("servo");
        assert!(servo.experimental_features);
        assert!(!servo.smooth_scroll);
        assert_eq!(
            servo.preferences.get("dom_adoptedstylesheet_enabled"),
            Some(&ServoPrefValue::Bool(true))
        );
        assert_eq!(
            servo.preferences.get("dom_intersection_observer_enabled"),
            Some(&ServoPrefValue::Bool(false))
        );
        assert_eq!(
            servo.preferences.get("layout_threads"),
            Some(&ServoPrefValue::Int(1))
        );
        assert_eq!(
            servo.preferences.get("thread_pool_workers_max"),
            Some(&ServoPrefValue::Uint(4))
        );
        assert_eq!(
            servo.preferences.get("user_agent"),
            Some(&ServoPrefValue::String("Sighurt".into()))
        );
        assert_eq!(
            servo.preferences.get("shell_background_color_rgba"),
            Some(&ServoPrefValue::Rgba([0.0, 0.0, 0.0, 1.0]))
        );
        // Left out, both stay at Servo's own default for the switch: off, and no overrides.
        let defaults = parse("version = 1").unwrap().engine_settings("servo");
        assert!(!defaults.experimental_features);
        assert!(!defaults.smooth_scroll);
        assert!(defaults.preferences.is_empty());
        // Smooth scrolling is its own switch, off unless the file turns it on.
        let on = parse("version = 1\n[engines.servo]\nsmooth-scroll = true")
            .unwrap()
            .engine_settings("servo");
        assert!(on.smooth_scroll && !on.experimental_features);
        let off = parse("version = 1\n[engines.servo]\nsmooth-scroll = false")
            .unwrap()
            .engine_settings("servo");
        assert_eq!(off, EngineSettings::default());
        assert_eq!(
            problems("version = 1\n[engines.servo]\nsmooth-scroll = \"yes\""),
            ["[engines.servo] smooth-scroll: expected true or false, not \"yes\""]
        );
        // `false` written out is the same settings the engines start from.
        let written = parse("version = 1\n[engines.servo]\nexperimental-features = false")
            .unwrap()
            .engine_settings("servo");
        assert_eq!(written, EngineSettings::default());

        let problems = problems(
            r#"
            version = 1
            [engines.servo]
            experimental-features = "yes"
            [engines.servo.preferences]
            not_a_pref = true
            dom_adoptedstylesheet_enabled = "yes"
            layout_threads = 1.5
            thread_pool_workers_max = -1
            fonts_default = 3
            shell_background_color_rgba = [1, 1, 1]
            [engines.wasm]
            experimental-features = true
            [engines.wasm.preferences]
            dom_indexeddb_enabled = true
            [engines.demo]
            preferences = false
            "#,
        );
        let expected = [
            "[engines.servo] experimental-features: expected true or false, not \"yes\"",
            "[engines.servo.preferences] not_a_pref: unknown Servo preference",
            "[engines.servo.preferences] dom_adoptedstylesheet_enabled: expected true or false, \
             not \"yes\"",
            "[engines.servo.preferences] layout_threads: expected an integer, not 1.5",
            "[engines.servo.preferences] thread_pool_workers_max: expected an integer from 0 up, \
             not -1",
            "[engines.servo.preferences] fonts_default: expected a string, not 3",
            "[engines.servo.preferences] shell_background_color_rgba: expected an array of 4 \
             numbers, not [1, 1, 1]",
            "[engines.wasm] experimental-features: the wasm engine can't honor it (it honors: \
             storage)",
            "[engines.wasm] preferences: the wasm engine can't honor it (it honors: storage)",
            "[engines.demo] preferences: the demo engine can't honor it (it honors: none)",
        ];
        for part in expected {
            assert!(
                problems.iter().any(|p| p.contains(part)),
                "{part:?} not in {problems:#?}"
            );
        }
        assert_eq!(problems.len(), expected.len(), "{problems:#?}");
        // An engine the build lacks: the form is still checked.
        assert_problem(
            "version = 1\n[engines.wpe.preferences]\nnot_a_pref = true",
            "[engines.wpe.preferences] not_a_pref: unknown Servo preference",
        );
        let wpe = "version = 1\n[engines.wpe]\nexperimental-features = true\n\
                   [engines.wpe.preferences]\ndom_adoptedstylesheet_enabled = true";
        let config = parse(wpe).unwrap();
        assert!(config.engine_settings("wpe").experimental_features);
        assert!(config.notices().iter().any(|n| n.contains("doesn't have")));
    }

    #[test]
    fn the_download_folder_is_absolute_or_in_the_home_directory() {
        let directory = |text: &str| {
            parse(&format!("version = 1\n[downloads]\ndirectory = {text:?}"))
                .map(|config| config.downloads().map(Path::to_owned))
        };
        assert_eq!(directory("~/Hämtade"), Ok(Some("/home/me/Hämtade".into())));
        // A Unix path is absolute only on Unix.
        #[cfg(unix)]
        assert_eq!(directory("/srv/in"), Ok(Some("/srv/in".into())));
        for bad in ["Downloads", "./x", "~", "~other/x", ""] {
            let problems = directory(bad).unwrap_err().problems;
            assert_eq!(
                problems,
                [format!(
                    "[downloads] directory: {bad:?} is not an absolute path or one starting \
                     with ~/"
                )]
            );
        }
        // Without a home directory, ~/ means nothing.
        let homeless = Environment {
            home_dir: None,
            ..env()
        };
        let config = "version = 1\n[downloads]\ndirectory = \"~/x\"";
        let problems = Config::parse(Some(config), &homeless).unwrap_err().problems;
        assert_eq!(
            problems,
            ["[downloads] directory: \"~/x\" is in the home directory, which sig doesn't know"]
        );
        assert_problem(
            "version = 1\n[downloads]\nfolder = \"/x\"",
            "[downloads]: unknown field `folder`",
        );
    }

    #[test]
    fn the_session_is_restored_unless_the_file_says_not() {
        assert!(parse("version = 1\n[session]").unwrap().restore_session());
        let config = parse("version = 1\n[session]\nrestore = false").unwrap();
        assert!(!config.restore_session());
        assert_problem(
            "version = 1\n[session]\nrestore = \"no\"",
            "[session]: invalid type",
        );
        assert_problem(
            "version = 1\n[session]\nsave = false",
            "[session]: unknown field `save`",
        );
    }

    #[test]
    fn history_is_remembered_unless_the_file_says_not() {
        assert!(Config::default().remember_history());
        assert!(parse("version = 1\n[history]").unwrap().remember_history());
        let config = parse("version = 1\n[history]\nremember = false").unwrap();
        assert!(!config.remember_history());
        assert_problem(
            "version = 1\n[history]\nremember = 0",
            "[history]: invalid type",
        );
        assert_problem(
            "version = 1\n[history]\nmax = 10",
            "[history]: unknown field `max`",
        );
    }

    /// Clears [`set_starting_engine`] when the test ends, including on a panic. Cargo reuses
    /// the thread.
    struct ClearStarting;

    impl Drop for ClearStarting {
        fn drop(&mut self) {
            set_starting_engine(None);
        }
    }

    #[test]
    fn starting_engine_overrides_the_configured_default() {
        let mut env = env();
        env.starting_engine = Some("wasm".into());
        let servo = "version = 1\n[engines]\ndefault = \"servo\"";
        let config = Config::parse(Some(servo), &env).unwrap();
        assert_eq!(config.default_engine(), "wasm");
        // A reload that names another default keeps the run's engine.
        let demo = "version = 1\n[engines]\ndefault = \"demo\"";
        let again = Config::parse(Some(demo), &env).unwrap();
        assert_eq!(again.default_engine(), "wasm");
        // The field wins over the process-wide choice.
        let _keep = ClearStarting;
        set_starting_engine(Some("demo".into()));
        assert_eq!(
            Config::parse(Some(servo), &env).unwrap().default_engine(),
            "wasm"
        );
    }

    #[test]
    fn starting_engine_names_the_engines_it_can_be() {
        let mut env = env();
        env.starting_engine = Some("nope".into());
        assert_eq!(
            problems_of(&env, "version = 1"),
            [
                "--engine \"nope\": this build has no engine \"nope\" (available: demo, servo, \
              wasm)"
            ]
        );
        env.starting_engine = Some("demo".into());
        let enabled =
            "version = 1\n[engines]\ndefault = \"servo\"\nenabled = [\"servo\", \"wasm\"]";
        assert_eq!(
            problems_of(&env, enabled),
            ["--engine \"demo\": the demo engine is not enabled (available: servo, wasm)"]
        );
        // A file that is already invalid is reported as itself. The override is not a second
        // problem, and it does not reject the built-in fallback.
        env.starting_engine = None;
        let _keep = ClearStarting;
        set_starting_engine(Some("wasm".into()));
        assert!(Config::parse(Some("version = 1\nhome = \"not a url\""), &env).is_err());
        assert_eq!(Config::parse(None, &env).unwrap().default_engine(), "wasm");
    }

    #[test]
    fn a_rejected_starting_engine_fails_the_builtin_fallback_too() {
        let _keep = ClearStarting;
        let env = env();
        set_starting_engine(Some("demo".into()));
        let user = "version = 1\n[engines]\ndefault = \"servo\"\nenabled = [\"servo\"]";
        let rejected = Config::parse(Some(user), &env).unwrap_err();
        assert_eq!(
            rejected.problems(),
            ["--engine \"demo\": the demo engine is not enabled (available: servo)"]
        );
        // The windowed frontend then parses the built-in file, which enables every engine.
        let fallback = Config::parse(None, &env).unwrap_err();
        assert_eq!(fallback.problems(), rejected.problems());
        // No file at all: the built-in configuration enables it, so the run starts there.
        set_starting_engine(Some("wasm".into()));
        assert_eq!(Config::parse(None, &env).unwrap().default_engine(), "wasm");
        set_starting_engine(Some("nope".into()));
        let missing = Config::parse(None, &env).unwrap_err();
        assert_eq!(
            missing.problems(),
            [
                "--engine \"nope\": this build has no engine \"nope\" (available: demo, servo, \
              wasm)"
            ]
        );
        assert_eq!(
            Config::parse(None, &env).unwrap_err().problems(),
            missing.problems()
        );
    }

    fn problems_of(env: &Environment, user: &str) -> Vec<String> {
        Config::parse(Some(user), env)
            .expect_err("invalid")
            .problems
    }
}
