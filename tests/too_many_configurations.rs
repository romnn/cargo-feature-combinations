//! Integration test ensuring large feature graphs error gracefully.

use assert_fs::prelude::*;
use cargo_feature_combinations::{Package as _, ResolvedFeatures};
use color_eyre::eyre::{self, OptionExt};
use std::fmt::Write as _;
use std::process::Command;

mod common;
use common::single_crate;

#[test_util::test]
fn too_many_feature_configurations_errors_gracefully() -> eyre::Result<()> {
    let temp = assert_fs::TempDir::new()?;

    let mut features = String::new();
    for i in 0..25 {
        writeln!(features, "f{i} = []")?;
    }

    let crate_toml = indoc::formatdoc! {r#"
        [package]
        name = "example-many-features"
        version = "0.1.0"
        edition = "2021"

        [features]
        {features}
    "#};

    temp.child("Cargo.toml").write_str(&crate_toml)?;
    temp.child("src").create_dir_all()?;
    temp.child("src/lib.rs").write_str("pub fn dummy() {}\n")?;

    let metadata = cargo_metadata::MetadataCommand::new()
        .current_dir(temp.path())
        .no_deps()
        .exec()?;

    let pkg = metadata
        .packages
        .iter()
        .find(|p| p.name == "example-many-features")
        .ok_or_eyre("test package should exist")?;

    let config = pkg.config()?;
    let err = pkg
        .feature_matrix(&ResolvedFeatures::from_config(&config))
        .err()
        .ok_or_eyre("expected feature matrix computation to error for too many configurations")?;

    assert!(
        err.to_string().contains("too many configurations"),
        "unexpected error: {err}"
    );

    Ok(())
}

#[test_util::test]
fn manifest_max_combinations_limits_the_matrix() -> eyre::Result<()> {
    // The matrix is `[]`, `[a]` and `[b]`.
    let run = |limit: u64| -> eyre::Result<std::process::Output> {
        let temp = single_crate(&indoc::formatdoc! {r#"
            [package]
            name = "limited"
            version = "0.1.0"
            edition = "2021"

            [features]
            a = []
            b = []

            [package.metadata.cargo-fc]
            max_combinations = {limit}
            mutually_exclusive_features = [["a", "b"]]
        "#})?;
        Ok(Command::new(env!("CARGO_BIN_EXE_cargo-fc"))
            .args(["fc", "matrix"])
            .current_dir(temp.path())
            .output()?)
    };

    let allowed = run(3)?;
    assert!(allowed.status.success(), "{allowed:?}");

    let exceeded = run(2)?;
    let stderr = String::from_utf8_lossy(&exceeded.stderr);
    assert_eq!(exceeded.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("more than 2"), "{stderr}");
    Ok(())
}
