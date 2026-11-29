# Customization in 1.2.0: the experience as an argument, its commands, a mode by address

Status: being built on `r4-experience` (round 4, 29 November 2026). The design study is
`/data/sig-builds/test-out/round-1129/design/customization-study.md` (a read-only study of the
experience, the interface tree, the chrome API and a real user's configuration); the lead's
rulings on it are `RULINGS.md` beside it, and they win where the two differ. This document is the
part of both that is being built, as built, with the amendments of the independent review
(`reviews-customization-astra.md`, 14 findings, all adopted). Labels (computed text in both frontends, the study's
item 3, ruling F) are another lane's and are not described here.

## 0. The principle: questions, not events

A function of an experience is always the answer to a question the browser asks at a defined
point:

| Question | Asked when | Answer |
|---|---|---|
| What does this key do? (`custom`) | a bound key is pressed | commands, and whether the key passes |
| What does an unbound key do? (`Fallback::Custom`) | a key no binding has is pressed in the mode | the same |
| What does this command run? (`define_fn`) | the command is run: typed, bound, on a button | built-in commands |
| Which mode does this address start in? (`auto_on`) | the shown tab's committed address starts or stops matching | a mode (data, no function) |

It reads a bounded read-only view (`sighurt_api::keymap::Browser`) and returns data. An experience
never subscribes to events and never holds anything of the browser. Event reactions (the study's
H3) are rejected: a command is the user's (the runner may lift the typing hold and dismiss a file
choice, `crates/sighurt-core/src/commands.rs`), and a reaction to a page's event would hand pages
the clipboard, synthetic keys and the activation rules.

Question-shaped syntax is not itself the security boundary (review finding 14). The rule is: **no
function of an experience turns a non-user event into commands.** Every question the browser
asks outside a user's own key, command or click has a restricted result type (a mode, a text,
later perhaps a navigation policy), and the core owns the state the answer needs. Event-driven
*behaviour* is not excluded; event-driven *authority* is. Page data an experience reads (titles,
addresses, the hovered link) reaches a command only as an operand.

## 1. The philosophy, as it is true after this round

> Sighurt is a library and one value. `sig`'s `main` is one line, `run(configure())`, and the
> experience is yours: an ordinary Rust value, compiled into your `sig`, that holds the keys and
> modes, the commands and the interface. It is data and pure functions. A function of an
> experience is always the answer to a question the browser asks (what does this key do, what
> does this command run); it reads a read-only view and returns commands, and holds nothing of
> the browser. So everything the browser does is still a named command, however it was reached.
> The default experience is written with the same public API as yours; nothing in it is
> privileged. The configuration file is not a second system: it holds the plain settings and
> applies the same operations to the same value's data, live, for what you want to change
> without a rebuild. What the value cannot say, a chrome can: the drawing API the standard
> chrome is itself written against.

