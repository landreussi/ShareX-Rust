# Development

How we work together (branches, ownership, what makes a PR done) is in [AGENTS.md](../../AGENTS.md); who is doing what is in [STATUS.md](STATUS.md).

## Build and run

```sh
cargo build -p sharex
cargo run -p sharex -- -portable                           # ShareX; settings and screenshots in target/debug/ShareX
cargo run -p sharex -- -portable -RectangleRegion          # ShareX, starting a region capture
cargo run -p sharex -- -portable -ImageEditor path/to/image.png   # ShareX's Image editor job
cargo run -p sharex -- --image-editor path/to/image.png    # the standalone Image Editor
cargo test --workspace
```

A build makes three executables, which ship together in one folder (matching C# `ShareX.exe` and
`ShareX_NativeMessagingHost.exe`, plus the lightweight Linux/cross-platform hotkey trigger client):

- `sharex`: ShareX. `cargo build` builds only this one (`default-members`).
- `sharex-trigger`: lightweight hotkey trigger client (`cargo build -p sharex-trigger`) that forwards capture jobs, tasks, or files to a running `sharex` instance over `sharex-ipc` without starting GPUI.
- `sharex-native-messaging-host`: the browser extension's native messaging host (`cargo build -p
  sharex-native-messaging-host`). On Windows its build also puts `host-manifest-chrome.json` and
  `host-manifest-firefox.json` next to the executables; the Integration page registers those files with Chrome and
  Firefox, and they name the host by its file name. A release builds all binaries (`cargo build --release -p sharex -p
  sharex-trigger -p sharex-native-messaging-host`) and ships the executables, the two manifests, `ShareX_File_Icon.ico`, the OCR models in `Models/` (copied there by `sharex-ocr`'s build) and ONNX Runtime, which `sharex-onnx`'s build downloads once from NuGet and copies there: `onnxruntime.dll`, `onnxruntime_providers_shared.dll` and `DirectML.dll` (for the Background remover's GPU device) on Windows, `libonnxruntime.so` and `libonnxruntime_providers_shared.so` on Linux, `libonnxruntime.dylib` on macOS (Apple silicon only: Microsoft ships none for Intel macOS), and their licences and third-party notices in `Licenses/`, where `sharex-tools`' build also writes the Independent JPEG Group's notice for its JPEG writer (`libjpeg-turbo_license.txt`). The packaging scripts in `packaging/` copy them and stop when one is missing. `sharex-trigger` lands beside `sharex`; on Linux `install-linux.sh`, the `.deb` and the `.rpm` also link it into `bin/` so compositor bindings find it on `PATH`, the AppImage runs it as `ShareX-….AppImage --trigger <job>`, and on macOS it is `ShareX.app/Contents/MacOS/sharex-trigger`. Without them ShareX still starts and only OCR and the Background remover report ONNX Runtime missing. Offline, set `SHAREX_ONNXRUNTIME_SKIP_DOWNLOAD=1` or `CARGO_NET_OFFLINE=true` (`cargo --offline` alone doesn't tell the build script) and point `ORT_DYLIB_PATH` at a library (debug builds only: a release build loads only the library next to it).

The packaging scripts also write `Licenses/ThirdPartyNotices.txt` with `python3 scripts/third-party-notices.py --output <file>`: the licences of every crate in the executables and of the other third-party work in the packages, from the `Cargo.lock` being packaged. It is not committed, so a crate update needs no second commit. CI runs the script with `--check`, which fails when a crate has a notice file in a subfolder that its `NESTED` list does not cover, or no licence file and no template; fix the script in that pull request. Code ported or data copied from elsewhere gets an entry in the script's `OTHER` list.

Without `-portable` (or `-sandbox`, which saves nothing) ShareX uses the real personal folder (`Documents/ShareX` or the
path in `PersonalPath.cfg`) and writes its settings there on exit, like the C# ShareX: use `-portable` while developing.
A new settings folder opens the start screen first, as the C# app does on its first run; it saves its choices when
closed and does not come back. `-sandbox` never shows it.

Dependencies are optimized in debug builds (`[profile.dev.package."*"]`) because GPUI is slow unoptimized; the
workspace crates stay fast to compile.

Linux needs the packages listed in `.github/workflows/rust.yml`.

## GPUI Kit source

Read the source when you debug a window, input, layout or control problem. ShareX has two layers under it:

| Layer | Crates | Source |
|---|---|---|
| GPUI Kit: controls, theme, assets | `gpui-kit`, `gpui-component`, `gpui-component-macros`, `gpui-base`, `gpui-kit-assets` | [ShareX/gpui-kit](https://github.com/ShareX/gpui-kit), branch `sharex`: the upstream tag that `Cargo.toml` names, plus the patches in its `PATCHES.md`. ShareX builds it, pinned by `rev`. Clone it next to this checkout, as `../gpui-kit` |
| GPUI itself: windows, input, text, rendering and the platform code | `gpui-fast` and `gpui-fast-*` (GPUI Fast), with a few `gpui-pre-*` crates it shares with Zed's GPUI | Not in that repo. GPUI Fast is [longbridge/gpui-fast](https://github.com/longbridge/gpui-fast) (a copy: [ShareX/gpui-fast](https://github.com/ShareX/gpui-fast)), GPUI with its layout and rendering reworked to keep what did not change between frames, published to crates.io with a tag per version. Cargo unpacks the source that gets built under `~/.cargo/registry/src/*/`. `cargo metadata --format-version 1` gives each crate's folder as `manifest_path` |

```sh
git clone -b sharex https://github.com/ShareX/gpui-kit.git ../gpui-kit
```

ShareX builds the five GPUI Kit crates from that repository, at the `rev` in `[patch.crates-io]`, not from crates.io.
Cargo fetches them itself, with no clone or sign-in while the repository is public, and their source is under
`~/.cargo/git/checkouts/`. The version is `x.y.z+sharex.N`: the `=x.y.z` requirement still matches, and logs show
the copy is ours. To add logging or try a fix in GPUI Kit, build against the clone:

```sh
cargo build -p sharex --config scripts/gpui-kit-local.toml
```

The clone must be at the version `Cargo.toml` pins: Cargo ignores a patch of any other version and warns that it was not
used. This build rewrites `Cargo.lock`, so restore it afterwards (`git restore Cargo.lock`, which also drops any other
change to it that you haven't committed) and never commit it from such a build. A fix worth keeping goes on the `sharex`
branch as its own commit with a row in `PATCHES.md`; raise N in the five crates and run their tests, then, in a PR of
its own, move the five `rev`s in the root `Cargo.toml`, `GPUI_KIT_VERSION` in `display_diagnostics.rs` and the lock
entries. Update only those entries: `cargo update -p` can move unrelated versions with them. Never push `main` or a
tag of that repository: a `v*` tag starts upstream's release workflow.

When you move to a new GPUI Kit version, update `sharex` as `PATCHES.md` describes and move the `rev`s with it, or the
patch goes unused and Cargo only warns (`startup_log`'s test fails then). With default features off,
`Cargo.toml` must keep `gpui-fast` (the engine) and `x11` (Linux X11); `startup_log.rs` names the `gpui-fast` version
and its test checks it against `Cargo.lock`. `crates/sharex-ui/src/sys/windows.rs` and `sys/linux_platform.rs` wrap
GPUI's `Platform` trait: compare the trait with the old version, because a new method that has a default builds
without being passed through.

0.13.0 moved ShareX from Zed's GPUI (`gpui-pre`) to GPUI Fast. Its `App::open_window` opens the window on a later
turn of the main thread and returns a task, which cancels the window when dropped: act on the window with
`sharex_ui::when_open`, or `sharex_ui::open_detached` when only a failure matters, never `let _ =`. A single window kept
in a global stores its handle from the build closure (`window.window_handle().downcast()`), so a second request that
comes before the task has finished finds it.

ShareX also builds four packages patched in the public
[ShareX/gpui-fast](https://github.com/ShareX/gpui-fast) (see [DEPENDENCIES.md](DEPENDENCIES.md)): `gpui-fast-linux`,
`gpui-fast`, `gpui-fast-macos` and `accesskit_atspi_common`. Cargo fetches it
itself, with no clone or sign-in, and its source is under `~/.cargo/git/checkouts/`. The branch `sharex` is GPUI Fast at
the tag that `gpui-fast-linux` was published from, plus one commit per patch in `crates/gpui_platform_linux`, a row for each in its
`PATCHES.md`, and `sharex/gpui-fast-linux/Cargo.toml`, the package ShareX builds (version `0.1.23+sharex.N`). To change it,
commit on `sharex`, update `PATCHES.md`, raise N, run `cargo test --manifest-path sharex/gpui-fast-linux/Cargo.toml --lib`,
then move `rev` in the root `Cargo.toml`, `GPUI_LINUX_VERSION` in `startup_log.rs` and the lock entry in a PR of its own.
The core crate works the same way: its patches are commits in `crates/gpui`, the package ShareX builds is
`sharex/gpui-fast/Cargo.toml` (also `0.1.23+sharex.N`, its own N), its tests run with
`cargo test --manifest-path sharex/gpui-fast/Cargo.toml --lib`, and its version is `GPUI_CORE_VERSION` in
`startup_log.rs`. All four packages (these two and the two below) come from the same `rev`.
The macOS platform is a third such package, `sharex/gpui-fast-macos/Cargo.toml` (also `0.1.23+sharex.N`, its own N),
with its patches in `crates/gpui_platform_macos`; its tests need macOS
(`cargo test --manifest-path sharex/gpui-fast-macos/Cargo.toml --lib`).
A crate that GPUI Fast pulls in is patched in the same repository (AGENTS.md rule 14): `sharex/accesskit_atspi_common` is
AccessKit's published `accesskit_atspi_common` 0.21.2 (reached through `accesskit_unix`), its source in that folder,
versioned `0.21.2+sharex.N` and tested with `cargo test --manifest-path sharex/accesskit_atspi_common/Cargo.toml`. Each of
the two has its own `[patch.crates-io]` entry at the same `rev` (#1908, #1921, #1226), and `startup_log.rs`'s test checks that
the lock has them. (`gpui-fast-windows` and `gpui-fast-apple` build unpatched from crates.io as of `0.1.23`.)
Never push `main` or a tag of that repository: a `v*` tag starts upstream's publish workflow. To move to a new GPUI Fast
version, rebase `sharex` onto its tag, one patch at a time.

A build and its tests don't show what the app looks like, so compare screenshots of the old and the new version after
an upgrade. With 0.12.0 everything built and passed while the text in every text box was near black on the dark theme:
GPUI Kit now paints it in its own theme's colour. `sharex_ui::text_menu::inherit_text_color` gives it back the colour of
the box around it, and `crates/sharex-ui/tests/text_box_colour.rs` checks that in a headless window.

## Measuring Region Capture startup

`SHAREX_PROFILE_STARTUP=1` logs `startup: <ms> ms <step>` lines from the hotkey or `-RectangleRegion` command to each
overlay's first frame (`sharex-capture/src/profile.rs`); a launch that starts the capture also logs when its process
started. On Windows, `pwsh scripts/measure-region-startup.ps1 -Runs 15` measures a running ShareX and `-Cold` a new
launch each run, in a `-sandbox` ShareX, and prints each step's median, min and max. Build release first. `-Compare`
measures the debug and the release build and prints their medians side by side.

## UI strings and translations

Every UI string is in a YAML locale file, one per catalog and language:
`crates/sharex-l10n/locales/<catalog>/<lang>.yml`, `<catalog>` one of the catalog names in `crates/sharex-l10n/build.rs`
and `<lang>` a language code of the original ShareX catalogs (`de`, `ja-JP`, `ar-YE`). They were converted once from the
RESX catalogs under `legacy/`, which the build no longer reads: edit the YAML files, not the RESX ones. Each file holds
one key, the catalog name, with the strings under it by their RESX name, every value in double quotes:

```yaml
history:
  # Average rate under the total. {0} is a number such as 26 or 2.5.
  StatsWindow_AboutADay: "about {0} a day"
```

To add a string, add it to the catalog's `en.yml` (a `# comment` above it tells translators what it is) and use it as
`tr(m::YourKey)`. Prefer an existing translated key (`h::OutputBoxWindow_Close` for a Close button) over a new one. A
string a language has not translated shows in English.

To translate, by hand or with AI: give the catalog's `en.yml` and the language's file, and add or fix the missing keys
in the language's file only, in `en.yml`'s order. Keep every `{0}`-style placeholder, the key names and the quotes. The
build fails on a folder that is not a catalog name, a file other than `<lang>.yml`, a language `locales/main/` doesn't
have, a key that `en.yml` doesn't have, or a translation whose placeholders differ from English.

`python3 scripts/l10n-status.py` prints how many keys each language is missing (absent or empty), by catalog.
`--lang de` lists German's missing keys with their English text (`--lang all` for every language that misses one),
`--catalog main` limits it to one catalog, and `--check` exits with status 1 when any key is missing. The
`every_language_translates_every_key` test in `sharex-l10n` fails while any language misses a key, so a new string
needs its translations in the same pull request.

## Keeping `target/` small

Cargo never deletes old build output. Every source change leaves a new copy of each test binary behind, so `target/`
grows by gigabytes a day and reached 75 GB on one machine. Two things keep it down:

- The dev profile builds with line tables only (`debug = "line-tables-only"`), which is enough for backtraces and
  panics. In a measurement of the `sharex-uploaders` tests it cut a cold build from 6.9 GB to 2.1 GB. For a debugger that
  needs variables, build with `--profile debug-full`.
- Sweep what has not been used for a while. This is safe during development because it only removes files nobody has
  touched for N days, so the build you are working on stays:

  ```sh
  cargo install cargo-sweep      # once
  scripts/sweep-target.sh        # older than 7 days (scripts\sweep-target.ps1 on Windows)
  ```

  To do it every day, schedule that script: on Linux a `systemd --user` timer or cron entry, on Windows a Task Scheduler
  task. If `target/` is still huge, `cargo clean` once is always safe; the next build is just cold.

A test binary that reports `No such file or directory` for a fixture is stale: it has a manifest path baked in from an
old checkout. `cargo clean -p <crate>` fixes it.

## Comparing with Avalonia ShareX

The Rust build reads nothing from `legacy/`, which is no longer tracked: the files it embeds or ships (sounds, the logo,
the name and emoji lists, the emoji catalog, the OCR models) are copies in the crates' own `assets/` folders and
`crates/sharex-ocr/models`. Tests that compare with the C# sources read them at run time and skip when `legacy/` is
missing.

The C# solution builds with the .NET SDK and is the visual reference. Fetch it into `legacy/` first (git-ignored,
the commit in `scripts/legacy.rev`, [LEGACY-DRIFT.md](LEGACY-DRIFT.md)):

```sh
scripts/fetch-legacy.sh
dotnet build legacy/ShareX.ImageEditor.App/ShareX.ImageEditor.App.csproj -c Release   # standalone editor
dotnet build legacy/ShareX/ShareX.csproj -c Release                                    # full app; run with -portable -multi
```

Run the same scenario in both (same window size, scaling, image, pointer positions), screenshot both windows, and
compare:

```sh
cargo build -p parity --release
target/release/parity compare reference.png port.png out/ [--threshold N] [--crop-border] [--fail]
target/release/parity align reference.png port.png X Y W H [--range N]
target/release/parity batch reference/ port/ out/ [--align-rows] [--crop-border]    # many screens, out/report.md
```

`compare` writes `side-by-side.png`, `diff.png` (the reference dimmed, differing pixels in magenta) and `overlay.png`
(50/50, an offset shows as doubled edges) to `out/`, and prints how many pixels differ and the boxes around the
differing areas, largest first (in the reference's own coordinates). The threshold defaults to 8 (a pixel differs when a
colour channel differs by more). `--fail` exits 1 when anything differs, and `--max-percent P` when the sizes differ or
more than P percent of the pixels do, so it can gate a script. `--crop-border` first cuts a black Windows window border
of up to 3 pixels from each image and prints how much it cut. `align` tries shifts up to `--range` pixels (default 4)
and finds layout shifts (a whole toolbar 1px off), `compare` the remaining rendering differences. More in
[benchmarking/README.md](../../benchmarking/README.md). `batch` compares two folders of
screenshots by file name and writes composites, zoomed crops and `report.md`; `--align-rows` stops a few pixels of
vertical shift from marking the rest of the window as changed. A feature is checked when the remaining differences are
only antialiasing of identical shapes.

### At 125% and 150% on a 100% display (Windows)

Neither app has a scale setting of its own on Windows: GPUI and Avalonia both take the scale from `GetDpiForWindow` and
`GetDpiForMonitor` (`AVALONIA_GLOBAL_SCALE_FACTOR` is read on X11 only). `SHAREX_DEBUG_SCALE_FACTOR` makes one process
see every display at another scale without changing the system's settings: a debug build of the Rust app reads it
(`crates/sharex-ui/src/sys/windows_scale.rs`), and the C# app reads it through a .NET startup hook:

```sh
dotnet build scripts/scale-override -c Release -o %TEMP%\scale-override
set SHAREX_DEBUG_SCALE_FACTOR=1.25
target\debug\sharex.exe -portable -multi ...
set DOTNET_STARTUP_HOOKS=%TEMP%\scale-override\ScaleOverride.dll
ShareX.exe -portable -multi ...
```

Both write the same three answers over the start of `GetDpiForWindow`, `GetDpiForMonitor` and
`AdjustWindowRectExForDpi`, in that process only (x86-64). The client area is then laid out, rounded and drawn as on a
real display at that scale; compare client areas (`PrintWindow` with `PW_CLIENTONLY`). The frame Windows draws round a
window stays at the real scale (16 x 39 at 100% where 125% would be 18 x 47 and 150% 22 x 56), and so do the system's
own windows (file dialogs, the tray menu) and the cursor. Screen capture sees the wrong scale: don't capture with it.

## Porting rules

- Take values from the XAML and C# of the reference (sizes, paddings, colors, geometry), not from screenshots, and
  cite the source in comments (`Border#MainToolbarBorder`, `SelectionResizeNode`).
- Keep the UI-free crates free of GPUI so they stay unit-testable.
- Update [FEATURES.md](FEATURES.md) with every feature: a feature is Done only after it is compared on screen.
