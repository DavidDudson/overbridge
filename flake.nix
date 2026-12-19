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
        # `ob`, wired to this flake's TypeScript CLI through OVERBRIDGE_TS.
        ob = r.craneLib.buildPackage (r.common // {
          inherit (r) cargoArtifacts;
          pname = "ob";
          cargoExtraArgs = "-p ob";
          doCheck = false;
          nativeBuildInputs = [ pkgs.makeWrapper ];
          postInstall = ''
            wrapProgram $out/bin/ob --set-default OVERBRIDGE_TS ${self.packages.${s}.ts}/bin/overbridge
          '';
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
        # `obd`, the daemon the TypeScript server runs behind it.
        obd = r.craneLib.buildPackage (r.common // {
          inherit (r) cargoArtifacts;
          pname = "obd";
          cargoExtraArgs = "-p obd";
          doCheck = false;
          meta.mainProgram = "obd";
        });
        # What `overbridge`, `ob`, `obd` and `ob-hook` install together: the TypeScript CLI plus the Rust binaries it hands work to
        # (`overbridge mcp` runs `ob mcp`, the server fronts itself with `obd`). They share one bin folder, so each finds the others on PATH.
        default = pkgs.symlinkJoin {
          name = "overbridge-0.1.0";
          paths = [ self.packages.${s}.ts self.packages.${s}.ob self.packages.${s}.obd self.packages.${s}.ob-hook ];
          meta.mainProgram = "overbridge";
        };
        # The TypeScript CLI on its own; `ob` is wired to it, so it cannot depend on `ob`.
        ts = pkgs.stdenvNoCC.mkDerivation {
          pname = "overbridge-ts";          version = "0.1.0";
          src = ./.;
          nativeBuildInputs = [ pkgs.makeWrapper ];
          dontBuild = true;
          installPhase = ''
            mkdir -p $out/share/overbridge $out/bin
            # the plugins load from here: see pluginSettings in src/plugins.ts
            cp -r src .claude-plugin plugin plugin-review mods config.schema.json overbridge.schema.json $out/share/overbridge/
            # OVERBRIDGE_SELF=overbridge keeps generated hooks/layouts pointing at the PATH binary,
            # not a store path that goes stale after the next rebuild.
            makeWrapper ${pkgs.bun}/bin/bun $out/bin/overbridge \
              --add-flags $out/share/overbridge/src/cli.ts \
              --set-default OVERBRIDGE_SELF overbridge \
              --set OVERBRIDGE_VERSION ${self.shortRev or self.dirtyShortRev or "dev"} \
              --set OVERBRIDGE_BUILD_TIME ${toString (self.lastModified or 0)} \
              --suffix PATH : ${pkgs.lib.makeBinPath [ pkgs.git pkgs.gh pkgs.tmux pkgs.difftastic ]}
          '';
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
            packages = [ pkgs.bun pkgs.just (pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml) pkgs.cargo-deny pkgs.cargo-machete pkgs.taplo ]
              ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux guiNative;
            # The GUI crate's native libraries are found at build time through pkg-config and loaded at run time from the library path.
            LD_LIBRARY_PATH = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux (pkgs.lib.makeLibraryPath guiNative);
            LIBCLANG_PATH = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux "${pkgs.libclang.lib}/lib";
          };
        });
    };
}
