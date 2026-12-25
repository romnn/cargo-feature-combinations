//! Feature implications through optional dependencies that only some targets have.

use assert_fs::TempDir;
use assert_fs::prelude::*;
use cargo_feature_combinations::target::{CargoTargets, TargetEnvironment};
use color_eyre::eyre;
use similar_asserts::assert_eq as sim_assert_eq;
use std::process::{Command, Output};

mod common;
use common::single_crate;

const LINUX: &str = "x86_64-unknown-linux-gnu";
const WINDOWS: &str = "x86_64-pc-windows-gnu";

/// A package whose `tls` feature enables its `foo` feature only where `cfg` holds.
fn package(cfg: &str, config: &str) -> eyre::Result<TempDir> {
    let temp = single_crate(&indoc::formatdoc! {r#"
        [package]
        name = "app"
        version = "0.1.0"
        edition = "2021"

        [features]
        ring = []
        tls = ["foo/bar"]

        [target.'{cfg}'.dependencies]
        foo = {{ path = "foo", optional = true }}

        [package.metadata.cargo-fc]
        {config}
    "#})?;
    temp.child("foo/Cargo.toml").write_str(indoc::indoc! {r#"
        [package]
        name = "foo"
        version = "0.1.0"
        edition = "2021"

        [features]
        bar = []
    "#})?;
    temp.child("foo/src/lib.rs").write_str("")?;
    Ok(temp)
}

fn cargo_fc(package: &TempDir, args: &[&str]) -> eyre::Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_cargo-fc"))
        .arg("fc")
        .args(args)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_BUILD_TARGET")
        .current_dir(package.path())
        .output()?)
}

/// The feature sets `cargo fc matrix` prints for `target`.
fn matrix(package: &TempDir, target: &str) -> eyre::Result<Vec<String>> {
    matrix_with(package, target, &[])
}

fn matrix_with(package: &TempDir, target: &str, args: &[&str]) -> eyre::Result<Vec<String>> {
    features(package, &[&["matrix", "--target", target], args].concat())
}

/// The feature sets a `cargo fc` command that prints a matrix lists.
fn features(package: &TempDir, args: &[&str]) -> eyre::Result<Vec<String>> {
    Ok(rows(package, args)?
        .into_iter()
        .map(|(_, features)| features)
        .collect())
}

/// The targets and feature sets a `cargo fc` command that prints a matrix lists.
fn rows(package: &TempDir, args: &[&str]) -> eyre::Result<Vec<(String, String)>> {
    let output = cargo_fc(package, args)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout)?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let field = |name: &str| row.get(name)?.as_str().map(String::from);
            Some((field("target")?, field("features")?))
        })
        .collect())
}

