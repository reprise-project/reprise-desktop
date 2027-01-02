# Contributing

Issues and pull requests are welcome. Open an issue first for anything larger than a bug fix.

## Build

See [docs/install.md](docs/install.md) for requirements and how to build and run Reprise.

## Run checks before opening a pull request

    cargo fmt --check
    cargo clippy --workspace --all-targets -- -D warnings
    scripts/pin-env cargo nextest run --workspace

`scripts/pin-env` sets up the fonts and environment the [pixel tests](#run-pixel-and-ui-checks) need. Its first run downloads the fonts. Under it, the tests of the thumbnail jail and of HEIC pictures fail without `bubblewrap` and `libde265`.

`cargo nextest` ([cargo-nextest](https://nexte.st) 0.9.149+) reads `.config/nextest.toml` and runs each test in its own process. `scripts/pin-env cargo test --workspace` runs the same tests without it.

Run `scripts/pin-env scripts/affected-tests [BASE]` (default `origin/main`) to test only the changed crates, the crates that depend on them or read their files, and the whole-tree checks. It finds such reads by the `..` in their path, so write a path out of your own crate with `..`, and put a test that reads the whole tree in `tests/`, where it runs alone.

CI runs these checks as a non-root user in an Arch image from `.github/ci-image/`. Run tests as a normal user too, because root bypasses read-only directory checks. If you edit `.github/ci-image/` or `.github/pacman.sh`, update the image tag in the workflows using `.github/ci-image/tag.sh`.

CI tests a pull request from a fork or a bot on every push. A maintainer's pull request from a branch of this repository runs it in the merge queue only, so run the checks above before queueing it.

The stopped-mount tests mount FUSE in a user namespace of their own and skip where the host allows none. CI sets `REPRISE_TEST_MOUNTS=1`, which fails them instead. Set it too where `unshare --user --map-root-user --mount` works and `/dev/fuse` opens.

The tests of the hardware video encoders and of kernel TLS never run in CI. After a change to either, run `scripts/hw-tests` on a computer with a graphics card, for kernel TLS after `modprobe tls`. It ends with what ran and what the computer lacks.

New crates whose tests touch HOME, XDG folders, D-Bus or a display add `#[cfg(test)] reprisebus::test_session!();` at the crate root. It gives the test process empty folders and no bus, so code needs no guard of its own to keep a test from yours. `reprisekit`, which does not link `reprisebus`, takes the same macro from `reprisexdg`.

## Run pixel and UI checks

Pixel tests pin Wine 9.0 Tahoma, Noto Sans 2.015, Noto Color Emoji 2.051 and DejaVu. Run them through `scripts/pin-env`.

`scripts/pin-env` sets `REPRISE_TEST_FONTS` (using `scripts/test-fonts.sh`) and `REPRISE_TEST_STRICT=1` under a DejaVu-only fontconfig, and clears every locale variable as CI sets none. Pixel tests fail without `REPRISE_TEST_FONTS` or if they load an unlisted font. Painters that request another family take the font as a parameter so tests can pass Tahoma. A test build names its user `builder`, CI's account, whoever runs it, so a pin that shows the Home folder's name draws the same everywhere.

- **D-Bus fakes.** Serve fakes with `Builder::serve_at` or `reprisebus::testbus::serve` instead of `ObjectServer::at` (`crates/reprisebus/tests/served.rs` enforces this). Connect with `testbus::connect` (10 s timeout).
- **Pixel-neutral changes.** Run `scripts/pixels-unchanged.sh [--with-blue] BASE` to confirm no gallery or preview PNG changed. It draws only what your changes reach and names what it left out; `--all` draws everything, and `--expect REGEX` lists the pictures you mean to change. It tests the pixel pins too: a pin that moved, blessed or not, is listed with both hashes, and its two pictures are in `target/pixels/pins/`. Name a helper that compares pins `pin_...`, or its callers are left out.
- **Pinned hashes.** Store hashes in `tests/pins/` via `check_pins!` (`pins::check` in reprisekit), never inline (`crates/reprisechecks/tests/sources.rs` rejects inline 64-bit literals). Run `REPRISE_BLESS=1 scripts/pin-env cargo test -p <crate>` after intentional visual changes and review the diff. With `REPRISE_PIN_PICTURES=/some/folder`, a run writes each picture there as `HASH.png`: run a failed test that way on the base and on your branch, and the folder holds the two pictures its message names.
- **Text at 200%.** `clip_test` checks gallery pages at 200% text against `crates/reprisekit/tests/pins/text_clip_200.txt`. Size rows from `theme.controls()` or `theme.text`.
- **Text without Tahoma.** `fit_test` and app `text_fit` tests compare Tahoma against DejaVu Sans Book (`pins::without_tahoma`) using `tests/pins/text_fit_without_tahoma.txt`. Size controls from measured text (`Form` fit or `ListView::fit_titles`).
- **UI strings.** Wrap user-visible text in `tr!("id")` with English in `locale/en.ftl`. `cargo test -p reprisekit` runs `scripts/i18n-check`. See [docs/i18n.md](docs/i18n.md).
- **Dependency changes.** Run `scripts/feature-drift` (must print nothing; fix splits in `crates/reprisekit-pins` or `crates/repriseapp-pins`). Update `docs/install.md`, `packaging/arch/PKGBUILD` and `packaging/deb` (`build-depends` for linked `-dev` libs, `Depends` or `Recommends` in `build.sh` for runtime deps). An optional package is a name and up to eight words in the PKGBUILD; a feature that uses a listed package edits `docs/install.md` only.

## Debug switches

These environment variables are for checks by hand. Installed builds read them too. Set one for the session, or for the program that reads it.

A main-loop turn over 2 s logs the main thread's backtrace, state and syscall to the journal, repeating at 10 s and every 30 s. Two of them test it:

- `REPRISE_STALL_ON_RELOAD=<ms>`: blocks the main loop for `ms` when a file in the config directory changes.
- `REPRISE_COMMIT_DELAY=<connector>:<ms>`: delays commits on that connector (append `:modeset`, such as `HDMI-A-1:5000:modeset`, to delay only modesets).

The others stand in for hardware and long waits, or check drawing:

- `REPRISE_CHECK_FRAMES=1`: a program draws each partly drawn frame again as a whole and logs one that differs.
- `REPRISE_SYSFS_ROOT=<dir>`: the compositor reads `<dir>` in place of `/sys` for backlights and monitors, and writes the brightness to its file there. For a computer without a backlight.
- `REPRISE_BLUEZ_BUS=session`: `reprise-bluetooth` looks for BlueZ on the session bus, where a stand-in service can take its name.
- `REPRISE_LOW_SPACE_PATHS=<dir>[:<dir>...]`: `reprise-drives` watches these folders for low disk space in place of `$HOME` and `/`. Mount a small file system on one.
- `REPRISE_ZIP_DEADLINE_SECS=<s>`: a change inside a zip file gives up after `<s>` seconds without a step.

## Understand the code layout

Every UI element is a control in `crates/reprisekit` with the parts a host calls, each taking its rect: a pure model (state and keys), a layout, `draw` into a `Canvas`, `hit` where the pointer does something and `access` for what a person can use or read.

Controls and the `classic`, `blue`, `glass` and `look` modules have no Smithay, seat, timer, clipboard or filesystem code: they take data and the time (`now: Instant`) as arguments. Only root modules of `reprisekit` use the file system, as to load fonts, icons, themes and translations. Hosts (`src/*view.rs` and `crates/repriseapp`) are glue only. Shared behaviour belongs in `reprisekit`, and you should extend existing controls before adding new ones.

Interface-specific code lives in `classic`, `blue` or `glass` (`crates/reprisekit/tests/layers.rs` enforces module boundaries). Controls and hosts draw shared widgets via `reprisekit::look::widgets` with `theme.paint()`. Only Classic painters call `classic::widgets` directly.

Programs in `crates/apps` are libraries compiled into one `reprise-apps` binary, selected by symlink name or first argument (`cargo run -p reprise-apps -- reprise-notepad`).

A control is done when a unit test pins its pixels, `cargo run -p reprisekit --example gallery` draws it (`crates/reprisekit/examples/gallery/`), and one host displays it.

## Draw art

Draw art in code from shapes and named colours so it follows colour schemes. Only small icons are PNGs, stored in `crates/reprisekit/src/art/icons`.

## Write commits

Use [Conventional Commits](https://www.conventionalcommits.org/): `fix(settings): ...`, `feat(glass): ...`, `chore: ...`. Put one change per commit and say why.
