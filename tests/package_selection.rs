//! Which packages a run covers, and that each row builds only its own package.

use assert_fs::TempDir;
use assert_fs::prelude::*;
use color_eyre::eyre;
use indoc::{formatdoc, indoc};
use similar_asserts::assert_eq as sim_assert_eq;
use std::path::Path;
use std::process::{Command, Output};

/// A workspace whose root is a package itself, next to an unrelated directory.
fn fixture() -> eyre::Result<TempDir> {
    let temp = TempDir::new()?;
    temp.child("ws/Cargo.toml").write_str(indoc! {r#"
        [workspace]
        members = ["app", "web"]

        [package]
        name = "root"
        version = "0.1.0"
        edition = "2021"
    "#})?;
    temp.child("ws/src/lib.rs").write_str("")?;
    for name in ["app", "web"] {
        temp.child(format!("ws/{name}/Cargo.toml"))
            .write_str(&formatdoc! {r#"
                [package]
                name = "{name}"
                version = "0.1.0"
                edition = "2021"
            "#})?;
        temp.child(format!("ws/{name}/src/lib.rs")).write_str("")?;
    }
    temp.child("ws/.cargo/config.toml").write_str(indoc! {r#"
        [alias]
        ck-app = "check -p=app"
        ck-old = "check --all --manifest-path Cargo.toml"
        ck-rest = "check --workspace --exclude web"
        ck-root = "check --manifest-path Cargo.toml"
        lint = "run -p app -- lint"
    "#})?;
    temp.child("outside/.cargo/config.toml")
        .write_str(indoc! {r#"
            [alias]
            ck-far = "check --manifest-path ../ws/app/Cargo.toml"
        "#})?;
    Ok(temp)
}

fn cargo_fc(cwd: &Path, args: &[&str]) -> eyre::Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_cargo-fc"))
        .arg("fc")
        .args(args)
        .env_remove("CARGO_BUILD_TARGET")
        .current_dir(cwd)
        .output()?)
}

/// The packages `cargo fc matrix` lists, in the order of its rows.
fn packages(cwd: &Path, args: &[&str]) -> eyre::Result<Vec<String>> {
    let output = cargo_fc(cwd, &[&["matrix", "--packages-only"], args].concat())?;
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout)?;
    Ok(rows
        .iter()
        .filter_map(|row| row.get("name")?.as_str().map(String::from))
        .collect())
}

/// The selection counts wherever it comes from, except for a wrapper alias, whose selection is
/// that of the wrapper.
#[test_util::test]
fn selection_is_read_from_the_command_line_and_from_aliases() -> eyre::Result<()> {
    let temp = fixture()?;
    let manifest = ["--manifest-path", "ws/Cargo.toml"];
    let all = ["app", "root", "web"];

    for (cwd, args, expected) in [
        ("ws", &[][..], &all[..]),
        ("", &manifest, &["root"]),
        ("", &[&manifest[..], &["--workspace"]].concat(), &all),
        ("", &[&manifest[..], &["--all"]].concat(), &all),
        ("ws", &["ck-app"], &["app"]),
        ("ws", &["ck-old"], &all),
        ("ws", &["ck-rest"], &["app", "root"]),
        ("ws", &["ck-root"], &["root"]),
        ("ws", &["ck-root", "--workspace"], &all),
        ("ws", &["lint"], &all),
        ("outside", &["ck-far"], &["app"]),
    ] {
        sim_assert_eq!(
            packages(&temp.path().join(cwd), args)?,
            expected,
            "{args:?}"
        );
    }
    Ok(())
}

/// An empty variable in `-p=$PACKAGE` must not select the whole workspace.
#[test_util::test]
fn an_empty_package_name_is_an_error() -> eyre::Result<()> {
    let temp = fixture()?;

    let output = cargo_fc(&temp.path().join("ws"), &["matrix", "-p="])?;

    assert!(!output.status.success());
    Ok(())
}

/// The first resolver would read `package/feature` as the feature of a dependency.
#[test_util::test]
fn features_apply_under_the_first_resolver() -> eyre::Result<()> {
    let temp = TempDir::new()?;
    temp.child("Cargo.toml").write_str(indoc! {r#"
        [package]
        name = "old"
        version = "0.1.0"
        edition = "2018"

        [features]
        a = []

        [package.metadata.cargo-fc]
        no_empty_feature_set = true
    "#})?;
    temp.child("src/lib.rs").write_str(indoc! {r#"
        #[cfg(not(feature = "a"))]
        compile_error!("needs `a`");
    "#})?;

    let output = cargo_fc(temp.path(), &["check"])?;

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test_util::test]
fn every_kind_of_library_is_a_lib_target() -> eyre::Result<()> {
    let temp = TempDir::new()?;
    temp.child("Cargo.toml").write_str(indoc! {r#"
        [workspace]
        members = ["bin", "ffi", "macros", "plain"]
        resolver = "2"
    "#})?;
    for (name, source, lib) in [
        ("bin", "main.rs", ""),
        ("ffi", "lib.rs", r#"lib.crate-type = ["cdylib"]"#),
        ("macros", "lib.rs", "lib.proc-macro = true"),
        ("plain", "lib.rs", ""),
    ] {
        temp.child(format!("{name}/Cargo.toml"))
            .write_str(&formatdoc! {r#"
                {lib}
                [package]
                name = "{name}"
                version = "0.1.0"
                edition = "2021"
            "#})?;
        temp.child(format!("{name}/src/{source}"))
            .write_str("fn main() {}")?;
    }

    sim_assert_eq!(
        packages(temp.path(), &["--only-packages-with-lib-target"])?,
        ["ffi", "macros", "plain"]
    );
    Ok(())
}

/// Only the root of a workspace can exclude packages, also when no package is at the root.
#[test_util::test]
fn exclusion_in_a_member_is_reported() -> eyre::Result<()> {
    let temp = TempDir::new()?;
    temp.child("Cargo.toml").write_str(indoc! {r#"
        [workspace]
        members = ["app"]
        resolver = "2"
    "#})?;
    temp.child("app/Cargo.toml").write_str(indoc! {r#"
        [package]
        name = "app"
        version = "0.1.0"
        edition = "2021"

        [package.metadata.cargo-fc]
        exclude_packages = ["other"]
    "#})?;
    temp.child("app/src/lib.rs").write_str("")?;

    let output = cargo_fc(temp.path(), &["matrix"])?;

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("exclude_packages in package `app` has no effect"),
        "{stderr}"
    );
    Ok(())
}