#[test_util::test]
fn pruning_follows_the_dependency_only_where_it_applies() -> eyre::Result<()> {
    let package = package("cfg(windows)", r#"exclude_features = ["ring"]"#)?;

    sim_assert_eq!(matrix(&package, WINDOWS)?, vec!["", "foo", "tls"]);
    // Here `[tls]` leaves `foo` off, so `[foo, tls]` builds something else.
    sim_assert_eq!(matrix(&package, LINUX)?, vec!["", "foo", "foo,tls", "tls"]);
    Ok(())
}

/// The plan follows the target Cargo builds for, wherever its configuration names it.
#[test_util::test]
fn plan_follows_the_target_from_cargo_config() -> eyre::Result<()> {
    let package = package(
        "cfg(windows)",
        indoc::indoc! {r#"
            exclude_features = ["foo"]
            [package.metadata.cargo-fc.target.'cfg(windows)']
            exclude_features = { add = ["ring"] }
        "#},
    )?;
    package
        .child(".cargo/config.toml")
        .write_str(&indoc::formatdoc! {r#"
            [build]
            target = "{WINDOWS}"

            [alias]
            linux = ["check", "--config", 'build.target = "{LINUX}"']
        "#})?;
    let expect = |target: &str, sets: &[&str]| -> Vec<(String, String)> {
        sets.iter()
            .map(|set| (target.to_string(), (*set).to_string()))
            .collect()
    };
    let windows = expect(WINDOWS, &["", "tls"]);
    let linux = expect(LINUX, &["", "ring", "ring,tls", "tls"]);

    sim_assert_eq!(rows(&package, &["matrix"])?, windows);
    sim_assert_eq!(rows(&package, &["matrix", "linux"])?, linux);
    let flag = format!(r#"build.target = "{LINUX}""#);
    sim_assert_eq!(rows(&package, &["--config", &flag, "matrix"])?, linux);
    let variable = format!("CARGO_BUILD_TARGET={LINUX}");
    sim_assert_eq!(rows(&package, &["matrix", "--env", &variable])?, linux);
    Ok(())
}

/// The host is one target under both of its names, and `cfg(cross)` holds for neither.
#[test_util::test]
fn host_is_one_target_under_both_of_its_names() -> eyre::Result<()> {
    let host = TargetEnvironment::detect(None, CargoTargets::default())
        .host_target()?
        .to_string();
    let other = if host == LINUX { WINDOWS } else { LINUX };
    let package = package(
        "cfg(windows)",
        &indoc::formatdoc! {r#"
            targets = ["host-tuple", "{host}", "{other}"]
            exclude_features = ["foo", "tls"]
            [package.metadata.cargo-fc.target.'cfg(cross)']
            exclude_features = {{ add = ["ring"] }}
        "#},
    )?;
    let on_host = ["", "ring"].map(|set| (host.clone(), set.to_string()));

    sim_assert_eq!(
        rows(&package, &["matrix"])?,
        [&on_host[..], &[(other.to_string(), String::new())]].concat()
    );
    sim_assert_eq!(
        rows(&package, &["matrix", "--target", "host-tuple"])?,
        on_host
    );
    sim_assert_eq!(rows(&package, &["matrix", "--target", &host])?, on_host);
    Ok(())
}

/// A row stands for one target, also where Cargo builds several at once.
#[test_util::test]
fn plan_follows_the_first_target_of_a_list_without_a_sweep() -> eyre::Result<()> {
    let package = package("cfg(windows)", r#"exclude_features = ["ring"]"#)?;
    package
        .child(".cargo/config.toml")
        .write_str(&format!(r#"build.target = ["{LINUX}", "{WINDOWS}"]"#))?;

    sim_assert_eq!(
        rows(&package, &["matrix", "--no-targets"])?,
        ["", "foo", "foo,tls", "tls"].map(|set| (LINUX.to_string(), set.to_string()))
    );
    Ok(())
}

/// `--config` can change how dependencies resolve, so the Cargo calls that plan get it too.
#[test_util::test]
fn config_flags_reach_the_cargo_calls_that_plan() -> eyre::Result<()> {
    let package = package("cfg(windows)", "")?;
    let manifest = package.child("Cargo.toml");
    let contents = std::fs::read_to_string(manifest.path())?;
    manifest.write_str(&contents.replace(r#"path = "foo""#, r#"version = "0.1""#))?;

    // Offline, only the patch provides `foo`.
    let patch = r#"patch.crates-io.foo.path = "foo""#;
    let args = [
        "--config",
        patch,
        "matrix",
        "--target",
        WINDOWS,
        "--offline",
    ];
    sim_assert_eq!(
        features(&package, &args)?,
        vec!["", "foo", "foo,ring", "ring", "ring,tls", "tls"]
    );
    Ok(())
}

#[test_util::test]
fn exclusive_groups_count_the_implied_member_only_where_the_dependency_applies() -> eyre::Result<()>
{
    let package = package(
        "cfg(windows)",
        r#"mutually_exclusive_features = [["foo", "ring"]]"#,
    )?;

    sim_assert_eq!(matrix(&package, WINDOWS)?, vec!["", "foo", "ring", "tls"]);
    sim_assert_eq!(
        matrix(&package, LINUX)?,
        vec!["", "foo", "foo,tls", "ring", "ring,tls", "tls"]
    );
    Ok(())
}

#[test_util::test]
fn required_groups_count_the_implied_member_only_where_the_dependency_applies() -> eyre::Result<()>
{
    let package = package(
        "cfg(windows)",
        indoc::indoc! {r#"
            exclude_features = ["ring"]
            required_feature_groups = [["foo"]]
        "#},
    )?;

    sim_assert_eq!(matrix(&package, WINDOWS)?, vec!["foo", "tls"]);
    sim_assert_eq!(matrix(&package, LINUX)?, vec!["foo", "foo,tls"]);
    Ok(())
}

/// The package's own environment decides whether the dependency applies, as in its builds.
#[test_util::test]
fn implications_respect_the_configured_rustflags() -> eyre::Result<()> {
    let config = r#"exclude_features = ["ring"]"#;
    let plain = package("cfg(not(custom))", config)?;
    let custom = package(
        "cfg(not(custom))",
        &indoc::formatdoc! {r#"
            {config}
            env.add.RUSTFLAGS = "--cfg custom"
        "#},
    )?;

    sim_assert_eq!(matrix(&plain, LINUX)?, vec!["", "foo", "tls"]);
    sim_assert_eq!(matrix(&custom, LINUX)?, vec!["", "foo", "foo,tls", "tls"]);
    // `--env` counts too, as it does in a run.
    sim_assert_eq!(
        matrix_with(&plain, LINUX, &["--env", "RUSTFLAGS=--cfg custom"])?,
        vec!["", "foo", "foo,tls", "tls"]
    );
    Ok(())
}

#[test_util::test]
fn failing_to_ask_cargo_is_an_error() -> eyre::Result<()> {
    let package = package("cfg(windows)", "")?;

    let output = cargo_fc(&package, &["matrix", "--target", "no-such-target"])?;

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains("which features `tls` enables in package `app`"),
        "{stderr}"
    );
    assert!(stderr.contains("no-such-target"), "{stderr}");
    Ok(())
}

/// The matrix comes from the manifests alone, so nothing is resolved, downloaded or written.
#[test_util::test]
fn planning_does_not_resolve_dependencies() -> eyre::Result<()> {
    let package = single_crate(indoc::indoc! {r#"
        [package]
        name = "app"
        version = "0.1.0"
        edition = "2021"

        [features]
        a = []

        [dependencies]
        foo = "1"
    "#})?;
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-fc"))
        .args(["fc", "matrix"])
        // Without an index, Cargo cannot know the dependency.
        .env("CARGO_HOME", package.child("cargo-home").path())
        .env("CARGO_NET_OFFLINE", "true")
        .current_dir(package.path())
        .output()?;

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(!package.child("Cargo.lock").path().exists());
    Ok(())
}

/// A package without dependencies that lists `targets`, and turns `test` on or off in general and
/// for wasm.
fn expanding(targets: &str, general: bool, wasm: bool) -> eyre::Result<TempDir> {
    single_crate(&indoc::formatdoc! {r#"
        [package]
        name = "app"
        version = "0.1.0"
        edition = "2021"

        [package.metadata.cargo-fc]
        targets = {targets}
        [package.metadata.cargo-fc.subcommands.test]
        expand_targets = {general}
        [package.metadata.cargo-fc.target.'cfg(target_arch = "wasm32")'.subcommands.test]
        expand_targets = {wasm}
    "#})
}

/// The general setting decides whether the command runs for the host, and a target section adds or
/// removes its own target.
#[test_util::test]
fn target_section_turns_expansion_back_on() -> eyre::Result<()> {
    let (host, wasm, freebsd) = ("host", "wasm32-unknown-unknown", "x86_64-unknown-freebsd");
    let all = r#"["host-tuple", "wasm32-unknown-unknown", "x86_64-unknown-freebsd"]"#;
    let only_wasm = r#"["wasm32-unknown-unknown"]"#;
    let host_triple = TargetEnvironment::detect(None, CargoTargets::default())
        .host
        .ok_or_else(|| eyre::eyre!("no host"))?;

    for (targets, general, on_wasm, expected) in [
        (all, false, true, &[host, wasm][..]),
        (all, true, false, &[host, freebsd]),
        (all, false, false, &[host]),
        (all, true, true, &[host, wasm, freebsd]),
        // The host does not have to be listed for a command that runs there anyway.
        (only_wasm, false, true, &[host, wasm]),
        (only_wasm, true, true, &[wasm]),
        // Without any target left, the command runs for the host.
        (only_wasm, true, false, &[host]),
    ] {
        let package = expanding(targets, general, on_wasm)?;
        let planned: Vec<String> = rows(&package, &["matrix", "test", "--packages-only"])?
            .into_iter()
            .map(|(target, _)| target.replace(host_triple.as_str(), host))
            .collect();
        sim_assert_eq!(planned, expected, "{targets} {general} {on_wasm}");
    }
    Ok(())
}

/// A run builds the target of its row and no other, so that a failure is reported for its target.
/// Without a `--target` flag, Cargo builds every target of `build.target` in one run.
#[cfg(unix)]
#[test_util::test]
fn each_run_builds_the_target_of_its_row_alone() -> eyre::Result<()> {
    /// The `--target` flags that each run of `cargo fc <args>` passes to Cargo.
    fn target_flags(package: &TempDir, args: &[&str]) -> eyre::Result<Vec<Vec<String>>> {
        // Stands in for Cargo, and writes down its arguments next to itself.
        let driver = package.child("driver");
        driver.write_str(indoc::indoc! {r#"
            #!/bin/sh
            printf '%s\n' "$@" end-of-run >> "$0.runs"
        "#})?;
        std::fs::set_permissions(
            driver.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )?;
        let runs = package.child("driver.runs");
        if runs.path().exists() {
            std::fs::remove_file(runs.path())?;
        }

        let driver_path = driver.path().to_string_lossy();
        let output = cargo_fc(package, &[&["--driver", &driver_path], args].concat())?;

        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        let recorded = std::fs::read_to_string(runs.path())?;
        let mut flags = Vec::new();
        let mut targets = Vec::new();
        let mut recorded = recorded.lines();
        while let Some(arg) = recorded.next() {
            match arg {
                "--target" => targets.extend(recorded.next().map(String::from)),
                "end-of-run" => flags.push(std::mem::take(&mut targets)),
                _ => {}
            }
        }
        Ok(flags)
    }

    let (wasm, freebsd) = ("wasm32-unknown-unknown", "x86_64-unknown-freebsd");
    let host = TargetEnvironment::detect(None, CargoTargets::default())
        .host_target()?
        .to_string();
    let host = host.as_str();

    for (cargo_targets, expected) in [
        // Without a flag, Cargo builds the host alone
        (&[][..], &[(host, &[][..]), (wasm, &[wasm])][..]),
        // The section adds a target that Cargo builds anyway
        (&[host, wasm], &[(host, &[host]), (wasm, &[wasm])]),
        // The section adds another target
        (
            &[host, freebsd],
            &[(host, &[host]), (freebsd, &[freebsd]), (wasm, &[wasm])],
        ),
    ] {
        // In general `test` ignores the list, and the wasm section turns it back on.
        let package = expanding(r#"["wasm32-unknown-unknown"]"#, false, true)?;
        if !cargo_targets.is_empty() {
            package
                .child(".cargo/config.toml")
                .write_str(&format!("build.target = {cargo_targets:?}"))?;
        }
        let (expected_rows, expected_flags): (Vec<&str>, Vec<&[&str]>) =
            expected.iter().copied().unzip();

        let planned: Vec<String> = rows(&package, &["matrix", "test", "--packages-only"])?
            .into_iter()
            .map(|(target, _)| target)
            .collect();

        sim_assert_eq!(planned, expected_rows, "{cargo_targets:?}");
        sim_assert_eq!(
            target_flags(&package, &["test"])?,
            expected_flags,
            "{cargo_targets:?}"
        );
        // One run for all rows names each of their targets
        sim_assert_eq!(
            target_flags(&package, &["test", "--aggregate-targets"])?,
            [planned],
            "{cargo_targets:?}"
        );
    }
    Ok(())
}

/// `rustc` is only asked about the targets that a command builds, since it may not know others.
#[test_util::test]
fn target_that_is_not_built_may_be_unknown() -> eyre::Result<()> {
    let package = single_crate(indoc::indoc! {r#"
        [package]
        name = "app"
        version = "0.1.0"
        edition = "2021"

        [features]
        a = []

        [package.metadata.cargo-fc]
        targets = ["not-a-real-target"]
        [package.metadata.cargo-fc.subcommands.build]
        expand_targets = false
        [package.metadata.cargo-fc.target.'cfg(windows)']
        exclude_features = ["a"]
        [package.metadata.cargo-fc.target.'cfg(windows)'.subcommands.check]
        expand_targets = false
    "#})?;

    for args in [
        &["matrix", "build"][..],
        &["matrix", "--no-targets", "check"],
    ] {
        let targets = rows(&package, &[args, &["--packages-only"]].concat())?;
        assert_eq!(targets.len(), 1, "{args:?}");
    }
    Ok(())
}

/// Leaving out configured targets is reported, unless a setting or a flag asks for it.
#[test_util::test]
fn ignored_targets_are_reported_unless_on_purpose() -> eyre::Result<()> {
    const LOSES_OPT_IN: &str = indoc::indoc! {r#"
        subcommands.tree.expand_targets = true
        target.'cfg(target_arch = "wasm32")'.subcommands.tree.inherit = false
    "#};
    for (config, args, reported) in [
        ("", &["tree"][..], true),
        ("", &["--no-targets", "tree"], false),
        ("subcommands.tree.expand_targets = false", &["tree"], false),
        (LOSES_OPT_IN, &["tree"], true),
    ] {
        let package = single_crate(&indoc::formatdoc! {r#"
            [package]
            name = "app"
            version = "0.1.0"
            edition = "2021"

            [package.metadata.cargo-fc]
            targets = ["wasm32-unknown-unknown"]
            {config}
        "#})?;

        let output = cargo_fc(&package, args)?;

        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{config} {args:?}: {stderr}");
        assert_eq!(
            stderr.contains("not passing configured targets to cargo command `tree`"),
            reported,
            "{config} {args:?}: {stderr}"
        );
    }
    Ok(())
}
