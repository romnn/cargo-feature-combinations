//! The output streams of cargo-fc, colored when Cargo would color its own.

use std::io::{self, IsTerminal};
use termcolor::{ColorChoice, StandardStream};

pub(crate) fn stdout() -> StandardStream {
    StandardStream::stdout(color_choice(&io::stdout()))
}

pub(crate) fn stderr() -> StandardStream {
    StandardStream::stderr(color_choice(&io::stderr()))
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
