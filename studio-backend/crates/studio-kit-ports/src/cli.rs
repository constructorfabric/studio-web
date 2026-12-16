//! The command-line port (ADR-0079 §4): a `studio-backend` subcommand a kit
//! brings, registered in its own crate with
//! `inventory::submit! { studio_kit_ports::cli::CliCommand { … } }`.
//!
//! The core collects them and adds each to its command line. A command runs
//! before the configuration is read: no profile, no database, no listener
//! (the build Job's steps, the Research emulator).

/// A command a kit brings to the `studio-backend` command line.
pub struct CliCommand {
    /// Where it is listed among the kits' commands, lowest first.
    pub order: u16,
    /// The command as clap reads it: its name, arguments and help.
    pub command: fn() -> clap::Command,
    /// Run it with what was parsed.
    pub run: fn(&clap::ArgMatches) -> anyhow::Result<()>,
}

inventory::collect!(CliCommand);
