//! Integration test ensuring large feature graphs error gracefully.

use assert_fs::prelude::*;
use cargo_feature_combinations::{Package as _, ResolvedFeatures};
use color_eyre::eyre::{self, OptionExt};
use std::fmt::Write as _;

mod common;
use common::{metadata, single_crate};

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

/// `max_combinations` takes effect when it is read from a manifest.
#[test_util::test]
fn manifest_max_combinations_sets_the_limit() -> eyre::Result<()> {
    // Two features produce four combinations.
    let generate = |limit: u64| -> eyre::Result<usize> {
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
        "#})?;
        let metadata = metadata(&temp)?;
        let package = metadata
            .packages
            .first()
            .ok_or_eyre("the crate has a package")?;
        let config = package.config()?;
        let matrix = package.feature_matrix(&ResolvedFeatures::from_config(&config))?;
        Ok(matrix.len())
    };

    assert_eq!(generate(4)?, 4);

    let err = generate(3)
        .err()
        .ok_or_eyre("four combinations exceed a limit of 3")?;
    assert!(err.to_string().contains("(limit: 3)"), "{err}");
    Ok(())
}
