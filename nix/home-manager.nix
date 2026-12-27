# `homeManagerModules.default`: installs overbridge and applies its pending migrations at activation.
self:
{ config, lib, pkgs, ... }:
let
  cfg = config.programs.overbridge;
in
{
  options.programs.overbridge = {
    enable = lib.mkEnableOption "overbridge";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "overbridge.packages.\${system}.default";
      description = "The overbridge package to install.";
    };

    root = lib.mkOption {
      type = lib.types.str;
      default = "${config.home.homeDirectory}/workspaces";
      defaultText = lib.literalExpression ''"''${config.home.homeDirectory}/workspaces"'';
      description = "The workspaces root that activation migrates, as `OVERBRIDGE_ROOT` names it.";
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];

    # A failed migration changes nothing, so it warns and leaves the rest of the activation to run.
    home.activation.overbridgeMigrate = lib.hm.dag.entryAfter [ "installPackages" ] ''
      if [ -d ${lib.escapeShellArg cfg.root} ]; then
        OVERBRIDGE_ROOT=${lib.escapeShellArg cfg.root} run ${lib.getExe cfg.package} migrate \
          || warnEcho "overbridge: pending migrations were not applied; run 'overbridge migrate'"
      fi
    '';
  };
}
