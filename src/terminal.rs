//! The output streams of cargo-fc, colored when Cargo would color its own.

use color_eyre::config::{HookBuilder, Theme};
use color_eyre::eyre;
use std::io::{self, IsTerminal};
use termcolor::{ColorChoice, StandardStream, WriteColor as _};

pub(crate) fn stdout() -> StandardStream {
    StandardStream::stdout(color_choice(&io::stdout()))
}

pub(crate) fn stderr() -> StandardStream {
    StandardStream::stderr(color_choice(&io::stderr()))
}

/// Installs the reports of errors and panics, which go to stderr and are colored like it.
pub(crate) fn install_error_reports() -> eyre::Result<()> {
    let theme = if stderr().supports_color() {
        Theme::dark()
    } else {
        Theme::new()
    };
    HookBuilder::default().theme(theme).install()
}

/// Colors a terminal, and nothing else, unless `CARGO_TERM_COLOR` decides.
///
/// [`ColorChoice::Auto`] goes by `TERM` and `NO_COLOR` alone.
fn color_choice(stream: &impl IsTerminal) -> ColorChoice {
    match std::env::var("CARGO_TERM_COLOR").as_deref() {
        Ok("always") => ColorChoice::Always,
        Ok("never") => ColorChoice::Never,
        _ if stream.is_terminal() => ColorChoice::Auto,
        _ => ColorChoice::Never,
    }
}
