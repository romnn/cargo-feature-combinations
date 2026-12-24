//! What a run reports, and when it ends.

use assert_fs::TempDir;
use assert_fs::prelude::*;
use color_eyre::eyre;
use indoc::{formatdoc, indoc};
use std::fs::File;
use std::process::{Command, Stdio};

mod common;
use common::single_crate;

fn cargo_fc(package: &TempDir, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cargo-fc"));
    command
        .arg("fc")
        .args(args)
        .env_remove("CARGO_TERM_COLOR")
        .env_remove("CARGO_TERM_QUIET")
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
        package.child("src/lib.rs").write_str("fn unused() {}\n")?;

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

/// The program leaves a process behind that holds on to its output until the test lets it go.
#[test_util::test]
fn a_row_ends_when_its_cargo_process_exits() -> eyre::Result<()> {
    let package = package("app", "")?;
    package.child("src/main.rs").write_str(indoc! {r#"
        use std::path::Path;
        use std::process::Command;
        use std::time::Duration;

        fn main() {
            if std::env::args().len() > 1 {
                for _ in 0..600 {
                    if Path::new("release").exists() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                std::fs::write("gave-up", "").unwrap();
                return;
            }
            let program = std::env::current_exe().unwrap();
            Command::new(program).arg("stay").spawn().unwrap();
            eprintln!("the program is done");
        }
    "#})?;
    let stderr = package.child("stderr.txt");

    // The process left behind also inherits stdout, so that must not be a pipe of this test.
    let status = cargo_fc(&package, &["run"])
        .stdout(Stdio::null())
        .stderr(File::create(stderr.path())?)
        .status()?;
    let waited = package.child("gave-up").path().exists();
    package.child("release").write_str("")?;

    assert!(status.success());
    assert!(!waited, "cargo-fc waited for the process left behind");
    let stderr = std::fs::read_to_string(stderr.path())?;
    assert!(stderr.contains("the program is done"), "{stderr}");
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
