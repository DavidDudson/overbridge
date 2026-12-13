{
  description = "overbridge — multi-repo workspaces with bound Claude sessions in tmux";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs =
    { self, nixpkgs, rust-overlay }:
    let
      forAllSystems = f: nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ] (s: f nixpkgs.legacyPackages.${s});
      # The dev shell reads rust-toolchain.toml, so the pin has one source of truth.
      withRust = s: import nixpkgs { system = s; overlays = [ rust-overlay.overlays.default ]; };
    in
    {
      packages = forAllSystems (pkgs: {
        default = pkgs.stdenvNoCC.mkDerivation {
          pname = "overbridge";
          version = "0.1.0";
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
            ln -s overbridge $out/bin/ws
          '';
          meta.mainProgram = "overbridge";
        };
      });

      devShells = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ] (s:
        let pkgs = withRust s; in {
          default = pkgs.mkShell {
            packages = [ pkgs.bun pkgs.just (pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml) pkgs.cargo-deny ];
          };
        });
    };
}
