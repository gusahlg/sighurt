//! The commands of an experience (docs/rewrite/customization-2026-11-29.md, D): what
//! `[commands]` defines in the configuration file, named in Rust ([`CommandsBuilder::define`]),
//! and commands computed when they run ([`CommandsBuilder::define_fn`]). Either is typed on
//! the `:` line, bound in the experience or the file's `[keys]`, put on a mouse button and
//! listed on the help page. The file's `[commands]` override them by name.
//!
//! Must not own: running them (the core's), or a command of its own kind: what one runs is
//! built-in [`Command`]s.

use std::collections::BTreeMap;

use sighurt_api::commands::{
    is_custom_name, Command, CommandSet, Definition, AREAS, MAX_ALIAS_STEPS, MAX_DEFINED,
};
use sighurt_api::keymap::{Browser, Keys};

/// The commands of an experience, being written.
#[derive(Clone, Debug, Default)]
pub struct CommandsBuilder {
    defined: BTreeMap<String, Definition>,
    problems: Vec<String>,
}

impl CommandsBuilder {
    /// Defines `name` (1 to 32 lower-case letters, digits and dashes, not a command area) as
    /// `commands`: 1 to 8 built-in commands, run in order, as a `[commands]` alias. It takes no
    /// argument. Defining a name again replaces it.
    pub fn define(&mut self, name: &str, commands: impl IntoCommands) -> &mut Self {
        let written = format!("define({name:?})");
        match commands.into_commands() {
            Ok(commands) if (1..=MAX_ALIAS_STEPS).contains(&commands.len()) => {
                self.insert(name, &written, Definition::Alias(commands))
            }
            Ok(_) => self.problems.push(format!(
                "{written}: a command runs 1 to {MAX_ALIAS_STEPS} built-in commands"
            )),
            Err(error) => self.problems.push(format!("{written}: {error}")),
        }
        self
    }

    /// Defines `name` as the commands `run` computes when the command runs, from its argument
    /// (the rest of the line, trimmed; empty when there is none) and what the browser shows
    /// then, described as `describe` on the help page. It returns built-in commands only, at
    /// most 64; anything else runs nothing and is a notice, and so is a panic. It does no I/O
    /// and reads no clock; what it reads of a page it passes on only as a command's operand. A
    /// held key never repeats it.
    pub fn define_fn(
        &mut self,
        name: &str,
        describe: &str,
        run: impl Fn(&str, &dyn Browser) -> Vec<Command> + Send + Sync + 'static,
    ) -> &mut Self {
        let written = format!("define_fn({name:?})");
        self.insert(name, &written, Definition::computed(describe, run));
        self
    }

    /// The commands defined so far, by name.
    pub fn value(&self) -> &BTreeMap<String, Definition> {
        &self.defined
    }

    /// The problems noted so far, one line each.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// Everything wrong with these commands for `keys`, the experience's keys: the problems
    /// noted, more than [`MAX_DEFINED`] of them, and a mode switch to a mode `keys` lacks.
    pub fn check(&self, keys: &Keys) -> Vec<String> {
        let mut problems = self.problems.clone();
        if self.defined.len() > MAX_DEFINED {
            problems.push(format!(
                "commands: at most {MAX_DEFINED} commands, not {}",
                self.defined.len()
            ));
        }
        for (name, definition) in &self.defined {
            let Definition::Alias(commands) = definition else {
                continue;
            };
            for command in commands {
                if let Command::InputMode(mode) = command {
                    if keys.mode(mode).is_none() {
                        problems.push(format!(
                            "command {name} runs {command}, but there is no mode {mode:?}"
                        ));
                    }
                }
            }
        }
        problems
    }

    fn insert(&mut self, name: &str, written: &str, definition: Definition) {
        if !is_custom_name(name) {
            self.problems.push(format!(
                "{written}: a command's name is 1 to 32 lower-case letters, digits and dashes, \
                 with no dot, and not {}",
                AREAS.join(", ")
            ));
            return;
        }
        if let Definition::Alias(commands) = &definition {
            if let Some(custom) = commands.iter().find(|c| matches!(c, Command::Custom(..))) {
                self.problems.push(format!(
                    "{written}: {custom} is no built-in command (a command runs built-in ones)"
                ));
                return;
            }
        }
        self.defined.insert(name.to_owned(), definition);
    }
}

/// What [`CommandsBuilder::define`] takes: built-in commands, as values or as the
/// configuration file writes them.
pub trait IntoCommands {
    /// The commands, or why there are none (a text that doesn't parse as a built-in command).
    fn into_commands(self) -> Result<Vec<Command>, String>;
}

/// The built-in commands only: a command of the configuration's own is unknown here.
fn builtin(text: &str) -> Result<Command, String> {
    CommandSet::ANY.with_custom(&[]).parse(text)
}

impl IntoCommands for Command {
    fn into_commands(self) -> Result<Vec<Command>, String> {
        Ok(vec![self])
    }
}

impl IntoCommands for Vec<Command> {
    fn into_commands(self) -> Result<Vec<Command>, String> {
        Ok(self)
    }
}

impl<const N: usize> IntoCommands for [Command; N] {
    fn into_commands(self) -> Result<Vec<Command>, String> {
        Ok(self.into())
    }
}

impl IntoCommands for &str {
    fn into_commands(self) -> Result<Vec<Command>, String> {
        Ok(vec![builtin(self)?])
    }
}

impl IntoCommands for String {
    fn into_commands(self) -> Result<Vec<Command>, String> {
        self.as_str().into_commands()
    }
}

impl<const N: usize> IntoCommands for [&str; N] {
    fn into_commands(self) -> Result<Vec<Command>, String> {
        self.iter().map(|text| builtin(text)).collect()
    }
}

impl IntoCommands for Vec<&str> {
    fn into_commands(self) -> Result<Vec<Command>, String> {
        self.iter().map(|text| builtin(text)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Experience;

    #[test]
    fn commands_are_defined_checked_and_replaced() {
        let mut sig = Experience::default();
        sig.commands
            .define("work", ["tab.new https://a.test", "tab.new https://b.test"])
            .define("zoom-mode", "input.mode zoom")
            .define("Bad", "tab.new")
            .define("tab", "tab.new")
            .define("nested", "help")
            .define("empty", Vec::<Command>::new())
            .define("many", ["tab.new"; 9])
            .define_fn("gh", "a GitHub repository", |argument, _| {
                vec![Command::PageOpen(format!("https://github.com/{argument}"))]
            });
        let problems = sig.check();
        let expected = [
            "define(\"Bad\"): a command's name",
            "define(\"tab\"): a command's name",
            "define(\"nested\"): unknown command \"help\"",
            "define(\"empty\"): a command runs 1 to 8",
            "define(\"many\"): a command runs 1 to 8",
            "command zoom-mode runs input.mode zoom, but there is no mode \"zoom\"",
        ];
        assert_eq!(problems.len(), expected.len(), "{problems:#?}");
        for (problem, part) in problems.iter().zip(expected) {
            assert!(problem.contains(part), "{part:?} not in {problem:?}");
        }
        let defined = sig.commands.value();
        assert!(!defined["work"].takes_argument());
        assert!(defined["gh"].takes_argument());
        assert_eq!(defined["help"].describe(), "tab.new sig://help");
        // Defining again replaces.
        sig.commands.define("work", "tab.reopen");
        assert_eq!(
            sig.commands.value()["work"],
            Definition::Alias(vec![Command::TabReopen])
        );
    }
}
