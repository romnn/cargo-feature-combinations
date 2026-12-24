//! The cargo-fc `--help` texts, one per subcommand that has its own.

use super::OwnSubcommand;
use indoc::indoc;

const HELP_TEXT: &str = indoc! {r#"
    Run cargo commands for all feature combinations

    USAGE:
        cargo fc [+toolchain] [SUBCOMMAND] [SUBCOMMAND_OPTIONS]
        cargo fc [+toolchain] [OPTIONS] [CARGO_OPTIONS] [CARGO_SUBCOMMAND]

    SUBCOMMAND:
        matrix [COMMAND]        Print JSON feature combination matrix to stdout.
                                COMMAND is an optional cargo subcommand whose
                                per-command configuration the matrix reflects.
                                Run `cargo fc matrix --help` for its options
        version                 Print version information

    OPTIONS:
        Every cargo-fc boolean flag below takes an optional value: `--flag` means
        `--flag=true`, and `--flag=false` (also no/off/0) turns off a default set in
        Cargo.toml for one invocation.

        -h, --help              Print help information
        -V, --version           Print version information
        -C <dir>                Change to this directory first, before the command
        --manifest-path <path>  Path to Cargo.toml to inspect
        --workspace             Start from every workspace member, also when the
                                manifest path names one package
        -p, --package <name>    Include only this workspace package (repeatable)
        --exclude-package <name>
        --exclude <name>        Exclude a workspace package from feature
                                combinations (repeatable). `--exclude` is accepted
                                with `--workspace` for Cargo-compatible workspace
                                package selection.
        --diagnostics-only      Show only diagnostics (warnings/errors) per
                                feature combination. Subcommand must accept
                                --message-format=... and emit rustc JSON
                                diagnostics (e.g. build, check, clippy, doc,
                                or any alias/wrapper that does the same)
        --dedupe, --dedup       Like --diagnostics-only, but also deduplicate
                                identical diagnostics across feature combinations
        --summary-only
        --summary
        --silent                Hide cargo output and only show the final summary
        --fail-fast             Fail fast on the first bad feature combination
        --errors-only           Allow all warnings, show errors only (-Awarnings).
                                This appends to RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS;
                                like any RUSTFLAGS env override, it shadows
                                config-file target rustflags.
        --packages-only         In matrix mode, emit one row per package-target
                                instead of one row per feature combination
        --only-packages-with-lib-target
                                Only consider packages with a library target
        --pedantic              Treat warnings like errors in summary and
                                when using --fail-fast
        --prune-implied         Automatic pruning of redundant feature combinations
                                implied by other features. On by default; pass
                                =false to check every generated combination
        --show-pruned           Show pruned feature combinations in the summary
        --maximal-features      Run only maximal feature sets: combinations that
                                are not a subset of another generated combination,
                                plus the sets listed in `include_feature_sets`.
                                An unconstrained matrix collapses into a single
                                all-features invocation per package-target, while
                                mutually exclusive features and other matrix
                                constraints keep one invocation per alternative
        --aggregate-targets     Batch each combination's configured targets into a
                                single Cargo invocation (one `--target` per target)
                                instead of one invocation per target. Faster on
                                many cores; reports results per target group. Falls
                                back to serial for `run` and pruned summaries.
        --no-targets            Ignore configured target lists for this invocation
                                and leave the target to Cargo's defaults. Combined
                                with an explicit --target <triple> it also lifts
                                package-level `targets` constraints, running every
                                selected package for that triple with a note per
                                overridden package; without it, such packages are
                                skipped with a warning. Only this command-line
                                flag lifts the filter; config-scoped no_targets
                                does not.
        --install-missing-targets
                                Install missing Rust target components with rustup
                                before running Cargo. Explicit opt-in because this
                                may mutate the toolchain and use the network.
        --omit-host-target-flag Build a configured target that is the host without
                                an injected --target, so it lands in target/debug
                                and shares artifacts with an ordinary cargo build.
                                On by default; pass =false to build it under
                                target/<triple>/ like every other configured target.
                                Also settable via
                                [workspace.metadata.cargo-fc].omit_host_target_flag.
        --driver <bin>          Program invoked in place of `cargo` for each build
                                (e.g. `cargo-zigbuild`, `cross`). Chosen per target
                                when unset: plain `cargo` for the host target, and
                                `cargo-zigbuild` for every non-host target, so
                                native-C dependencies cross-compile. Also settable via
                                [workspace.metadata.cargo-fc].driver; pass `cargo` to
                                force plain cargo.
        --env <KEY=VALUE>       Set an environment variable in each matching Cargo
                                invocation (repeatable; last value for a key wins)
        --unset-env <KEY>       Remove an environment variable from each matching
                                Cargo invocation (repeatable)

    ENVIRONMENT:
        CARGO                   Program used for plain Cargo invocations. Set in
                                child processes to the +toolchain cargo when an
                                override is given, unless explicitly set or removed
                                by child env configuration
        CARGO_DRIVER            Set in child processes to the resolved driver unless
                                explicitly set or removed by child env configuration
        RUSTUP_TOOLCHAIN        Set in child processes to the +toolchain override
                                unless explicitly set or removed by child env
                                configuration
        CARGO_FC_VERBOSE        Boolean default for verbose cargo-fc headers
        VERBOSE                 Deprecated fallback for CARGO_FC_VERBOSE

    A leading +toolchain is resolved with rustup and applied to every invocation
    through the environment instead of being forwarded as an argument. It may come
    before or after `fc`, so unlike a rustup-consumed +toolchain it also works from
    a cargo alias body, e.g. `unused = "fc +nightly udeps --maximal-features"`.

    cargo-fc passes `--no-default-features` to every Cargo invocation, then enables
    the features in the current matrix row. The empty row therefore enables no
    features; a row containing `default` reproduces Cargo's normal defaults.

    Feature sets can be configured in your Cargo.toml configuration.
    The following metadata key aliases are all supported:

        [package.metadata.cargo-fc]            (recommended)
        [package.metadata.fc]
        [package.metadata.cargo-feature-combinations]
        [package.metadata.feature-combinations]

    For example:

    ```toml
    [package.metadata.cargo-fc]

    # Exclude groupings of features that are incompatible or do not make sense
    exclude_feature_sets = [ ["foo", "bar"], ] # formerly "skip_feature_sets"

    # Permit at most one feature from each group while preserving the powerset over
    # all features outside the groups. The no-member choice is also generated.
    mutually_exclusive_features = [
        ["cuda", "coreml", "webgpu"],
    ]

    # Drop combinations that enable no feature of a group, directly or through an
    # implying feature. `mutually_exclusive_features` over the same group limits
    # each combination to naming one member; exclude combinations of a feature
    # that implies a member with the other members to get exactly one.
    required_feature_groups = [
        ["native-tls", "rustls"],
    ]

    # To exclude only the empty feature set from the matrix, you can either enable
    # `no_empty_feature_set = true` or explicitly list an empty set here:
    #
    # exclude_feature_sets = [[]]

    # Exclude features from the feature combination matrix
    exclude_features = ["full"] # formerly "denylist"

    # Include features in the feature combination matrix
    #
    # These features will be added to every generated feature combination.
    # This does not restrict which features are varied for the combinatorial
    # matrix. To restrict the matrix to a specific allowlist of features, use
    # `only_features`.
    include_features = ["feature-that-must-always-be-set"]

    # Only consider these features when generating the combinatorial matrix.
    #
    # When set, features not listed here are ignored for the combinatorial matrix.
    # When empty, all package features are considered.
    only_features = ["default", "full"]

    # Skip implicit features that correspond to optional dependencies from the
    # matrix.
    #
    # When enabled, the implicit features that Cargo generates for optional
    # dependencies (of the form `foo = ["dep:foo"]` in the feature graph) are
    # removed from the combinatorial matrix. This mirrors the behaviour of the
    # `skip_optional_dependencies` flag in the `cargo-all-features` crate.
    skip_optional_dependencies = true

    # In the end, always add these exact combinations to the overall feature matrix,
    # unless one is already present there.
    #
    # Referencing an unknown feature here is an error. Options that exclude or
    # restrict features are ignored for these sets, and neither pruning nor
    # `--maximal-features` drops them.
    include_feature_sets = [
        ["foo-a", "bar-a", "other-a"],
    ] # formerly "exact_combinations"

    # Allow only the listed feature sets.
    #
    # When this list is non-empty, the feature matrix will consist exactly of the
    # configured sets. No powerset is generated.
    allow_feature_sets = [
        ["hydrate"],
        ["ssr"],
    ]

    # When enabled, never include the empty feature set (no enabled features), even
    # if it would otherwise be generated.
    no_empty_feature_set = true

    # Override the default safety limit of 100000 feature combinations. Listed
    # feature sets count too.
    max_combinations = 250000

    # Automatically prune redundant feature combinations whose resolved feature
    # set (after Cargo's feature unification) matches a smaller combination.
    # Enabled by default. Disable with `prune_implied = false`.
    # prune_implied = true

    # When at least one isolated feature set is configured, stop taking all project
    # features as a whole, and instead take them in these isolated sets. Build a
    # sub-matrix for each isolated set, then merge sub-matrices into the overall
    # feature matrix. If any two isolated sets produce an identical feature
    # combination, such combination will be included in the overall matrix only once.
    #
    # This feature is intended for projects with large number of features, sub-sets
    # of which are completely independent, and thus don't need cross-play.
    #
    # Other configuration options are still respected.
    isolated_feature_sets = [
        ["foo-a", "foo-b", "foo-c"],
        ["bar-a", "bar-b"],
        ["other-a", "other-b", "other-c"],
    ]
    ```

    Target-specific configuration can be expressed via Cargo-style `cfg(...)` selectors:

    ```toml
    [package.metadata.cargo-fc]
    exclude_features = ["experimental"]

    [package.metadata.cargo-fc.target.'cfg(target_os = "linux")']
    exclude_features = { add = ["metal"] }
    ```

    Notes:

    - Arrays in target overrides are always treated as overrides.
      Use `{ add = [...] }` / `{ remove = [...] }` for additive changes.
    - Patches are applied in order: override (or base), then remove, then add.
      If a value appears in both `add` and `remove`, add wins.
    - When multiple sections match, their `add`/`remove` sets are unioned.
      Conflicting `override` values result in an error.
    - `inherit = false` starts from a fresh default config for that target.
      When `inherit = false` is set, patchable fields in that same section must not
      use `add`/`remove`.
    - `cfg(feature = "...")` predicates are not supported in target override keys.
    - If `--target <triple>`, `CARGO_BUILD_TARGET`, or `build.target` in
      `.cargo/config.toml` is set, it is used to select matching target overrides
      (this also applies to `cargo fc matrix`).

    When using a cargo workspace, you can also exclude packages in your workspace `Cargo.toml`:

    ```toml
    [workspace.metadata.cargo-fc]
    # Exclude packages in the workspace metadata, or the metadata of the *root* package.
    exclude_packages = ["package-a", "package-b"]
    ```

    For more information, see 'https://github.com/romnn/cargo-feature-combinations'.

    See 'cargo help <command>' for more information on a specific command.
"#};

const MATRIX_HELP_TEXT: &str = indoc! {r#"
    Print the JSON feature combination matrix to stdout

    USAGE:
        cargo fc matrix [COMMAND] [OPTIONS]

    COMMAND:
        An optional cargo subcommand (`build`, `test`, `clippy`, a cargo alias,
        and so on) whose per-command configuration the matrix should reflect.
        `cargo fc matrix build` prints exactly the combinations `cargo fc build`
        would run; a plain `cargo fc matrix` applies no per-command layer.

    OPTIONS:
        -h, --help              Print this help
        --pretty                Print indented JSON instead of a single line
        --target <triple>       Resolve the matrix for this target: every row
                                carries the triple, and `cfg(...)` target
                                overrides are evaluated against it
        -p, --package <name>    Include only this workspace package (repeatable)
        --exclude <name>        Exclude a workspace package (repeatable)
        --manifest-path <path>  Path to Cargo.toml to inspect
        --workspace             Start from every workspace member, also when the
                                manifest path names one package
        --packages-only         Emit one row per package-target instead of one row
                                per feature combination
        --maximal-features      Keep only maximal feature sets: those that are not
                                a subset of another generated combination, plus
                                the sets listed in `include_feature_sets`
        --prune-implied         Automatic pruning of redundant feature combinations
                                implied by other features. On by default; pass
                                =false to emit every generated combination
        --no-targets            Ignore configured target lists and emit rows for
                                cargo's default single target
        --only-packages-with-lib-target
                                Only consider packages with a library target
        --frozen, --locked, --offline
                                Constrain the `cargo metadata` invocation the
                                matrix is built from

    OUTPUT:
        A JSON array with one object per row:

            {"features":"metrics,tracing","metadata":{},"name":"engine",
             "target":"x86_64-unknown-linux-gnu"}

        `features` is the comma-joined feature list for the row; pass it straight
        to a downstream `cargo --features`. `metadata` is the package's
        [package.metadata.cargo-fc.matrix] table, verbatim.

    `cargo fc matrix` builds nothing, so cargo build flags (`--release`,
    `--all-targets`, `--features`, ...) are rejected here instead of silently
    ignored. Run-only cargo-fc flags (`--driver`, `--env`, `--summary-only`,
    `--fail-fast`, ...) stay accepted, so the same flags can precede either
    `matrix` or a real run; a note lists the ones that had no effect.

    For more information, see 'https://github.com/romnn/cargo-feature-combinations'.
"#};

const VERSION_HELP_TEXT: &str = indoc! {r"
    Print cargo-fc version information

    USAGE:
        cargo fc version

    `cargo fc version` takes no arguments. `cargo fc --version` and `cargo fc -V`
    print the same string.
"};

/// Print the help text for `topic` to stdout, or the top-level help for `None`.
pub(crate) fn print_help(topic: Option<OwnSubcommand>) {
    let text = match topic {
        None => HELP_TEXT,
        Some(OwnSubcommand::Matrix) => MATRIX_HELP_TEXT,
        Some(OwnSubcommand::Version) => VERSION_HELP_TEXT,
    };
    println!("{text}");
}
