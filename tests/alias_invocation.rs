//! End-to-end checks of where each invocation runs and how it selects its
//! package, through the real `cargo-fc` binary and a driver that records its
//! argv instead of building.

#![cfg(unix)]

use assert_fs::TempDir;
use assert_fs::prelude::*;
use cargo_feature_combinations::target::{CargoTargets, TargetEnvironment};
use color_eyre::eyre;
use indoc::{formatdoc, indoc};
use similar_asserts::assert_eq as sim_assert_eq;
use std::path::{Path, PathBuf};
use std::process::Command;

/// One recorded driver invocation.
#[derive(Debug, PartialEq)]
struct Recorded {
    cwd: PathBuf,
    args: Vec<String>,
}

/// A workspace whose members sit at different depths, a standalone tool
/// package next to it, and a recording driver.
struct Fixture {
    temp: TempDir,
}

impl Fixture {
    fn new() -> eyre::Result<Self> {
        let temp = TempDir::new()?;
        temp.child("ws/Cargo.toml").write_str(indoc! {r#"
            [workspace]
            members = ["crates/a", "crates/deep/nested/b"]
            resolver = "2"
        "#})?;
        for (name, dir) in [("a", "crates/a"), ("b", "crates/deep/nested/b")] {
            temp.child(format!("ws/{dir}/Cargo.toml"))
                .write_str(&formatdoc! {r#"
                    [package]
                    name = "{name}"
                    version = "0.1.0"
                    edition = "2021"
                "#})?;
            temp.child(format!("ws/{dir}/src/lib.rs")).write_str("")?;
        }
        temp.child("outside").create_dir_all()?;
        temp.child("cargo-home").create_dir_all()?;

        let driver = temp.child("record-driver");
        driver.write_str(indoc! {r#"
            #!/bin/sh
            {
                printf 'cwd=%s\n' "$(pwd -P)"
                for arg in "$@"; do printf 'arg=%s\n' "$arg"; done
                printf 'end\n'
            } >> "$FC_RECORD"
        "#})?;
        std::fs::set_permissions(
            driver.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )?;
        Ok(Self { temp })
    }

    fn path(&self, relative: &str) -> eyre::Result<PathBuf> {
        Ok(self.temp.path().canonicalize()?.join(relative))
    }

    fn write_alias_config(&self, body: &str) -> eyre::Result<()> {
        self.temp.child("ws/.cargo/config.toml").write_str(body)?;
        Ok(())
    }

    /// Runs `cargo fc --driver <recorder> <args>` from `cwd` and returns the
    /// recorded invocations.
    fn run(&self, cwd: &Path, env: &[(&str, &str)], args: &[&str]) -> eyre::Result<Vec<Recorded>> {
        let record = self.temp.child("record.txt");
        if record.path().exists() {
            std::fs::remove_file(record.path())?;
        }
        let mut command = Command::new(env!("CARGO_BIN_EXE_cargo-fc"));
        command
            .current_dir(cwd)
            .arg("fc")
            .arg("--driver")
            .arg(self.temp.child("record-driver").path())
            .args(args)
            // An empty `$CARGO_HOME` keeps the user's global aliases out.
            .env("CARGO_HOME", self.temp.child("cargo-home").path())
            .env("FC_RECORD", record.path())
            .env_remove("CARGO_ALIAS_TOOL")
            .env_remove("CARGO_ALIAS_LINT")
            .env_remove("CARGO_BUILD_TARGET")
            .envs(env.iter().copied());
        let output = command.output()?;
        assert!(
            output.status.success(),
            "cargo-fc failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        parse_records(&std::fs::read_to_string(record.path())?)
    }
}

fn parse_records(contents: &str) -> eyre::Result<Vec<Recorded>> {
    let mut records = Vec::new();
    let mut cwd = None;
    let mut args = Vec::new();
    for line in contents.lines() {
        if let Some(value) = line.strip_prefix("cwd=") {
            cwd = Some(PathBuf::from(value));
        } else if let Some(value) = line.strip_prefix("arg=") {
            args.push(value.to_string());
        } else if line == "end" {
            let cwd = cwd
                .take()
                .ok_or_else(|| eyre::eyre!("record without cwd"))?;
            records.push(Recorded {
                cwd,
                args: std::mem::take(&mut args),
            });
        }
    }
    Ok(records)
}

/// Regression test for #23: a cwd-relative path in an alias body resolves
/// against the invocation directory for members at every depth.
#[test_util::test]
fn relative_alias_path_resolves_from_invocation_directory() -> eyre::Result<()> {
    let fixture = Fixture::new()?;
    fixture.write_alias_config(indoc! {r#"
        [alias]
        tool = "run --manifest-path ../tool/Cargo.toml --"
    "#})?;
    let ws = fixture.path("ws")?;

    let records = fixture.run(&ws, &[], &["tool"])?;

    // Every row runs from `ws/`, keeps the alias path as written, and hands the
    // wrapped tool the planned member after the alias `--`.
    let expected: Vec<(PathBuf, Vec<String>)> = ["crates/a", "crates/deep/nested/b"]
        .iter()
        .map(|dir| {
            let manifest = ws.join(dir).join("Cargo.toml");
            (
                ws.clone(),
                [
                    "run",
                    "--manifest-path",
                    "../tool/Cargo.toml",
                    "--",
                    "--manifest-path",
                    &manifest.to_string_lossy(),
                    "--no-default-features",
                    "--features=",
                ]
                .map(String::from)
                .to_vec(),
            )
        })
        .collect();
    let actual: Vec<_> = records.into_iter().map(|r| (r.cwd, r.args)).collect();
    sim_assert_eq!(actual, expected);
    Ok(())
}

/// Cargo drops a global flag in front of an alias, so an alias that names a wrapper alias behind
/// one runs as the wrapper does, with the generated args behind its `--`.
#[test_util::test]
fn alias_behind_a_global_flag_runs_as_the_alias_it_names() -> eyre::Result<()> {
    let fixture = Fixture::new()?;
    fixture.write_alias_config(indoc! {r#"
        [alias]
        tool = "run --manifest-path ../tool/Cargo.toml --"
        quiet-tool = "--quiet tool"
    "#})?;
    let ws = fixture.path("ws")?;

    let direct = fixture.run(&ws, &[], &["tool"])?;
    let behind_flag = fixture.run(&ws, &[], &["quiet-tool"])?;

    sim_assert_eq!(behind_flag, direct);
    Ok(())
}

/// `-C <dir>` moves the whole run, as it does for Cargo: the workspace, its aliases, and a relative
/// manifest path are looked up from there.
#[test_util::test]
fn directory_flag_moves_the_whole_run() -> eyre::Result<()> {
    let fixture = Fixture::new()?;
    fixture.write_alias_config(indoc! {r#"
        [alias]
        tool = "check --lib"
    "#})?;
    // The directory it starts in is a package as well, with the same name.
    let outside = fixture.temp.child("outside");
    outside.child("Cargo.toml").write_str(indoc! {r#"
        [package]
        name = "a"
        version = "0.2.0"
        edition = "2021"
    "#})?;
    outside.child("src/lib.rs").write_str("")?;
    let ws = fixture.path("ws")?;
    let outside = fixture.path("outside")?;

    let expected = fixture.run(&ws, &[], &["-p", "a", "tool"])?;
    for args in [
        &["-C", "../ws", "-p", "a", "tool"][..],
        &["-C../ws", "-p", "a", "tool"],
        &["-C=../ws", "-p", "a", "tool"],
        &[
            "--manifest-path",
            "crates/a/Cargo.toml",
            "-C",
            "../ws",
            "tool",
        ],
    ] {
        sim_assert_eq!(fixture.run(&outside, &[], args)?, expected);
    }
    Ok(())
}

/// A `CARGO_ALIAS_<NAME>` variable overrides the config-file alias, as in Cargo.
#[test_util::test]
fn env_alias_overrides_config_alias() -> eyre::Result<()> {
    let fixture = Fixture::new()?;
    fixture.write_alias_config(indoc! {r#"
        [alias]
        tool = "run --manifest-path ../tool/Cargo.toml --"
    "#})?;
    let ws = fixture.path("ws")?;

    let records = fixture.run(
        &ws,
        &[(
            "CARGO_ALIAS_TOOL",
            "run --manifest-path /abs/tool/Cargo.toml -- from-env",
        )],
        &["-p", "a", "tool"],
    )?;

    let [record] = records.as_slice() else {
        eyre::bail!("expected one invocation, got {records:?}");
    };
    sim_assert_eq!(
        record.args.get(..5),
        Some(
            [
                "run",
                "--manifest-path",
                "/abs/tool/Cargo.toml",
                "--",
                "from-env"
            ]
            .map(String::from)
            .as_slice()
        )
    );
    Ok(())
}

/// The package selection of an alias decides which rows there are, and stays out of each row.
#[test_util::test]
fn alias_package_selection_stays_out_of_the_rows() -> eyre::Result<()> {
    let fixture = Fixture::new()?;
    fixture.write_alias_config(indoc! {r#"
        [alias]
        localcheck = "check --manifest-path Cargo.toml --workspace --exclude a"
    "#})?;
    let ws = fixture.path("ws")?;

    let typed = fixture.run(&ws, &[], &["check", "--exclude", "a"])?;
    let alias = fixture.run(&ws, &[], &["localcheck"])?;

    sim_assert_eq!(alias.len(), 1);
    sim_assert_eq!(alias, typed);
    Ok(())
}

/// From outside the workspace, a wrapper alias's outer `cargo run` gets the
/// manifest cargo-fc was given, and the wrapped command gets the package.
#[test_util::test]
fn wrapper_alias_outside_workspace_uses_cargo_fc_manifest() -> eyre::Result<()> {
    let fixture = Fixture::new()?;
    let outside = fixture.path("outside")?;
    let manifest = fixture.path("ws/crates/a/Cargo.toml")?;
    let manifest = manifest.to_string_lossy();

    let records = fixture.run(
        &outside,
        &[("CARGO_ALIAS_LINT", "run --package wrapper -- lint")],
        &["--manifest-path", &manifest, "lint"],
    )?;

    let [record] = records.as_slice() else {
        eyre::bail!("expected one invocation, got {records:?}");
    };
    sim_assert_eq!(record.cwd, outside);
    sim_assert_eq!(
        record.args,
        [
            "run",
            "--package",
            "wrapper",
            "--manifest-path",
            &manifest,
            "--",
            "lint",
            "--manifest-path",
            &manifest,
            "--no-default-features",
            "--features=",
        ]
        .map(String::from)
    );
    Ok(())
}

/// Without `--target`, Cargo would build its configured targets under the name of another one.
#[test_util::test]
fn every_row_names_its_target_beside_a_target_from_cargo_config() -> eyre::Result<()> {
    let host = TargetEnvironment::detect(None, CargoTargets::default())
        .host_target()?
        .to_string();
    let fixture = Fixture::new()?;
    let ws = fixture.path("ws")?;
    let targets = |args: &[&str]| -> eyre::Result<Vec<Option<String>>> {
        Ok(fixture
            .run(&ws, &[], &[&["-p", "a", "check"][..], args].concat())?
            .into_iter()
            .map(|record| {
                let flag = record.args.iter().position(|arg| arg == "--target")?;
                record.args.get(flag + 1).cloned()
            })
            .collect())
    };

    fixture.write_alias_config(r#"build.target = "wasm32-unknown-unknown""#)?;
    sim_assert_eq!(targets(&[])?, vec![None]);

    fixture.write_alias_config(r#"build.target = ["host-tuple", "wasm32-unknown-unknown"]"#)?;
    sim_assert_eq!(
        targets(&[])?,
        vec![
            Some(host.clone()),
            Some("wasm32-unknown-unknown".to_string())
        ]
    );

    // A cargo-fc list that names the host, in either way, wins over Cargo's configuration.
    fixture.write_alias_config(r#"build.target = "wasm32-unknown-unknown""#)?;
    for name in [host.as_str(), "host-tuple"] {
        fixture
            .temp
            .child("ws/Cargo.toml")
            .write_str(&formatdoc! {r#"
                [workspace]
                members = ["crates/a", "crates/deep/nested/b"]
                resolver = "2"

                [workspace.metadata.cargo-fc]
                targets = ["{name}"]
            "#})?;
        sim_assert_eq!(targets(&[])?, vec![Some(host.clone())]);
    }

    // Cargo builds for the host by itself once its configuration names no other target, and a
    // flag from the command line stays as typed.
    fixture.write_alias_config("")?;
    sim_assert_eq!(targets(&[])?, vec![None]);
    sim_assert_eq!(
        targets(&["--target", "host-tuple"])?,
        vec![Some("host-tuple".to_string())]
    );
    Ok(())
}

/// `cargo tree`, which tells what a feature enables on a target, creates a missing `Cargo.lock`
/// unless `--locked` reaches it.
#[test_util::test]
fn locking_flags_from_an_alias_reach_cargo_tree() -> eyre::Result<()> {
    for (alias, args) in [
        (r#"ck = "check --locked""#, &["ck"][..]),
        (r#"ck = "check --locked""#, &["matrix", "ck"][..]),
        (
            indoc! {r#"
                ck = "--quiet locked"
                locked = "check --locked"
            "#},
            &["matrix", "ck"][..],
        ),
        // Cargo expands this one itself, because it shadows a built-in command.
        (r#"t = "nextest run --locked""#, &["matrix", "t"][..]),
    ] {
        let temp = TempDir::new()?;
        temp.child("Cargo.toml").write_str(indoc! {r#"
            [package]
            name = "app"
            version = "0.1.0"
            edition = "2021"

            [features]
            tls = ["foo/std"]

            [target.'cfg(windows)'.dependencies]
            foo = { path = "foo", optional = true }
        "#})?;
        temp.child("src/lib.rs").write_str("")?;
        temp.child("foo/Cargo.toml").write_str(indoc! {r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2021"

            [features]
            std = []
        "#})?;
        temp.child("foo/src/lib.rs").write_str("")?;
        temp.child(".cargo/config.toml").write_str(&formatdoc! {"
            [alias]
            {alias}
        "})?;
        temp.child("cargo-home").create_dir_all()?;

        let output = Command::new(env!("CARGO_BIN_EXE_cargo-fc"))
            .current_dir(temp.path())
            .arg("fc")
            .args(args)
            // Only the aliases above count, not the user's own.
            .env("CARGO_HOME", temp.child("cargo-home").path())
            .env_remove("CARGO_ALIAS_CK")
            .env_remove("CARGO_ALIAS_T")
            .output()?;

        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{args:?}: {stderr}");
        assert!(stderr.contains("--locked"), "{args:?}: {stderr}");
        assert!(!temp.child("Cargo.lock").path().exists(), "{args:?}");
    }
    Ok(())
}

/// The `+toolchain` also reads the manifests, which can need its Cargo.
#[test_util::test]
fn toolchain_applies_from_the_first_cargo_call() -> eyre::Result<()> {
    let fixture = Fixture::new()?;
    let log = fixture.temp.child("calls");
    let real_cargo = std::env::var_os("CARGO").ok_or_else(|| eyre::eyre!("no cargo"))?;
    let bin = fixture.temp.child("bin");
    for (name, script) in [
        ("rustup", r#"echo "$TOOLCHAIN_CARGO""#),
        (
            "toolchain-cargo",
            r#"echo "$RUSTUP_TOOLCHAIN $1" >> "$CALLS"; RUSTUP_TOOLCHAIN= exec "$REAL_CARGO" "$@""#,
        ),
    ] {
        let program = bin.child(name);
        program.write_str(&formatdoc! {r"
            #!/bin/sh
            {script}
        "})?;
        std::fs::set_permissions(
            program.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )?;
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(
        std::iter::once(bin.path().to_path_buf()).chain(std::env::split_paths(&path)),
    )?;

    let output = Command::new(env!("CARGO_BIN_EXE_cargo-fc"))
        .current_dir(fixture.path("ws")?)
        .args(["fc", "+special", "check"])
        .env("PATH", path)
        .env("TOOLCHAIN_CARGO", bin.child("toolchain-cargo").path())
        .env("REAL_CARGO", real_cargo)
        .env("CALLS", log.path())
        .output()?;

    // The run ends early, because this toolchain has no `rustc`.
    let calls = std::fs::read_to_string(log.path())?;
    assert_eq!(
        calls.lines().next(),
        Some("special metadata"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