Adjusted from the study's §5: "or text" (what does this line say) becomes true when the labels
lane lands; `run` is in `main.rs`, not a library (ruling B). The settings are TOML only (the
study's item 6 is not in this round).

## 2. A: Part 5 withdrawn

`experience-2026-11-15.md` §5 (configurations as Wasm modules, loaded and reloaded at run time) is
withdrawn: the user wants Rust compiled into `sig`. Its purity rules stay, justified by the pure
core rather than a Wasm boundary: an experience is data and pure functions of a bounded view, and
holds no reference into the core. `sighurt-config`'s documentation, its `Cargo.toml` and the
README's licence paragraph no longer promise loadable modules.

## 3. B: the experience is an argument

Before: `sighurt-runtime` depended on `sighurt-config-example` and called its `configure()` each
time a frontend built its `Environment`, checking it for the window only. The library reached up
into the user's configuration, and editing the configuration recompiled the runtime, both
frontends and the browser.

Now:

```rust
// apps/sighurt-browser/src/main.rs
fn main() -> ExitCode { run(sighurt_config_example::configure()) }
fn run(experience: Experience) -> ExitCode { /* what main did */ }

// sighurt-runtime
pub struct Checked { /* the keys, the interface, the commands, the problems */ }
impl Checked { pub fn new(experience: Experience) -> Self; pub fn problems(&self) -> &[String]; }
```

- `sighurt-runtime` depends on the SDK (`sighurt-config`, for `Experience` and the default) and
  not on `sighurt-config-example`; it never calls `configure()`.
- `run` builds the experience once and checks it once (`Checked::new`): its keys in both
  frontends, its interface, its commands. The frontends' `Options` and `DumpOptions` carry the
  checked value to the registry, which hands it to `Environment`. The problems rule is
  unchanged: an experience with any problem is not used, the default runs, with a notice.
- `run` stays in `main.rs` (ruling B: the recover lane adds its supervisor to `main` at the same
  time).
- `configure()` stays the configuration crate's only required export: the old Nix patch replaces
  the whole `lib.rs` and exports nothing else. Which file was compiled in is optional metadata
  that `main` reads itself (`option_env!`), absent when the crate was patched the old way.
- **`SIGHURT_EXPERIENCE=/absolute/file.rs`** at build time compiles that file in. The file is a
  module with `pub fn experience() -> Experience` (the in-tree default is
  `extensions/sighurt-config-example/src/experience.rs`, the commented examples). The crate's
  build script writes `#[path = "/absolute/file.rs"] mod experience;` (the path escaped as a Rust
string literal) into `OUT_DIR` and sets
  the cfg `sighurt_experience`; `lib.rs` includes the stub under that cfg and declares
  `mod experience;` otherwise. A relative or missing path is a build error. The script says
  `rerun-if-env-changed=SIGHURT_EXPERIENCE`; rustc's dependency information covers the file
  itself, so touching it rebuilds the configuration crate and the binary only. The test scripts
  and Cargo integration tests unset the variable **before compiling**: the shared `target/` gets
  no differently configured `sig` under the same name.
- Validation is two steps (finding 11): the experience's own structure in both frontends first
  (`Experience::check`: keys, modes, interface, its commands' definitions; command references
  may name any command of `[commands]`' form, as `CommandSet::ANY` allows today); then, when
  the configuration file loads, every command reference against the merged catalogue (bundled
  TOML, the experience, the user's file). A Rust binding naming a command the user's TOML
  defines stays valid.
- **`sig --check-config`** prints which experience was compiled in and every problem of it (the
  original problems, even though a normal start would fall back to the default) and of the
  configuration file, for each frontend the build has, and exits non-zero when there is
  one. It runs before the crash supervisor, like `--dump` it is never supervised, and it starts
  no engine.
- The NixOS `postPatch` that overwrites `lib.rs` and writes `src/experience.rs` keeps working:
  it replaces the same two files, and the build script does nothing when the variable is unset.

## 4. C: SDK ergonomics, and caught panics

From the real user file (the study's item 2):

```rust
impl<const N: usize> IntoAction for [&str; N]           // and Vec<&str>: commands as text
impl From<Command> for Outcome; impl From<Vec<Command>> for Outcome;
impl From<Option<Command>> for Outcome                    // None: taken, nothing runs
pub fn custom<O: Into<Outcome>>(describe: &str,
    run: impl Fn(&dyn Browser) -> O + Send + Sync + 'static) -> Custom
trait Browser { fn active(&self) -> Option<TabInfo<'_>>;  // provided: the selected tab
                fn mode(&self) -> &str; }                  // provided (""); the core gives it
impl Mode { pub fn strict(name) -> Self }                 // gives the page no text, takes unbound keys
impl Tables<'_> { pub fn indicator(..); pub fn page_text(..); pub fn unmatched(..); }
impl Experience { pub fn check(&self) -> Vec<String> }    // keys in both frontends, interface, commands
pub fn close_tabs_where(browser, close: impl Fn(usize, usize) -> bool) -> Vec<Command>
```

```rust
keys.add_mode(Mode::strict("engine").indicator("ENGINE"));
keys.mode("engine").bind("s", ["page.open-in servo", "input.mode normal"]);
fn copy_title(b: &dyn Browser) -> Option<Command> {
    Some(Command::ClipboardCopy(b.active()?.title?.to_owned()))
}
```

Every addition is additive: the real user file compiles unchanged.

**Caught panics** (findings 1 and 4). One helper, `sighurt_core::guard`, calls a user's function
(a custom action, a mode's fallback, a computed command, and the labels lane's labels):

```rust
pub fn guard<R>(describe: &str, f: impl FnOnce() -> R) -> Result<R, Panicked>;
pub fn guarded() -> bool;   // whether this thread is inside a guarded call now
```

- It sets a scoped thread-local marker around the call and catches only the invocation. Inside
  the marker the terminal's panic hooks (`term/session.rs` on Unix, `term/console.rs` on Windows)
  do not restore the terminal, and `main`'s hook logs only that a configuration function
  panicked, never the payload (which may hold page text); the payload is dropped.
- The caller gets an ordinary outcome: a key is taken with no commands, a computed command runs
  nothing; its own bookkeeping (the engine's sequence, the consumed keys) finishes as for any
  key. A notice names the function's description.
- The contract is narrow: state the function captured is not rolled back, and a destructor that
  panics during unwinding or a panicking hook can still abort. A `&title[..20]` on a multibyte
  title no longer takes the browser down.
- The native browser keeps unwinding panics in every profile; Wasm guests are built apart.

## 5. D: commands of the experience

```rust
impl CommandsBuilder {
    pub fn define(&mut self, name: &str, commands: impl IntoCommands) -> &mut Self;
    pub fn define_fn(&mut self, name: &str, describe: &str,
        run: impl Fn(&str, &dyn Browser) -> Vec<Command> + Send + Sync + 'static) -> &mut Self;
}
sig.commands.define("help", "tab.new sig://help");      // the default experience owns it
sig.commands.define_fn("up", "up one directory", |_, b| go_up(b));
sig.keys.normal().bind("g u", "up");
// then live, in config.toml:  "g u" = "up"   and typed:  :up
```

- A command of the experience is what a `[commands]` alias is, named in Rust: typed on the `:`
  line, bound from TOML `[keys]` or a mouse button, bound in the experience, listed on the help
  page. `define` runs 1 to 8 built-in commands; `define_fn` computes them when the command is
  run, from its argument (`name argument`, the rest of the line, empty when there is none) and
  the `Browser` view.
- The API as built: `sighurt_api::commands::{Definition, CustomCommand, CommandFn, MAX_DEFINED,
  MAX_ALIAS_STEPS, MAX_COMPUTED}` (`Definition::Alias(Vec<Command>)`, `Definition::Computed {
  describe, run }`, `Definition::computed(describe, f)`, `takes_argument`, `describe`);
  `sighurt_config::commands::{CommandsBuilder, IntoCommands}` (`define`, `define_fn`, `value`,
  `problems`, `check`), reached as `Experience::commands`; `Environment::commands`;
  `Config::command(name) -> Option<&Definition>`, `Config::commands()`,
  `Config::custom_commands() -> Vec<CustomCommand>`.
- `Command::Custom(name, argument)` carries the argument. Parsing gets descriptors (finding 8): a
  static alias takes no argument (as today), a computed command one optional argument. The
  canonical argument has its edges trimmed and interior whitespace kept, with no quoting and no
  `;`. `CommandSet::with_custom` stays the legacy no-argument constructor; a second one takes
  descriptors, and both window chromes and the terminal build their parsers from descriptors.
  Built-ins parse first; reserved areas and names stay refused.
- **Evaluated at its execution position** (finding 2): a computed command sees the browser as
  the commands before it left it (`["tab.next", "copy-title"]` copies the new tab's title); it
  is never expanded eagerly with the rest of the binding. Its whole result is validated before
  any of it runs (at most 64 built-in commands, no custom command inside): an invalid result
  runs nothing and is a notice. Key actions (`custom`) keep their before-the-press view.
- Repeat (finding 9): a computed command never repeats on a held key; a static definition keeps
  today's rule (no mode switch anywhere in it). The classification never calls the function;
  the repeats and the release of a consumed press stay consumed.
- Precedence keeps provenance (finding 10): bundled defaults < the experience < the user's own
  file. The bundled `help` alias does not override an experience's `help`; the user's file
  does, arity included, and arguments are checked again when the command runs after a reload.
  An alias body is parsed against the built-ins only (no alias of an alias, as before).
- `help` is defined by the default experience and still by `default-config.toml`, with the same
  meaning, so a file that relies on either keeps working.

## 6. E: a mode by address

```rust
sig.keys.mode("passthrough").auto_on("https://docs.google.com");   // Tables::auto_on
// sighurt_api::keymap::Mode { auto_on: Vec<UrlPattern>, .. }, at most MAX_AUTO_ON (64)
// sighurt_core::keys::Engine::reconcile(&mut self, tab: Option<TabId>, address: Option<&str>) -> bool
```

`Mode::auto_on` holds `UrlPattern`s, the one address rule. The core calls the key engine's
`reconcile` in `settle` with the shown tab and its committed address (`shown(..).url`, the
address a computed action sees as `TabInfo::url`), before it derives the page's text input and
the indicator; the engine keeps the interval and the ownership by mode name, so a reload of the
configuration keeps them. The question is "which mode does this
address start in?":

- The trigger (finding 5) is the shown tab's **committed address** changing, tracked on its own
  (a same-document commit such as `pushState` changes the address and keeps the document), or
  the shown tab changing: the final address after redirects, never a pending one. The answer is
  the mode whose pattern is the most specific match for that address, or none.
- Ownership is explicit (finding 6). An interval is `(TabId, winning mode)`. Entering one saves
  the baseline (the mode current then) and owns the mode. When the interval ends and is still
  owned, the baseline is restored *before* the next interval is entered, so normal → A → B →
  unmatched ends in normal, not A. A manual switch (`input.mode`, from anywhere) clears
  ownership: a user who left the mode stays where they went, and nothing bounces back while the
  same interval continues; a reload of the same address re-enters nothing. A saved mode that no
  longer exists resolves to the initial mode; keys without any `auto_on` (`[input] keymap =
  "bindings"`) discard all automatic state.
- The switch is the key engine's internal one, never `run_command` (finding 7), which would
  dismiss a pending file choice: it drops an unfinished sequence, lifts no typing hold, grants
  no activation, and never gives typing back to a page whose tab came to the front by itself.
  While the address line or the find field has the keyboard the line's table keeps applying and
  the editor's text is untouched: only the latent page mode changes.
- Reconciliation happens **before** the update derives the page's text-input state and the mode
  indicator (finding 3), so both describe the new mode in the same update.
- Two modes claiming the same pattern is a problem of the experience (`Keys::check`). Two
  different patterns of equal specificity never match the same address (equal specificity and a
  common match means the same host and the same path), so the ruling's "then the mode defined
  later" never decides in a checked experience.
- The help page lists a mode's patterns with the mode. TOML does not get it in this round.

## 7. Not in this round

Settings from Rust (study item 6: the lead asks the user first), a user crate owning `main` out
of tree (the seven gaps under H1), event reactions, a Pen component in the tree, folding the line
chrome in, and removing or renaming any TOML table or value: nothing a user wrote changes
meaning in 1.2.0.
