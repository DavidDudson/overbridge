{
  description = "overbridge — multi-repo workspaces with bound Claude sessions in tmux";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  inputs.crane.url = "github:ipetkov/crane";

  outputs =
    { self, nixpkgs, rust-overlay, crane }:
    let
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
            filter = path: type: craneLib.filterCargoSources path type || builtins.match ".*/(clippy|rustfmt|deny)\\.toml$" path != null || builtins.match ".*/proto(/.*)?$" path != null || builtins.match ".*/(config|overbridge)\\.schema\\.json$" path != null || builtins.match ".*/docs(/rust-style\\.md)?$" path != null || builtins.match ".*/crates/[^/]+/src/[^/]+\\.md$" path != null || builtins.match ".*/(crates/[^/]+|xtask)/tests/.*" path != null || builtins.match ".*/test(/fixtures(/config-corpus\\.json)?)?$" path != null;
            name = "source";
          };
          common = { inherit src; strictDeps = true; cargoExtraArgs = "--locked --workspace --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui"; pname = "overbridge-rust"; version = "0.0.0"; nativeCheckInputs = [ pkgs.git pkgs.jq pkgs.tmux ]; };
          cargoArtifacts = craneLib.buildDepsOnly common;
        in
        { inherit pkgs craneLib common cargoArtifacts; };
    in
    {
      packages = nixpkgs.lib.genAttrs systems (s:
        let
          pkgs = nixpkgs.legacyPackages.${s};
          r = rustFor s;
          # The GUI shell links the display, font and GPU libraries, so it builds apart from the workspace's other crates and
          # its own dependency build stays out of theirs. Linux only: the macOS build is a later change.
          guiNative = with pkgs; [ wayland libxkbcommon vulkan-loader fontconfig freetype libxcb libx11 ];
          guiCommon = r.common // {
            pname = "ob-gui";
            cargoExtraArgs = "--locked -p ob-gui";
            nativeBuildInputs = [ pkgs.pkg-config pkgs.cmake pkgs.clang pkgs.makeWrapper ];
            buildInputs = guiNative;
            LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
          };
          gui = r.craneLib.buildPackage (guiCommon // {
            cargoArtifacts = r.craneLib.buildDepsOnly guiCommon;
            doCheck = false;
            postInstall = ''
              wrapProgram $out/bin/ob-gui --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath guiNative}
            '';
            meta.mainProgram = "ob-gui";
          });
        in {
        # Release build of the whole Rust workspace.
        rust = r.craneLib.buildPackage (r.common // { inherit (r) cargoArtifacts; doCheck = false; });
        # `ob`, the CLI.
        ob = r.craneLib.buildPackage (r.common // {
          inherit (r) cargoArtifacts;
          pname = "ob";
          cargoExtraArgs = "-p ob";
          doCheck = false;
          meta.mainProgram = "ob";
        });
        # `ob-hook`: the hook and guard binary a scaffolded settings file runs directly. No wrapper: it runs `ob` (or OVERBRIDGE_SELF) for its own commands.
        ob-hook = r.craneLib.buildPackage (r.common // {
          inherit (r) cargoArtifacts;
          pname = "ob-hook";
          cargoExtraArgs = "-p ob-hook";
          doCheck = false;
          meta.mainProgram = "ob-hook";
        });
        # `obd`, the daemon.
        obd = r.craneLib.buildPackage (r.common // {
          inherit (r) cargoArtifacts;
          pname = "obd";
          cargoExtraArgs = "-p obd";
          doCheck = false;
          meta.mainProgram = "obd";
        });
        # The plugins, mods and schemas the binaries load from share/overbridge.
        share = pkgs.runCommandLocal "overbridge-share" { } ''
          mkdir -p $out/share/overbridge
          cp -r ${./.claude-plugin} $out/share/overbridge/.claude-plugin
          cp -r ${./plugin} $out/share/overbridge/plugin
          cp -r ${./plugin-review} $out/share/overbridge/plugin-review
          cp ${./config.schema.json} ${./overbridge.schema.json} $out/share/overbridge/
        '';
        # What `overbridge`, `ob`, `obd` and `ob-hook` install together, in one bin folder so each finds the others on PATH.
        default = pkgs.symlinkJoin {
          name = "overbridge-0.1.0";
          paths = [ self.packages.${s}.share self.packages.${s}.ob self.packages.${s}.obd self.packages.${s}.ob-hook ];
          postBuild = "ln -s ob $out/bin/overbridge";
          meta.mainProgram = "overbridge";
        };
      } // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux { inherit gui; });

      # `nix flake check` runs the Rust fmt, clippy and test checks on each system.
      checks = nixpkgs.lib.genAttrs systems (s:
        let r = rustFor s; in {
          rust-fmt = r.craneLib.cargoFmt { inherit (r.common) src pname version; };
          rust-clippy = r.craneLib.cargoClippy (r.common // { inherit (r) cargoArtifacts; cargoClippyExtraArgs = "--all-targets --all-features -- -D warnings"; });
          rust-test = r.craneLib.cargoTest (r.common // { inherit (r) cargoArtifacts; OB_FS_INTEROP = "skip"; OB_HOOK_INTEROP = "skip"; });
        });

      devShells = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ] (s:
        let
          pkgs = withRust s;
          guiNative = with pkgs; [ pkg-config cmake clang wayland libxkbcommon vulkan-loader fontconfig freetype libxcb libx11 ];
        in {
          default = pkgs.mkShell {
            packages = [ pkgs.just (pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml) pkgs.cargo-deny pkgs.cargo-machete pkgs.taplo ]
              ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux guiNative;
            # The GUI crate's native libraries are found at build time through pkg-config and loaded at run time from the library path.
            LD_LIBRARY_PATH = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux (pkgs.lib.makeLibraryPath guiNative);
            LIBCLANG_PATH = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux "${pkgs.libclang.lib}/lib";
          };
        });
    };
}
