# Changelog

## Unreleased

## [0.11.0]

### Changed

- `mutually_exclusive_features` now counts the group members a combination
  implies, as `required_feature_groups` already does. With
  `default = ["rustls"]`, the group `["native-tls", "rustls"]` also drops
  `[default, native-tls]`, so `exclude_feature_sets` entries for features that
  imply a member are no longer needed, and `max_combinations` does not
  count the combinations the groups rule out (#45).
- **Breaking:** a feature that enables two members of a
  `mutually_exclusive_features` group by itself, such as
  `full = ["native-tls", "rustls"]`, is now an error, because no combination
  could contain it. Add it to `exclude_features`, and to `include_feature_sets`
  to keep checking it (#45).
- **Breaking:** a run without any feature combination now fails and says why,
  for example when every package is excluded. It used to pass, which looked like
  a check that succeeded (#70).
- What `cargo fc` itself prints to a file or a pipe is no longer colored, unless
  `CARGO_TERM_COLOR=always` is set, and `CARGO_TERM_COLOR=never` now works (#76).

### Fixed

- The setup action installs the release its `version` input names, and one
  pinned to a release tag installs that release, instead of always the latest.
  Its `token` input is now used for the download as well (#40).
- `max_combinations` can now be set in a manifest. Every value used to fail with
  `u128 is not supported` (#48). For library users this is breaking:
  `FeatureMatrixPatch::max_combinations` is now a `u64`.
- `max_combinations` also limits matrices built from `allow_feature_sets` and
  `include_feature_sets`, which used to exceed it without an error (#51).
- `max_combinations` no longer counts a combination that several
  `isolated_feature_sets` share, or one with a feature pinned by
  `include_features`, more than once (#55).
- Pruning, `mutually_exclusive_features` and `required_feature_groups` now
  follow a feature such as `tls = ["foo/bar"]` when `foo` is an optional
  dependency declared only for some targets. Where Cargo enables the `foo`
  feature with it, `cargo fc` used to miss that. `--aggregate-targets` no
  longer batches the targets of such a package, since Cargo would enable `foo`
  for all of them (#50).
- Sets listed in `include_feature_sets` now stay in the matrix, as documented.
  Pruning used to replace one with a smaller equivalent combination, and
  `--maximal-features` dropped one that a larger combination contains (#56).
- `cargo fc matrix` now applies `--env`, `--unset-env` and `+toolchain` when it
  plans, so it previews the run with the same arguments (#50).
- A target from `build.target` in `.cargo/config.toml` or a `--config` flag is
  now used for planning. Target-specific settings used to follow the host, while
  Cargo built for the configured target. Such a target still builds with plain
  Cargo, not `cargo-zigbuild` (#61).
- A `targets` list that names the host builds for the host even if
  `CARGO_BUILD_TARGET` or `build.target` names another target (#61).
- `host-tuple` now stands for the host wherever a target is named, in `--target`,
  a `targets` list or `build.target`, and with a `+toolchain` the host is that
  toolchain's (#61).
- `--config` flags that configure the builds now also apply to the `cargo tree`
  calls before them (#61).
- An alias that starts with a global flag, such as `quiet = "--quiet lint"`, is
  now resolved like any other. The settings and locking flags of the command it
  leads to used to be missed (#62).
- `-p`, `--exclude`, `--workspace` and `--manifest-path` in a cargo alias now
  select packages, except in a wrapper alias. They used to be passed to every
  row, which then built other packages than it reported (#68).
- `--workspace` now selects every member also when `--manifest-path` names one
  package, and `--all` does the same. The other members used to be skipped (#66).
- Features can be enabled in packages that use Cargo's first resolver, such as
  those of edition 2018. Every row with a feature used to fail (#65).
- `--only-packages-with-lib-target` now keeps libraries with an explicit
  `crate-type` and proc macros (#69).
- A cargo alias and the command line can now both name the same `--target`, which
  used to be refused as more than one target (#62).
- `-C <dir>` now moves the whole run. The workspace used to be looked up from the
  current directory, so the wrong packages were checked and reported (#60).
- `--locked`, `--offline` and `--frozen` in a cargo alias, such as
  `ck = "check --offline"`, now also apply to the `cargo tree` calls before the
  builds (#54).
- Warnings now count when Cargo runs with `-q`, so `--pedantic` fails on them
  (#71).
- A row now ends when its Cargo process exits. A process that a test or program
  left running used to keep `cargo fc` waiting (#72).
- `cargo fc` no longer resolves and downloads the dependencies to find the
  packages of the workspace. It reads only the manifests, so `cargo fc matrix`
  is quick in a CI job without a cache. It still calls `cargo tree` for a package
  whose features depend on the target (#73).
- `cargo fc +nightly …` now also reads the manifests with that toolchain, so it
  works for packages that need a nightly Cargo (#74).
- `expand_targets` and `no_targets` in a `target.'cfg(...)'` section can now turn
  a target on for a command that otherwise runs for the host alone, as well as
  off. A package whose configured targets are all off is built for the default
  target instead of being skipped (#75).
- The GitHub Actions jobs in the guide now pass `--no-default-features`. Without
  it, Cargo built every row of `cargo fc matrix` with the default features on, so
  copies of these jobs need the flag as well (#67).

## [0.10.0]

### Fixed

- A user alias named `b`, `c`, `d`, `r`, `t`, `rm`, or `clippy` that resolves
  to `build`, `check`, `clippy`, `doc`, `test`, or `run`, such as
  `c = "clippy"`, now plans with that command's configuration, diagnostics
  mode, and target handling instead of the built-in it shadows (#35). Other
  shadowing aliases, such as `t = "nextest run"`, keep their built-in meaning
  as before. Alias resolution also reads config from the directory `-C` names
  and honors `--env` and `--unset-env` for `CARGO_ALIAS_*` when commands run.
- A recursive alias is now an error, as in Cargo, instead of a warning
  followed by planning the unexpanded command.

- `--diagnostics-only` and `--dedupe` now show and count Cargo's own warnings,
  such as the manifest lints `cargo::redundant_homepage` and
  `cargo::unused_workspace_dependencies`, which Cargo prints outside its JSON
  diagnostics. A `pedantic` row with such a warning now fails instead of
  passing with `0 warnings` (#31).
- A JSON `--message-format` forwarded to `build` or `check`, such as
  `cargo fc check --message-format=json`, now counts the compiler warnings
  Cargo prints on stdout, which cargo-fc relays unchanged. A `pedantic` row
  with such a warning now fails instead of passing with `0 warnings` (#33).
- Under `--summary-only --dedupe`, a diagnostic hidden on an earlier row no
  longer suppresses the same diagnostic in the output printed for a failing
  row, which then lacked its cause. Diagnostics now count as shown only once
  they are printed, so the `suppressed` column counts repeats of diagnostics
  actually shown (#34).
- Counts no longer include rustc's closing `N warnings emitted` and `aborting
  due to …` tallies, which Cargo 1.82 and older forward as diagnostics.
- Warning counts recognize the `error: … generated N warnings` lines Cargo
  prints under `build.warnings = "deny"`, and no longer mistake a diagnostic
  whose message reads like such a line for one.

## [0.9.0]

### Added

- Added patchable `required_feature_groups`, which drop every generated
  combination that enables no feature of a group, directly or through feature
  implications. Combined with `mutually_exclusive_features` over the same
  group, and `exclude_feature_sets` for features that imply a member, every
  combination selects exactly one member while the rest of the matrix stays
  open (#26).

### Fixed

- A feature that enables an optional dependency's feature, such as
  `tls = ["foo/bar"]`, now also counts as enabling the package's own `foo`
  feature, as Cargo does. Dependencies declared only for specific targets are
  left out, because Cargo enables their feature only on those targets. Implied-feature pruning drops `[foo, tls]` as
  equivalent to `[tls]`, and `[tls]` meets a required group containing `foo`
  even when `skip_optional_dependencies` excludes `foo` (#28). For library
  users this is breaking: `prune_with_resolved_features` takes the
  `cargo_metadata::Package` instead of its feature map.

## [0.8.0]

### Changed

- **Breaking:** every invocation now runs from the directory `cargo fc` was
  started in, as `cargo <cmd> -p <pkg>` would, instead of inside each package's
  directory. Cwd-relative paths, `.cargo/config.toml` discovery, and
  `rust-toolchain.toml` lookup now match plain Cargo. Each invocation selects
  its package with `--manifest-path <package>`, adding `-p <package ID>` for a
  workspace root package (whose manifest would otherwise select
  `default-members`) and using `-p` alone when an alias body already passes
  `--manifest-path`. The fully qualified ID keeps `-p` from also matching a
  dependency of the same name.
- **Breaking:** a wrapper alias whose body supplies `--` (`lint = "run --package
  wrapper -- lint"`) receives that package selection ahead of the generated
  feature flags, and must forward it to the Cargo command it wraps. Its outer
  `cargo run` also receives the `--manifest-path` given to `cargo fc`, unless the
  alias body names one.
- **Breaking:** string aliases split on whitespace without shell quoting, as
  Cargo splits them. Use the array form for an argument containing spaces.

### Fixed

- Aliases with cwd-relative paths, such as `tool = "run --manifest-path
  ../tool/Cargo.toml --"`, failed for every row because the path was resolved
  against each package's directory (#23).
- `CARGO_ALIAS_<NAME>` environment variables override config-file aliases, as
  they do in Cargo, and alias config is discovered from the invocation directory
  instead of the workspace root (#23). As in Cargo, the environment replaces a
  string alias but extends an array alias, and array aliases defined at several
  config levels are joined.
- When a directory holds both `.cargo/config` and `.cargo/config.toml`, aliases
  come only from the extensionless file, which is the one Cargo reads.

## [0.7.0]

### Changed

- **Breaking:** `cargo fc matrix` and `cargo fc version` now parse everything
  after their token themselves instead of forwarding it to Cargo. Neither
  spawns a process, so a forwarded argument was silently dropped: `cargo fc
  matrix --help` printed the matrix rather than the help, `cargo fc matrix
  --pretyy` printed an unformatted matrix as if nothing were wrong, and cargo
  build flags such as `--release` or `--all-targets` looked accepted while
  changing nothing. Arguments these subcommands cannot honor are now errors
  naming the argument. Cargo-fc flags that only shape a run (`--driver`,
  `--env`, `--summary-only`, `--fail-fast`, …) stay accepted for `matrix`, so
  the same command line can be pointed at either the matrix or a real run, and
  the existing note still reports the ones that had no effect.

- `--pretty` before the `matrix` token is rejected with a message pointing at
  the right position. It used to be forwarded as a leading Cargo flag, which
  demoted `matrix` to a Cargo subcommand and ran `cargo matrix --pretty` once
  per feature combination.

### Added

- `cargo fc matrix --help` and `cargo fc version --help`, each with its own
  help text listing what that subcommand accepts.

- `cargo fc matrix [COMMAND]` is now documented, and `--target <triple>` is
  accepted in any position relative to it. Naming a Cargo command
  (`cargo fc matrix build`) resolves the matrix through that command's
  per-command configuration, so the printed rows are exactly the combinations
  `cargo fc build` would run; `--target` selects both the `target` field in
  every row and the `cfg(...)` overrides the feature sets resolve under. Both
  already worked, but a `--target` written before the command token used to
  hide it, silently dropping the per-command layer.

### Fixed

- `--frozen`, `--locked`, and `--offline` now also constrain the
  `cargo metadata` discovery step. Metadata discovery resolves dependencies,
  so under `--locked` it could update `Cargo.lock` before the first real cargo
  invocation ran — and that invocation then passed against the freshly
  rewritten lockfile, defeating the flag's purpose in CI. The flags stay
  forwarded to every spawned cargo process, and `cargo fc matrix` accepts them
  for its metadata step.

- A leading `--help` or `--version` now ends argument parsing, so a later
  subcommand token cannot demote it: `cargo fc --help matrix` prints the help
  instead of the matrix.

## [0.6.0]

### Changed

- **Breaking:** an explicit `--target <triple>` no longer forces packages onto
  a target their own `targets` config excludes. It still replaces the
  workspace-level target list, but a package-level `targets` key is a
  capability statement and keeps filtering: a package whose own list does not
  admit the requested triple is skipped, with a warning naming the constraint
  and a hint pointing at `--no-targets` — for a `targets = []` opt-out, any
  triple other than the package's single default target (`CARGO_BUILD_TARGET`,
  then host). Before, running one configured target at a time with
  `--target <triple>` silently resurrected every package-level opt-out,
  producing failures the configured matrix deliberately excludes; now the
  per-target slice has the same package coverage as the full sweep. Packages
  without their own `targets` key are unaffected: the explicit target still
  applies to them verbatim.

- `--no-targets` combined with an explicit `--target <triple>` is the
  deliberate override for that filter. The flag's documented meaning — ignore
  configured target lists and use Cargo's default single target (`--target`,
  then `CARGO_BUILD_TARGET`, then host) — now extends to package-level
  constraints when an explicit target is given, restoring the previous forcing
  behavior under that spelling and emitting a note for each package whose
  constraint is overridden. Only the command-line flag forces; a config-scoped
  `no_targets = true` never lifts the filter, because per-command config that
  stops sweep expansion should not silently authorize foreign-target builds a
  package opted out of.

## [0.5.0]

### Added

- `cross` as a cargo-fc predicate in target override cfg keys: a
  `target.'cfg(cross)'` section applies exactly when the evaluated target
  differs from the rustc host — the same rule the automatic driver default uses
  to pick `cargo-zigbuild` over plain `cargo`, shared with it in code so the
  two cannot drift. This makes host-relative policy expressible in checked-in
  manifests: excluding features whose build tooling cannot cross-compile
  (nvcc's CUDA kernels), scoping stub environment variables to cross rows only
  (`cfg(all(target_os = "macos", cross))`), or pinning a per-row driver. The
  previous closest spellings were each wrong on some machine: `targets = []`
  drops all non-host coverage, and arch/OS predicates hard-code the machine the
  matrix was written on — a native aarch64 host with a CUDA toolchain would
  wrongly lose its `cuda` rows to `cfg(not(target_arch = "x86_64"))`. `cross`
  composes with every cfg combinator and applies to `cargo fc matrix` output
  too. Note that a matrix using it is machine-relative by design: rows excluded
  under `cfg(cross)` exist only on a native host of that target, so full
  coverage needs one runner per native platform.

### Changed

- **Breaking:** an unknown bare flag in a target override cfg key is now a hard
  error instead of silently evaluating to false. Bare identifiers reach
  cargo-fc only when cfg-expr has no typed predicate for them (`unix`,
  `windows`, `test`, `debug_assertions`, and `proc_macro` are typed and keep
  working), so a remaining flag is either cargo-fc's own `cross` or a typo /
  custom `--cfg` that `rustc --print cfg` can never report — configuration that
  could not possibly take effect. A misspelling such as
  `cfg(corss)` now fails the run instead of <!-- spellcheck:ignore-line -->
  disabling the override with no diagnostic.

- The rustc host target is now detected once at startup and handed to every
  consumer as data: `cfg(cross)` evaluation, the automatic driver default,
  host `--target` omission, and missing-target installation all read the same
  resolved value instead of each shelling out to `rustc` on their own. For
  library users this is breaking: `RustcCfgEvaluator` is constructed with the
  resolved host (`RustcCfgEvaluator::new(Option<TargetTriple>)`) and no longer
  implements `Default`, and `ensure_missing_targets_installed` reads the host
  from the execution plans. When detection fails, each consumer degrades
  explicitly: driver and `--target` decisions treat every target as cross,
  target installation skips itself, and evaluating `cfg(cross)` errors at the
  expression that needs the host.

### Fixed

- The automatic cross-driver probe now requires `cargo-zigbuild --version` to
  exit successfully instead of merely spawning. A broken installation — for
  example a tool-manager shim with no version configured — previously passed
  the probe, and every cross row then failed with zero errors and zero
  warnings. It now takes the same warn-and-fall-back-to-plain-cargo path as a
  missing driver, with the probe's stderr included in the warning so the fix
  (often printed verbatim by the shim) is visible.

## [0.4.4]

### Added

- Every cargo-fc boolean flag now takes an optional inline value, so a default
  set in `Cargo.toml` can be turned back off for one invocation:
  `--summary-only=false`, `--dedupe=off`, `--fail-fast=0`. A bare flag still
  means `=true`, and `yes`/`no`, `on`/`off`, `1`/`0` are accepted alongside
  `true`/`false` — the spellings `CARGO_FC_VERBOSE` already took. Previously an
  inline value was rejected outright and config-only defaults such as
  `dedupe = true` could not be overridden from the command line at all. There
  are deliberately no `--no-<flag>` spellings: those tokens belong to cargo
  (`--no-fail-fast` for `test`, `--no-dedupe` for `tree`), which cargo-fc
  forwards untouched.

- `--prune-implied`, the CLI spelling of the config key of the same name.
  Pruning is on by default, so `--prune-implied=false` is the way to disable it
  for one run.

- `omit_host_target_flag` config key and the matching `--omit-host-target-flag`
  flag, opting out of the host `--target` omission below. Set it to `false` to
  build the host row under `target/<triple>/` like every other configured
  target — for uniform artifact paths, or to keep `build.rustflags` off build
  scripts and proc macros. It resolves per package-target like every other flag,
  and is the only cargo-fc flag whose default is on.

### Changed

- A configured target that is the host no longer gets an injected
  `--target <triple>`. Cargo already defaults to the host, so the flag changed
  nothing about what was built — but it moved the output from `target/debug`
  into `target/<triple>/`, where an ordinary `cargo build` (which passes no
  `--target`) could not reuse any of it, and it stopped Cargo from applying
  `build.rustflags` to build scripts and proc macros, fingerprinting those units
  differently from every other build in the same directory. A workspace that
  lists its host among `targets` therefore maintained a second full copy of the
  host build. An aggregated invocation that mixes the host with cross targets
  still passes every `--target`, including the host's, and `--target` on the CLI
  or `CARGO_BUILD_TARGET` are untouched.

- The automatic build driver is now chosen per target instead of per run. The
  host target builds with plain `cargo` and only non-host targets fall back to
  `cargo-zigbuild`; previously a single non-host target in the configured list
  switched every row, host included, to the cross driver. `cargo-zigbuild`
  rewrites the C and linker environment, so the host rows it produced were
  fingerprint-incompatible with an ordinary `cargo check` / `cargo test` in the
  same target directory: alternating between the two rebuilt the graph each
  time (87 crates in one workspace measured here), which read as cargo-fc not
  caching at all. Host rows now reuse — and are reused by — everyday Cargo
  builds. Explicit `--driver` and `driver` config are unaffected, and a target
  override can still pin either choice per package, target, or subcommand.

### Deprecated

- The `no_prune_implied` config key and the `--no-prune-implied` flag, in favour
  of `prune_implied` / `--prune-implied` with an inline value, so that one
  setting no longer has two spellings that must be kept from contradicting each
  other.

- Every deprecated spelling now behaves the same way, whichever one it is: it
  still parses and folds into the key that replaced it, using it warns and names
  that key, and spelling one setting both ways in a single scope — or on one
  command line — is a hard error. None of them appear in the documentation any
  more, and all will be removed in a future release. Bringing
  `skip_feature_sets`, `denylist`, `exact_combinations`, and `replace` under that
  contract changes two things: `replace = true` warns at all, which it never did
  before, and pairing any of these with the key that replaced it is rejected
  rather than silently merged (the feature keys) or settled by precedence
  (`replace`).

## [0.4.3]

### Added

- A leading `+toolchain` is now consumed by cargo-fc and applied to every Cargo
  invocation through `RUSTUP_TOOLCHAIN` and `CARGO`, instead of being forwarded
  as an argument. Forwarding never worked when cargo-fc ran as a cargo
  subcommand: rustup consumes `+toolchain` from the first argument and Cargo
  then points `CARGO` at a toolchain-pinned binary, which rejects `+nightly` as
  an unknown subcommand. Applying the override through the environment also
  reaches `rustc`, the build driver, and the Cargo that a wrapper alias spawns,
  and it is what makes a toolchain pinnable from a cargo alias body:
  `unused = "fc +nightly udeps --maximal-features --all-targets"`. A child `env`
  setting for either variable still wins. An unknown toolchain is now an error
  instead of a silent fallback to the current one; without rustup installed the
  token is left in the forwarded arguments as before.

## [0.4.2]

### Added

- Added `--maximal-features` to run only the maximal feature sets of each
  package-target matrix: combinations that are not a subset of another
  generated combination. An unconstrained matrix collapses into a single
  all-features invocation per package-target, while mutually exclusive
  features, excluded combinations, and other matrix constraints keep one
  invocation per remaining maximal alternative. Implied-feature pruning still
  applies, so a collapsed row runs as its canonical pruned spelling. The flag
  suits commands that need broad feature reachability without per-interaction
  coverage — for example unused-dependency auditing via
  `cargo +nightly fc udeps --maximal-features` — and also collapses
  `cargo fc matrix` output.
- `maximal_features` is also a configurable flag default like every other
  cargo-fc boolean flag: it resolves per package-target through the normal
  workspace, package, target, and `subcommands` precedence chain, with the
  explicit CLI flag overlaid last. For example,
  `[workspace.metadata.cargo-fc.subcommands.udeps] maximal_features = true`
  makes `cargo fc udeps` always run maximal feature sets, and one package can
  collapse while another keeps its full matrix.

### Changed

- Generated Cargo invocations now qualify features as
  `--features=<package>/<feature>`, so the planned package's features stay
  selected even when forwarded arguments broaden Cargo's package selection
  (for example `--workspace`).
- cargo-fc's help, documentation, and examples no longer suggest excluding the
  `default` feature from matrices. cargo-fc passes `--no-default-features` and
  enables each row's features explicitly, so a row containing `default`
  reproduces an ordinary Cargo default-feature invocation and belongs in the
  matrix when that configuration must stay covered.

## [0.4.1]

### Added

- Added scoped `env = { override = {...}, add = {...}, remove = [...] }`
  configuration for matrix-cell Cargo processes. Environment patches follow
  the normal workspace/package, target, and subcommand precedence chain;
  support `inherit = false`; can remove ambient variables without clearing the
  rest of the environment; and compose with cargo-fc's `CARGO_DRIVER`, color,
  and `--errors-only` injections. Values are redacted from debug output and
  diagnostics and are not added to matrix JSON.
- Added repeatable `--env KEY=VALUE` and `--unset-env KEY` overrides. They apply
  after scoped config, allowing one-off commands to replace or cancel values
  introduced by the resolved manifest configuration.

### Changed

- `--aggregate-targets` now groups by resolved driver and child environment.
  Packages whose targets resolve different drivers no longer disable
  aggregation entirely; cargo-fc splits them into compatible aggregate
  invocations instead.

## [0.4.0]

### Added

- Added patchable `mutually_exclusive_features` groups for declaring disjoint
  feature alternatives while preserving the powerset over all other features.
  Global matrices generate these constraints directly, so `max_combinations`
  measures the constrained matrix rather than a rejected full powerset.
  Conflicting forced members and overlapping groups error, and
  `include_feature_sets` remains an exact-set escape hatch.

### Changed

- **Breaking:** configuration is now validated strictly, before anything runs.
  Referencing a feature the package does not declare — in any feature-matrix
  key, any scope (including non-matching `target.'cfg(...)'` sections), and any
  patch operation — is a hard error instead of being silently ignored. The same
  applies to `exclude_packages` entries that are not workspace members and to
  CLI `--exclude` names (previously a warning; unknown `-p` names already
  failed). There is no exemption for `default`: excluding it on a package that
  declares no `default` feature is an error, matching `cargo --features`
  strictness. Typos and stale entries after feature renames now fail loudly
  instead of silently changing the matrix.

- The per-section toggle that discards inherited config is now spelled
  `inherit = false` (with `inherit = true` as the default) instead of
  `replace = true`. The behavior is unchanged: a section that sets
  `inherit = false` discards everything broader in the precedence chain and
  starts from a fresh default config, and it still may not combine
  `inherit = false` with `add`/`remove` patch operations in the same section.

### Deprecated

- `replace = true` is now a deprecated alias for `inherit = false`. It is still
  parsed for backward compatibility, so existing configs keep working, but it is
  no longer documented. Prefer `inherit = false`. When both keys appear in the
  same section, the explicit `inherit` wins over the legacy `replace`.

## [0.3.0]

### Added

- Per-subcommand feature-matrix overrides. A
  `[package.metadata.cargo-fc.subcommands.<command>]` table now accepts the same
  feature-shaping keys as a target override (`exclude_features`,
  `include_features`, `only_features`, `*_feature_sets`,
  `skip_optional_dependencies`, `no_empty_feature_set`, `max_combinations`,
  `matrix`), so the feature combinations built for one cargo subcommand can differ from another — for
  example enabling a feature for `cargo fc build` but excluding it for
  `cargo fc test`. Target and subcommand overrides compose via
  `target.'cfg(...)'.subcommands.<command>`, and resolve broad-to-narrow
  (package → subcommand → target → target×subcommand) mirroring flag precedence.
  These keys are per-package; workspace-scope subcommand tables continue to
  accept only the `targets` capability and cargo-fc flags.
- Patch-object forms are now accepted at base scopes that previously accepted
  only plain arrays, including package-base feature keys and workspace-base
  `exclude_packages` / `targets`.
- Added `max_combinations` package feature-matrix config to override the
  default 100000-combination safety limit.

### Changed

- `replace = true` now uses one precedence-chain reset rule for every setting.
  In particular, package-scope resets also discard inherited workspace
  `targets`, and `expand_targets` falls back to the command default when a
  broader explicit value is reset away.
- `replace = true` combined with `add` or `remove` in the same section is now an
  error for every patch-typed setting, including `targets` and
  `exclude_packages`.
- That `replace = true` + `add`/`remove` rule is enforced during config
  validation, so invalid replacing sections now error even if a narrower reset
  would shadow them or the target cfg would not match the current invocation.
- Multiple matching target cfg sections may now all set `replace = true`; the
  reset marker is combined consistently while real value conflicts are still
  rejected.
- `targets` override and add patches now preserve declaration order instead of
  sorting set-backed values.
- `driver = ""` or whitespace-only `driver` values are rejected during config
  validation in every scope.
- Target-capability explicitness is based on the final resolved
  `expand_targets` value after resets, rather than on broader values that may
  have been discarded.
- The crate-root Rust API now exports only the small set of common entry
  points; raw config schema and patch types remain available under their module
  paths. The CLI is the supported interface, and the Rust API has no stability
  guarantees.
- cargo-fc parser commands are now positional: bare `matrix` / `version` are
  cargo-fc commands only at the cargo subcommand position, and `--help` /
  `--version` after a cargo subcommand are forwarded to Cargo.
- Repeated cargo-fc value flags such as `--driver` now resolve last-wins.
- `--errors-only` now appends `-Awarnings` after ambient `RUSTFLAGS`, and
  extends `CARGO_ENCODED_RUSTFLAGS` when that variable is present.
- `CARGO_FC_VERBOSE` is now the preferred verbose-header environment variable;
  `VERBOSE` remains as a deprecated fallback.
- `cargo fc` with no subcommand prints help instead of running a matrix of
  plain `cargo` invocations.
- Child diagnostics and progress now stream on stderr; stdout is reserved for
  summaries and matrix JSON.
- Automatically selected `cargo-zigbuild` falls back to plain Cargo when the
  driver is not installed. Explicitly configured drivers still fail if missing.

## [0.2.3]

### Added

- cargo-fc now exports the build driver it selected for each invocation to the
  child process via the `CARGO_DRIVER` environment variable. Aliases that run
  under cargo-fc for non-host targets and invoke cargo under the hood may want to
  invoke the driver passed by cargo-fc via the `CARGO_DRIVER` env var instead, so
  that cross compilation works transparently.

## [0.2.2]

### Fixed

- Fixed `--aggregate-targets` for aliases that expand through `cargo run -- ...`
  wrappers, avoiding a misleading direct-`run` fallback note when target args
  are passed to the wrapped command.
- Fixed `--diagnostics-only` and `--dedupe` for aliases that expand through
  `cargo run -- ...` wrappers so the generated `--message-format` argument is
  passed to the wrapped command instead of the wrapper package.
- Fixed run aliases such as `serve = "run --package app"` so user program
  arguments after `--` do not make cargo-fc pass generated matrix arguments to
  the program instead of Cargo.
- Fixed explicit `--target` detection for aliases that expand through
  `cargo run -- ...` wrappers.
- Fixed alias-defined wrapper `cargo run` flags such as `--target` and
  `--features` so they continue to configure the wrapper package instead of
  being treated as cargo-fc target planning or target-package feature matrix
  input.
- Fixed diagnostics suppression so only Cargo's actual `--message-format` flag
  disables cargo-fc diagnostics mode; similarly named wrapper/program flags are
  left alone.
- Fixed wrapper-package `--message-format` flags so they do not suppress
  diagnostics mode for the wrapped command.
- Fixed aliases whose wrapped command has its own `--` separator so generated
  cargo-fc args are inserted before the wrapped command's program arguments.

## [0.2.1]

### Changed

- Common cargo plugin commands such as `nextest`, `audit`, `deny`, `machete`,
  `udeps`, and `leptos` no longer print configured-target or diagnostics
  capability hints by default. They still do not receive target or diagnostics
  capability unless configured explicitly.

### Fixed

- Fixed cargo aliases that expand through `cargo run --package <wrapper>
  -- ...`, including nested aliases, so cargo-fc now passes generated
  `--package`, `--target`, and `--features` arguments to the wrapper after `--`
  instead of applying them to the wrapper package itself.

## [0.2.0]

### Breaking Changes

- Simplified the Rust library API while keeping CLI, TOML, and matrix JSON
  behavior unchanged. Implementation modules such as `cli`, `runner`,
  `diagnostics_only`, and `tee` are no longer public modules.
- Replaced nested implementation paths with root-level library exports for the
  supported core API, including config types, target planning, execution
  planning, matrix row generation, and execution.
- Removed legacy Rust API helpers and shims, including `MatrixOptions`,
  `print_feature_matrix_for_target`, `run_cargo_command_for_target`,
  `ArgumentParser`, and public summary/output parsing helpers.
- Changed `build_execution_plans` to require an explicit `PlanBuildContext` and
  `FlagConfig` instead of constructing hidden defaults or accepting CLI `Options`.
- Unknown keys in cargo-fc metadata tables now fail fast instead of being
  silently ignored. This catches misspelled config such as `fail-fast` with a
  hint to use underscore-separated keys.
- Changed `cargo fc matrix` row shape. cargo-fc now owns the top-level
  `name`, `target`, `features`, and `metadata` fields. Custom package matrix
  fields from `[package.metadata.cargo-fc].matrix` or
  `[package.metadata.cargo-fc.matrix]` now appear under `metadata` instead of
  being merged at the top level.
- Added `target` to every `cargo fc matrix` row. Matrix consumers should use
  `row.target` for the effective target triple and `row.metadata.<key>` for
  user-defined fields.
- Made `targets`, workspace `target.'cfg(...)'`, and workspace `subcommands`
  cargo-fc metadata keys active. Repositories that previously used those keys
  for unrelated local data must rename them.
- Configured target lists now apply to all target-capable Cargo commands by
  default, including `build`, `check`, `clippy`, `doc`, `test`, and `run`.
  Foreign-target `test` and `run` usually fail unless narrowed with
  `--target`, disabled with `--no-targets`, or disabled for that command in
  workspace metadata.
- Unknown Cargo aliases and custom subcommands do not receive configured
  targets unless explicitly opted in with
  `[workspace.metadata.cargo-fc.subcommands.<name>] targets = true`.
- Removed the redundant public target-detector API in favor of
  `TargetEnvironment`, `parse_cli_target`, and `host_triple`.

### Added

- Added automatic `cargo-zigbuild` driver selection for planned non-host targets
  so cross-compiling crates with native C dependencies can work through the same
  `cargo fc` invocation.
- Added `--driver <bin>` and `[workspace.metadata.cargo-fc] driver = "<bin>"`
  to override the build driver, including forcing plain Cargo with
  `driver = "cargo"`.
- Added Cargo alias resolution from `.cargo/config.toml`, including nested
  aliases, so aliases such as `lint = "clippy --all-targets --no-deps"` are
  rewritten before invoking wrappers like `cargo-zigbuild`.
- Added config defaults for cargo-fc boolean flags, including `summary_only`,
  `diagnostics_only`, `dedupe`, `pedantic`, `errors_only`, `packages_only`,
  `fail_fast`, `no_prune_implied`, `show_pruned`, `aggregate_targets`,
  `no_targets`, `install_missing_targets`, and
  `only_packages_with_lib_target`.
- Added resolved flag precedence across workspace, matching workspace target,
  package, matching package target, and explicit CLI scopes, with matching
  `subcommands.<name>` tables applied immediately after each config scope.
- Added package-level and target-specific `subcommands.<name>` flag defaults,
  including target+subcommand tables such as
  `[package.metadata.cargo-fc.target.'cfg(...)'.subcommands.clippy]`.
- Added per-subcommand diagnostics flag overrides so custom commands and
  diagnostics-unsafe built-ins can opt into diagnostics mode with the same
  `diagnostics_only = true` or `dedupe = true` keys used elsewhere.
- Added workspace-level configured targets:
  `[workspace.metadata.cargo-fc] targets = ["<triple>", ...]`.
- Added package-level configured targets:
  `[package.metadata.cargo-fc] targets = ["<triple>", ...]`.
- Added package-level target opt-out with `targets = []`, which falls back to
  the single effective Cargo target for that package.
- Added target-specific workspace package selection via
  `[workspace.metadata.cargo-fc.target.'cfg(...)']` with `exclude_packages`
  patches.
- Added per-subcommand target capability overrides via
  `[workspace.metadata.cargo-fc.subcommands.<name>] targets = true|false`.
- Added `--no-targets` to ignore configured target lists for one invocation.
- Added explicit opt-in missing target installation with
  `--install-missing-targets` and
  `[workspace.metadata.cargo-fc] install_missing_targets = true`.
- Added `--aggregate-targets` to batch compatible configured targets for the
  same package and feature combination into one Cargo invocation.
- Added per-target execution planning so `cargo fc check`, `cargo fc clippy`,
  and other target-capable commands can cover each configured target's cfg view
  in one command.
- Added per-target attribution in command headers, summaries, diagnostics-only
  output, and dedupe reporting when target selection is explicit or configured.
- Added GitHub Actions documentation for generating target-aware matrices and
  for using one `cargo fc check` or `cargo fc clippy` invocation in CI.

### Changed

- Missing build drivers now produce an actionable warning explaining how to
  install `cargo-zigbuild`/zig or override the driver.
- Explicit cargo-fc CLI flags now overlay config defaults last. Broad
  config-driven diagnostics apply only to built-in diagnostics-safe commands,
  while subcommand-local diagnostics flags and explicit diagnostics CLI flags
  always win.
- Explicit Cargo `--target <triple>` wins globally over configured target
  lists. Without an explicit CLI target, configured package/workspace targets
  take precedence over `CARGO_BUILD_TARGET`, then fall back to
  `CARGO_BUILD_TARGET`, then the host target.
- Matrix generation now goes through the same target and execution planning path
  as command execution, so target-specific package config and workspace package
  exclusions are resolved consistently.
- Matrix JSON object keys are serialized in deterministic sorted order.
- Target-specific matrix metadata merges tables recursively; arrays and scalar
  values replace the base value.
- Summary totals and pruned-combination summaries are keyed by package, target,
  and feature set so identical feature sets across targets no longer collapse.
- Invalid or unavailable target cfg evaluation errors now surface rustc's reason
  at the cfg-evaluator boundary.
