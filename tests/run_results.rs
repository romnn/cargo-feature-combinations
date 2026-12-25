//! What a run reports.

use assert_fs::TempDir;
use assert_fs::prelude::*;
use color_eyre::eyre;
use indoc::formatdoc;
use std::process::Command;

mod common;
use common::single_crate;

fn cargo_fc(package: &TempDir, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cargo-fc"));
    command
        .arg("fc")
        .args(args)
        .env_remove("CARGO_TERM_COLOR")
        .env_remove("CARGO_TERM_QUIET")
        // A terminal that shows color, so that only a pipe can be the reason for none.
        .env("TERM", "xterm-256color")
        .env_remove("NO_COLOR")
        .env_remove("RUSTFLAGS")
        .current_dir(package.path());
    command
}

fn package(name: &str, config: &str) -> eyre::Result<TempDir> {
    single_crate(&formatdoc! {r#"
        [package]
        name = "{name}"
        version = "0.1.0"
        edition = "2021"

        [package.metadata.cargo-fc]
        {config}
    "#})
}

/// A run that starts nothing would look like a check that passed.
#[test_util::test]
fn a_run_without_any_combination_fails() -> eyre::Result<()> {
    for (config, args, reason) in [
        (
            "no_empty_feature_set = true",
            &["check"][..],
            "no feature combination is left for `app`",
        ),
        (
            "",
            &["check", "--exclude", "app"],
            "every package is excluded or skipped",
        ),
        (
            r#"exclude_packages = ["app"]"#,
            &["check"],
            "every package is excluded or skipped",
        ),
    ] {
        let package = package("app", config)?;

        let output = cargo_fc(&package, args).output()?;

        assert!(!output.status.success(), "{config} {args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(reason), "{config} {args:?}: {stderr}");
    }
    Ok(())
}

/// Cargo leaves out its own count when it is quiet, but still shows the warning.
#[test_util::test]
fn a_shown_warning_counts_also_when_cargo_is_quiet() -> eyre::Result<()> {
    for args in [
        &["check"][..],
        &["check", "-q"],
        &["check", "-q", "--message-format", "short"],
    ] {
        let package = package("app", "")?;
        // The compiler quotes the text of the line that Cargo prints unless it is quiet.
        package
            .child("src/lib.rs")
            .write_str(r#"pub fn f() { let unused = "    Finished "; }"#)?;

        let output = cargo_fc(&package, &[&["--pedantic"], args].concat()).output()?;

        assert!(!output.status.success(), "{args:?}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains("0 errors, 1 warnings"),
            "{args:?}: {stdout}"
        );
    }
    Ok(())
}

/// An error report has no escape codes in a pipe either.
#[test_util::test]
fn an_error_report_is_colored_only_on_request() -> eyre::Result<()> {
    let package = package("app", "")?;

    for (color, expected) in [("auto", false), ("always", true)] {
        let output = cargo_fc(&package, &["check", "-p", "missing"])
            .env("CARGO_TERM_COLOR", color)
            .output()?;

        assert_eq!(output.stderr.contains(&b'\x1b'), expected, "{color}");
    }
    Ok(())
}

/// Neither stream has escape codes in a pipe, unless Cargo's variable asks for them.
#[test_util::test]
fn color_goes_to_a_pipe_only_on_request() -> eyre::Result<()> {
    let package = package("app", "")?;
    package.child("src/lib.rs").write_str("fn unused() {}\n")?;

    for args in [&["check"][..], &["--diagnostics-only", "check"]] {
        for (color, expected) in [
            (None, false),
            (Some("never"), false),
            (Some("always"), true),
        ] {
            let mut command = cargo_fc(&package, args);
            if let Some(color) = color {
                command.env("CARGO_TERM_COLOR", color);
            }

            let output = command.output()?;

            for stream in [&output.stdout, &output.stderr] {
                assert_eq!(
                    stream.contains(&b'\x1b'),
                    expected,
                    "{args:?} {color:?}: {}",
                    String::from_utf8_lossy(stream)
                );
            }
        }
    }
    Ok(())
}
