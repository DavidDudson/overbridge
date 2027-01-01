{
  description = "overbridge — multi-repo workspaces with bound Claude sessions";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  inputs.crane.url = "github:ipetkov/crane";

  outputs =
    { self, nixpkgs, rust-overlay, crane }:
    let
      # The one version of every package here is the workspace's, so a release bump in Cargo.toml reaches every name and binary.
      version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;
      # The dev shell reads rust-toolchain.toml, so the pin has one source of truth.
      withRust = s: import nixpkgs { system = s; overlays = [ rust-overlay.overlays.default ]; };
      systems = [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ];
      # crane builds the Cargo workspace with the toolchain pinned in rust-toolchain.toml.
      rustFor = s:
        let
          pkgs = withRust s;
          craneLib = (crane.mkLib pkgs).overrideToolchain (p: p.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml);
          src = pkgs.lib.cleanSourceWith {
            src = ./.;
            filter = path: type: craneLib.filterCargoSources path type || builtins.match ".*/(clippy|rustfmt|deny)\\.toml$" path != null || builtins.match ".*/proto(/.*)?$" path != null || builtins.match ".*/changelog(/.*)?$" path != null || builtins.match ".*/(config|overbridge)\\.schema\\.json$" path != null || builtins.match ".*/(README\\.md|docs(/(rust-style|manual)\\.md)?)$" path != null || builtins.match ".*/crates/[^/]+/src/([^/]+\\.md|.*\\.html|.*\\.mjs)$" path != null || builtins.match ".*/(crates/[^/]+|xtask)/tests/.*" path != null || builtins.match ".*/test(/fixtures(/config-corpus\\.json)?)?$" path != null || builtins.match ".*/\\.github(/scripts(/.*)?)?$" path != null || builtins.match ".*/plugin(-review)?(/.*)?$" path != null || builtins.match ".*/crates/ob-gui/assets(/.*)?$" path != null || builtins.match ".*/(\\.github/workflows(/pages\\.yml)?|site(/scripts(/(gen-reference|changelog-pages)\\.sh)?)?)$" path != null;
            name = "source";
          };
          # CI sets the variable on pull requests to build the packages without the release optimiser. Only `--impure` reads it.
          fast = pkgs.lib.optionalAttrs (builtins.getEnv "OVERBRIDGE_NIX_FAST" == "1") { CARGO_PROFILE_RELEASE_LTO = "off"; CARGO_PROFILE_RELEASE_CODEGEN_UNITS = "16"; };
          common = fast // { inherit src; strictDeps = true; cargoExtraArgs = "--locked --workspace --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui --exclude ob-gui-screensaver-gpui --exclude ob-gui-drive --exclude ob-provider-languages-highlight --exclude ob-provider-typescript-highlight"; pname = "overbridge-rust"; inherit version; nativeCheckInputs = [ pkgs.git pkgs.jq ]; };
          # crane swaps every source for an empty stub and strips `[lints]`, so Cargo reports each dependency as unused there.
          # The builds that follow run the lint on the real sources.
          buildDeps = args: craneLib.buildDepsOnly (args // { CARGO_BUILD_WARNINGS = "allow"; });
          # Packages build release dependencies; the test and clippy checks build the `ci` profile, as their `just` recipes do.
          cargoArtifacts = buildDeps (common // { doCheck = false; });
          # Tests read checked-in files all over the tree.
          checkCommon = common // {
            src = pkgs.lib.cleanSource ./.;
            CARGO_PROFILE = "ci";
          };
          checkArtifacts = buildDeps checkCommon;
          # `ob`, `obd` and `ob-hook` compile in one Cargo call, the release archives' package set, so they share every crate.
          binsCommon = common // { pname = "overbridge-bins"; cargoExtraArgs = "--locked -p ob -p obd -p ob-hook"; doCheck = false; };
          # The dependency build takes the same packages, so Cargo resolves the same features and reuses it. No `cargo check` pass:
          # a release build reads none of its output.
          sourceBins = craneLib.buildPackage (binsCommon // { cargoArtifacts = buildDeps (binsCommon // { cargoCheckCommand = "true"; }); });
          # A release tag carries the URL and hash of each Linux archive the release built. `main` has no such file.
          prebuilt = if builtins.pathExists ./nix/prebuilt.json then builtins.fromJSON (builtins.readFile ./nix/prebuilt.json) else null;
          asset = if prebuilt != null && prebuilt.version == version then prebuilt.assets.${s} or null else null;
          releaseBins = pkgs.stdenv.mkDerivation {
            pname = "overbridge-prebuilt";
            inherit version;
            src = pkgs.fetchurl asset;
            nativeBuildInputs = [ pkgs.autoPatchelfHook ];
            buildInputs = [ pkgs.stdenv.cc.cc.lib ];
            dontStrip = true;
            installPhase = "install -Dm755 -t $out/bin ob obd ob-hook";
          };
          bins = if asset == null then sourceBins else releaseBins;
          bin = name: script: pkgs.runCommand "${name}-${version}" { pname = name; inherit version; meta.mainProgram = name; } ''
            install -Dm755 ${bins}/bin/${name} $out/bin/${name}
            ${script}
          '';
        in
        { inherit pkgs craneLib buildDeps common cargoArtifacts checkCommon checkArtifacts asset bin; };
    in
    {
      packages = nixpkgs.lib.genAttrs systems (s:
        let
          pkgs = nixpkgs.legacyPackages.${s};
          r = rustFor s;
          # The GUI shell links the display, font and GPU libraries, so it builds apart from the workspace's other crates and
          # its own dependency build stays out of theirs.
          inherit (pkgs.stdenv.hostPlatform) isLinux;
          guiNative = pkgs.lib.optionals isLinux (with pkgs; [ wayland libxkbcommon vulkan-loader fontconfig freetype libxcb libx11 ]);
          guiCommon = r.common // {
            pname = "ob-gui";
            # macOS compiles the Metal shaders when the window starts: the sandbox has no `metal` compiler.
            cargoExtraArgs = "--locked -p ob-gui" + pkgs.lib.optionalString (!isLinux) " --features gpui_platform/runtime_shaders";
            nativeBuildInputs = [ pkgs.pkg-config pkgs.cmake pkgs.clang pkgs.makeWrapper ];
            buildInputs = guiNative;
            LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
          } // pkgs.lib.optionalAttrs (!isLinux) {
            # gpui_platform_apple's build script looks for `../gpui`; vendored crates are symlinks named with their version, and its
            # `cargo metadata` fallback needs optional crates the lock does not vendor.
            cargoVendorDir = r.craneLib.vendorCargoDeps {
              inherit (r.common) src;
              overrideVendorCargoPackage = p: drv:
                if p.name != "gpui_platform_apple" then drv
                else drv.overrideAttrs (_: {
                  postPatch = ''
                    substituteInPlace build.rs --replace-fail 'manifest_dir.join("../gpui")' 'manifest_dir.parent().unwrap().join("gpui-${p.version}")'
                  '';
                });
            };
          };
          linkShare = ''
            mkdir -p $out/share
            ln -s ${self.packages.${s}.share}/share/overbridge $out/share/overbridge
          '';
          # What both builds of the window add around its binary.
          guiInstall = pkgs.lib.optionalString isLinux ''
              install -Dm644 ${./crates/ob-gui/assets/overbridge.desktop} $out/share/applications/overbridge.desktop
              desktop-file-validate $out/share/applications/overbridge.desktop
              # size:drawing. The -symbolic name lets GTK recolour it; the plain name is what docks look up by app id.
              for entry in 96:full 64:full 48:full 32:small 24:small 16:16; do
                dir=$out/share/icons/hicolor/''${entry%:*}x''${entry%:*}/apps
                install -Dm644 ${./crates/ob-gui/assets/icons}/''${entry#*:}.svg $dir/overbridge-symbolic.svg
                ln -s overbridge-symbolic.svg $dir/overbridge.svg
              done
            '' + ''
              # /run/opengl-driver/lib holds the host GPU driver (NVIDIA's libGLX_nvidia, the Vulkan ICD's library) on NixOS; a store binary finds it only from here.
              # obd sends the window rkyv only when this build stamp matches its own; without it every diff read is JSON.
              wrapProgram $out/bin/ob-gui ${pkgs.lib.optionalString (self ? rev) "--set OB_GUI_BUILD_VERSION v${version} --set OB_GUI_BUILD_TIME ${toString self.lastModified}"} ${pkgs.lib.optionalString isLinux "--prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath guiNative} --suffix LD_LIBRARY_PATH : /run/opengl-driver/lib --suffix XDG_DATA_DIRS : /run/opengl-driver/share"}
            '';
          sourceGui = r.craneLib.buildPackage (guiCommon // {
            # As for `sourceBins`: a release build reads no `cargo check` or test-build output.
            cargoArtifacts = r.buildDeps (guiCommon // { cargoCheckCommand = "true"; doCheck = false; });
            doCheck = false;
            nativeBuildInputs = guiCommon.nativeBuildInputs ++ pkgs.lib.optional isLinux pkgs.desktop-file-utils;
            postInstall = guiInstall;
            meta.mainProgram = "ob-gui";
          });
          # Only the libraries the binary links: the ones it loads at run time come from the wrapper's LD_LIBRARY_PATH.
          releaseGui = pkgs.stdenv.mkDerivation {
            pname = "ob-gui";
            inherit (r.common) version;
            src = pkgs.fetchurl r.asset;
            nativeBuildInputs = [ pkgs.autoPatchelfHook pkgs.makeWrapper pkgs.desktop-file-utils ];
            buildInputs = [ pkgs.stdenv.cc.cc.lib pkgs.libxcb pkgs.libxkbcommon ];
            dontStrip = true;
            installPhase = ''
              install -Dm755 -t $out/bin ob-gui
            '' + guiInstall;
            meta.mainProgram = "ob-gui";
          };
          gui = if r.asset == null then sourceGui else releaseGui;
          install = extra: pkgs.symlinkJoin {
            name = "overbridge-${version}";
            paths = [ self.packages.${s}.overbridge self.packages.${s}.ob self.packages.${s}.obd self.packages.${s}.ob-hook self.packages.${s}.share ] ++ extra;
            # symlinkJoin links every file of share, and Claude's plugin cache copy drops symlinks, leaving each skill unknown: ship real files.
            postBuild = ''
              rm -rf $out/share/overbridge
              mkdir -p $out/share
              cp -r ${self.packages.${s}.share}/share/overbridge $out/share/overbridge
              chmod -R u+w $out/share/overbridge
            '';
            meta.mainProgram = "overbridge";
          };
        in {
        # Release build of the whole Rust workspace.
        rust = r.craneLib.buildPackage (r.common // { inherit (r) cargoArtifacts; doCheck = false; });
        # beside the binary, so `ob` and `obd` find their own package ahead of an OVERBRIDGE_PACKAGE left over from an older install
        ob = r.bin "ob" linkShare;
        # `ob-hook`: the hook and guard binary a scaffolded settings file runs directly. No wrapper: it runs `ob` (or OVERBRIDGE_SELF) for its own commands.
        ob-hook = r.bin "ob-hook" "";
        # `obd`, the daemon that fronts the server.
        obd = r.bin "obd" linkShare;
        # The plugins, schemas and mods the binaries load from share/overbridge.
        share = pkgs.stdenvNoCC.mkDerivation {
          pname = "overbridge-share"; inherit version;
          src = ./.;
          dontBuild = true;
          installPhase = ''
            mkdir -p $out/share/overbridge
            cp -r .claude-plugin plugin plugin-review mods config.schema.json overbridge.schema.json $out/share/overbridge/
          '';
        };
        # `overbridge`: `ob` under the name the generated hooks and layouts call.
        # OVERBRIDGE_SELF=overbridge keeps them pointing at the PATH binary,
        # not a store path that goes stale after the next rebuild.
        overbridge = pkgs.runCommand "overbridge-bin" { nativeBuildInputs = [ pkgs.makeWrapper ]; meta.mainProgram = "overbridge"; } ''
          makeWrapper ${self.packages.${s}.ob}/bin/ob $out/bin/overbridge \
            --set-default OVERBRIDGE_SELF overbridge \
            --set OVERBRIDGE_VERSION v${version} \
            --set OVERBRIDGE_BUILD_TIME ${toString (self.lastModified or 0)} \
            --suffix PATH : ${pkgs.lib.makeBinPath ([ pkgs.git pkgs.gh ] ++ pkgs.lib.optional pkgs.stdenv.hostPlatform.isLinux pkgs.bubblewrap)}
        '';
        inherit gui;
        # What `overbridge`, `ob`, `obd`, `ob-hook` and `ob-gui` install together, so each finds the others on `PATH`.
        default = install [ gui ];
        # `default` without the window, so a pull request runs the join where the CLI is built.
        default-cli = install [ ];
      });

      homeManagerModules.default = import ./nix/home-manager.nix self;

      # `nix run .#gui-dev [scenario]`: the packaged window against the stub daemon, so it touches no server, repo or agent.
      apps = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (s: {
        gui-dev = {
          type = "app";
          program = "${(withRust s).writeShellScript "gui-dev" ''
            export OB_GUI_STUB="''${1:-full}"
            exec ${self.packages.${s}.gui}/bin/ob-gui
          ''}";
        };
      });

      # `nix flake check` runs the Rust fmt, clippy and test checks on each system.
      checks = nixpkgs.lib.genAttrs systems (s:
        let r = rustFor s; in {
          rust-fmt = r.craneLib.cargoFmt { inherit (r.common) src pname version; };
          rust-clippy = r.craneLib.cargoClippy (r.checkCommon // { cargoArtifacts = r.checkArtifacts; cargoClippyExtraArgs = "--all-targets --all-features -- -D warnings"; });
          rust-test = r.craneLib.cargoNextest (r.checkCommon // {
            cargoArtifacts = r.checkArtifacts;
            # The tests also run `curl`, `just` and `ps`.
            nativeCheckInputs = r.checkCommon.nativeCheckInputs ++ [ r.pkgs.curl r.pkgs.just r.pkgs.procps ];
            preCheck = ''
              export LANG=C.UTF-8
              # The sandbox's HOME does not exist, and a launch writes `~/.claude.json`.
              export HOME="$TMPDIR/home"
              mkdir -p "$HOME"
              # The test stubs' shebangs name `/usr/bin/env`, which the sandbox lacks.
              grep -rlF '#!/usr/bin/env bash' crates | xargs sed -i 's|#!/usr/bin/env bash|#!${r.pkgs.bash}/bin/bash|g'
            '';
          });
        });

      devShells = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ] (s:
        let
          pkgs = withRust s;
          guiNative = with pkgs; [ pkg-config cmake clang wayland libxkbcommon vulkan-loader fontconfig freetype libxcb libx11 ];
        in {
          # The docs site only: Zola and just, so its CI job skips the GUI libraries.
          docs = pkgs.mkShell { packages = [ pkgs.just pkgs.zola pkgs.gawk pkgs.jq pkgs.curl ]; };
          default = pkgs.mkShell {
            packages = [ pkgs.nodejs pkgs.just pkgs.zola pkgs.gawk (pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml) pkgs.cargo-deny pkgs.cargo-machete pkgs.cargo-nextest pkgs.taplo pkgs.cargo-watch ]
              ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (guiNative ++ [ pkgs.cage pkgs.grim pkgs.wlr-randr pkgs.wtype pkgs.wf-recorder pkgs.foot pkgs.ffmpeg-headless ]);
            # The GUI crate's native libraries are found at build time through pkg-config and loaded at run time from the library path.
            LD_LIBRARY_PATH = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux (pkgs.lib.makeLibraryPath guiNative);
            # The CPU Vulkan driver `just gui-shot` renders with, so a screenshot does not depend on the GPU.
            OB_GUI_ICD = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.${pkgs.stdenv.hostPlatform.parsed.cpu.name}.json";
            LIBCLANG_PATH = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux "${pkgs.libclang.lib}/lib";
          };
        });
    };
}
