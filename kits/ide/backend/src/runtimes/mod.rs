//! The IDEs a session can run, as this kit registers them through the core's
//! IDE runtime port (`studio_kit_ports::ide::IdeRuntime`, ADR-0080): Theia,
//! the default, and VS Code. studio-session launches and reaches whichever
//! the deployment names; the core names neither.
//!
//! Compiled whatever the features: a session launches whether or not the
//! bridge gear (`theia-bridge`) is linked.

mod theia;
mod vscode;

#[cfg(test)]
mod tests;
