{
  description = "ShareX Rust port for Linux";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # CI builds with the latest stable Rust (dtolnay/rust-toolchain@stable); the pinned GPUI uses std APIs that are
    # newer than nixpkgs' rustc, so the toolchain comes from here instead.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = {
    self,
    nixpkgs,
    rust-overlay,
  }: let
    lib = nixpkgs.lib;
    systems = [
      "x86_64-linux"
      "aarch64-linux"
    ];
    forAllSystems = f:
      lib.genAttrs systems (
        system:
          f (
            import nixpkgs {
              inherit system;
              overlays = [rust-overlay.overlays.default];
            }
          )
      );

    cargoToml = lib.importTOML ./Cargo.toml;
    cargoLock = lib.importTOML ./Cargo.lock;

    # The `rev` a git dependency is locked to in Cargo.lock (`git+https://...?rev=<rev>#<commit>`).
    lockedCommit = name: let
      package = lib.findFirst (p: p.name == name) (throw "${name} is not in Cargo.lock") cargoLock.package;
    in
      lib.last (lib.splitString "#" package.source);

    # Libraries GPUI, wgpu and the capture backends load with dlopen at run time, plus the ones linked directly.
    linuxLibraries = pkgs:
      with pkgs; [
        fontconfig
        freetype
        libdrm
        libgbm
        libGL
        libxkbcommon
        pipewire
        vulkan-loader
        wayland
        libx11
        libxcb
        libxcursor
        libxext
        libxfixes
        libxi
        libxrandr
      ];

    # nixpkgs' default ffmpeg has no XCB grabbing; recording on X11 uses x11grab.
    ffmpegWithX11Grab = pkgs:
      pkgs.ffmpeg.override {
        withXcb = true;
        withXcbShape = true;
        withXcbShm = true;
        withXcbxfixes = true;
      };

    mkSharex = pkgs: let
      inherit (pkgs) stdenv;
      rustToolchain = pkgs.rust-bin.stable.latest.minimal;
      rustPlatform = pkgs.makeRustPlatform {
        cargo = rustToolchain;
        rustc = rustToolchain;
      };
      libraries = linuxLibraries pkgs;
      cargoTarget = stdenv.hostPlatform.rust.cargoShortTarget;

      # Keep in step with ONNXRUNTIME in crates/sharex-onnx/build.rs. Its build script normally downloads this
      # NuGet package into the user's cache; here the cache is seeded with the same hash-checked file.
      onnxRuntimeVersion = "1.24.4";
      onnxRuntime = pkgs.fetchurl {
        name = "microsoft.ml.onnxruntime.${onnxRuntimeVersion}.nupkg";
        url = "https://www.nuget.org/api/v2/package/Microsoft.ML.OnnxRuntime/${onnxRuntimeVersion}";
        hash = "sha256-S5eNUGW4XnAEtsb2DKSUvZePvmg2y/CgtS2Cthq5ljg=";
      };

      # The [patch.crates-io] git crates. The revisions come from Cargo.lock; the names carry them, so a new
      # revision with an old hash fails instead of reusing the old checkout.
      gpuiFastRev = lockedCommit "gpui-fast";
      gpuiFastSource = pkgs.fetchgit {
        name = "gpui-fast-${builtins.substring 0 12 gpuiFastRev}";
        url = "https://github.com/ShareX/gpui-fast";
        rev = gpuiFastRev;
        hash = "sha256-YfHgB5jwRVIm2BjM6q27zj0RhzMY4yRm4ZkBbnzpmHE=";
      };
      gpuiKitRev = lockedCommit "gpui-kit";
      gpuiKitSource = pkgs.fetchgit {
        name = "gpui-kit-${builtins.substring 0 12 gpuiKitRev}";
        url = "https://github.com/ShareX/gpui-kit";
        rev = gpuiKitRev;
        hash = "sha256-nTLzx9BizOVBOc83+woX4JmX0HuO3hvpDegz/1OYJQ0=";
      };
    in
      rustPlatform.buildRustPackage {
        pname = "sharex";
        version = cargoToml.workspace.package.version;

        # Only what the build reads, so editing docs or this flake does not rebuild ShareX.
        src = lib.fileset.toSource {
          root = ./.;
          fileset = lib.fileset.unions [
            ./Cargo.toml
            ./Cargo.lock
            ./crates
            ./benchmarking
            ./assets
            ./LICENSE.txt
            ./packaging/licenses
            ./scripts/third-party-notices.py
          ];
        };

        cargoHash = "sha256-uiyKJpWxGNl9j4f3HSPATXvfe8aDmVXHax5fAt+3rUc=";
        cargoBuildFlags = [
          "-p"
          "sharex"
          "-p"
          "sharex-trigger"
          "-p"
          "sharex-native-messaging-host"
        ];

        nativeBuildInputs = with pkgs; [
          autoPatchelfHook
          mold
          pkg-config
          python3
          rustPlatform.bindgenHook
        ];
        buildInputs =
          libraries
          ++ [
            # cargoSetupHook sets LIBSQLITE3_SYS_USE_PKG_CONFIG, so rusqlite links this instead of its bundled copy.
            pkgs.sqlite
            # libstdc++ for Microsoft's ONNX Runtime.
            stdenv.cc.cc.lib
          ];
        # Added to the executables' RUNPATH by autoPatchelfHook, so dlopen finds them without a wrapper script.
        # A wrapper would make /proc/<pid>/exe differ from the desktop file's Exec, and KWin would then refuse
        # ScreenShot2 (X-KDE-DBUS-Restricted-Interfaces).
        runtimeDependencies = map lib.getLib libraries;

        # mold, as in CI. The cargo hooks choose the C compiler that drives the link themselves.
        env.RUSTFLAGS = "-C link-arg=-fuse-ld=mold";

        # The tests read fixtures from the untracked legacy/ tree and some need a display.
        doCheck = false;

        # The patched git crates keep paths into their repository (`../../crates/gpui/build.rs`,
        # `../assets/assets`, `../../themes`, ...). Vendoring extracts each crate on its own, so restore the
        # layout those paths expect in the writable vendor copy made by cargoSetupHook.
        postPatch = ''
          gpuiKitDir=$(dirname "$cargoDepsCopy"/source-git-*/gpui-kit-assets-*)
          [ -d "$gpuiKitDir" ] && [ -d "$cargoDepsCopy"/source-git-*/gpui-fast-linux-* ] || {
            echo "unexpected vendor layout under $cargoDepsCopy" >&2
            exit 1
          }
          cp -r ${gpuiFastSource}/crates "$cargoDepsCopy/"
          mkdir -p "$gpuiKitDir/assets" "$gpuiKitDir/base/src/dock"
          cp -r ${gpuiKitSource}/crates/assets/assets "$gpuiKitDir/assets/"
          cp ${gpuiKitSource}/crates/base/src/dock/mod.rs "$gpuiKitDir/base/src/dock/"
          cp -r ${gpuiKitSource}/themes "$cargoDepsCopy/themes"
          cp ${gpuiKitSource}/README.md "$cargoDepsCopy/README.md"
          chmod -R u+w "$cargoDepsCopy/crates" "$cargoDepsCopy/themes" "$gpuiKitDir/assets" "$gpuiKitDir/base"
        '';

        preBuild = ''
          export SHAREX_ONNXRUNTIME_CACHE="$NIX_BUILD_TOP/onnxruntime-cache"
          onnxDir="$SHAREX_ONNXRUNTIME_CACHE/sharex-build/onnxruntime/microsoft.ml.onnxruntime.${onnxRuntimeVersion}"
          mkdir -p "$onnxDir"
          cp ${onnxRuntime} "$onnxDir/microsoft.ml.onnxruntime.${onnxRuntimeVersion}.nupkg"
        '';

        # The layout of packaging/linux/install-linux.sh: everything in lib/sharex/app, where the executables find
        # ONNX Runtime, the OCR models and ffmpeg next to themselves.
        installPhase = ''
          runHook preInstall

          build="target/${cargoTarget}/$cargoBuildType"
          app="$out/lib/sharex/app"
          mkdir -p "$app" "$out/bin"

          for exe in sharex sharex-trigger sharex-native-messaging-host; do
            install -Dm755 "$build/$exe" "$app/$exe"
          done
          for library in libonnxruntime.so libonnxruntime_providers_shared.so; do
            [ -f "$build/$library" ] || { echo "missing $library (see sharex-onnx's build warnings)" >&2; exit 1; }
            install -Dm755 "$build/$library" "$app/$library"
          done
          cp -r "$build/Models" "$build/Licenses" "$app/"
          python3 scripts/third-party-notices.py --output "$app/Licenses/ThirdPartyNotices.txt"
          # Recording: the app looks for ffmpeg next to itself before PATH.
          ln -s ${lib.getExe (ffmpegWithX11Grab pkgs)} "$app/ffmpeg"

          ln -s "$app/sharex" "$out/bin/sharex"
          ln -s "$app/sharex-trigger" "$out/bin/sharex-trigger"

          install -Dm644 assets/icon.png "$out/share/icons/hicolor/256x256/apps/sharex.png"
          install -Dm644 LICENSE.txt "$out/share/licenses/sharex/LICENSE.txt"

          # Browser extension hosts. NixOS picks these up through programs.firefox.nativeMessagingHosts.packages
          # and, for Chromium-based browsers, environment.etc.
          manifest() {
            mkdir -p "$(dirname "$2")"
            sed -e '1s/^\xEF\xBB\xBF//' -e "s|\"path\": \".*\"|\"path\": \"$app/sharex-native-messaging-host\"|" \
              "crates/sharex-native-messaging-host/assets/host-manifest-$1.json" > "$2"
          }
          manifest firefox "$out/lib/mozilla/native-messaging-hosts/ShareX.json"
          for folder in etc/opt/chrome etc/chromium etc/opt/edge; do
            manifest chrome "$out/$folder/native-messaging-hosts/com.getsharex.sharex.json"
          done

          # Exec is the absolute path: KWin matches it against the running executable before it allows ScreenShot2.
          mkdir -p "$out/share/applications"
          cat > "$out/share/applications/sharex.desktop" <<EOF
          [Desktop Entry]
          Type=Application
          Name=ShareX
          GenericName=Screenshot and upload tool
          Comment=Capture, annotate and share screenshots
          Exec=$out/bin/sharex %F
          Icon=sharex
          Terminal=false
          StartupWMClass=ShareX
          Categories=Graphics;Utility;
          Actions=Region;FullScreen;Window;
          X-KDE-DBUS-Restricted-Interfaces=org.kde.KWin.ScreenShot2

          [Desktop Action Region]
          Name=Capture region
          Exec=$out/bin/sharex -RectangleRegion

          [Desktop Action FullScreen]
          Name=Capture full screen
          Exec=$out/bin/sharex -PrintScreen

          [Desktop Action Window]
          Name=Capture active window
          Exec=$out/bin/sharex -ActiveWindow
          EOF

          runHook postInstall
        '';

        meta = {
          description = "Screen capture, file sharing and productivity tool";
          homepage = "https://getsharex.com";
          license = lib.licenses.gpl3Plus;
          mainProgram = "sharex";
          platforms = systems;
        };
      };
  in {
    packages = forAllSystems (pkgs: rec {
      sharex = mkSharex pkgs;
      default = sharex;
    });

    devShells = forAllSystems (pkgs: {
      default = pkgs.mkShell {
        inputsFrom = [self.packages.${pkgs.stdenv.hostPlatform.system}.sharex];
        packages = with pkgs; [
          (rust-bin.stable.latest.default.override {
            extensions = [
              "rust-src"
              "rust-analyzer"
            ];
          })
          clang
          (ffmpegWithX11Grab pkgs)
        ];
        # `cargo run` loads these with dlopen; the downloaded ONNX Runtime needs libstdc++.
        LD_LIBRARY_PATH = lib.makeLibraryPath (linuxLibraries pkgs ++ [pkgs.stdenv.cc.cc.lib]);
        CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER = "clang";
        CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER = "clang";
        RUSTFLAGS = "-C link-arg=-fuse-ld=mold";
      };
    });
  };
}
