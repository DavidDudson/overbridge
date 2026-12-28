+++
title = "Hangar"
template = "page.html"
+++

To get overbridge aboard you need Claude Code, `git`, `gh` and `tmux` on your PATH, and a [Nerd Font](https://www.nerdfonts.com) in your terminal for the pane icons. A Mono variant such as FiraCode Nerd Font Mono keeps each glyph one column wide.

Linux (x86_64, aarch64) and macOS (Apple silicon) are supported.

<div class="tabs">
<input type="radio" name="i" id="i1" checked><label for="i1">Nix</label>
<input type="radio" name="i" id="i4"><label for="i4">Homebrew</label>
<input type="radio" name="i" id="i2"><label for="i2">Binary</label>
<input type="radio" name="i" id="i3"><label for="i3">Source</label>
<div class="panel">

```sh
nix profile install github:DavidDudson/overbridge
```

The package installs `ob`, `obd`, `ob-hook`, `ob-gui` and an `overbridge` wrapper of `ob` in one folder, so each finds the others.

</div>
<div class="panel">

```sh
brew install DavidDudson/tap/overbridge
export OVERBRIDGE_SELF=overbridge   # in your shell profile
```

The formula installs the release archive whole and links `overbridge`, `ob`, `obd`, `ob-hook` and `ob-gui` into `bin`, so `share/overbridge` is found. Intel Macs have no archive: `brew install --HEAD DavidDudson/tap/overbridge` builds from source. If brew refuses an untrusted tap, run `brew trust DavidDudson/tap` and install again.

</div>
<div class="panel">

Each [release](https://github.com/DavidDudson/overbridge/releases) attaches `overbridge-vX.Y.Z-<target>.tar.gz` for `x86_64-linux`, `aarch64-linux` and `aarch64-darwin`, with a `.sha256` file each. Unpack it and keep its folder whole: `ob`, `obd`, `ob-hook` and `ob-gui` sit beside `share/overbridge`, which holds the plugins and the bundled mods every workspace Claude loads. Link `ob` as `overbridge`, and `ob-gui`, from a folder on your PATH.

Link `ob` as `overbridge` from a folder on your PATH, and set `OVERBRIDGE_SELF=overbridge` in your shell profile.

Each archive carries a build provenance attestation:

```sh
gh attestation verify <archive> --repo DavidDudson/overbridge
```

</div>
<div class="panel">

```sh
git clone https://github.com/DavidDudson/overbridge
cd overbridge
cargo build --release --locked -p ob -p obd -p ob-hook
```

The binaries are in `target/release`. Keep the checkout, which holds the plugins, link `target/release/ob` as `overbridge` from a folder on your PATH, and set `OVERBRIDGE_SELF=overbridge` in your shell profile.

</div>
</div>

## Upgrading

Run `overbridge upgrade`, then restart running Claude sessions. It updates a release archive in place or runs `brew upgrade overbridge`, then applies any pending [migrations](https://github.com/DavidDudson/overbridge/blob/main/docs/manual.md#upgrade-and-migrate). On Nix, run `nix profile upgrade overbridge` (or update your flake input and rebuild). For a source build, pull and rebuild. After either, your next `overbridge` command applies pending migrations, and the flake's `homeManagerModules.default` applies them at activation.

## Check the install

```sh
overbridge --version
```

The version matches the one shown in this site's header. The workspace skills also need the `gh-stack` skill; `overbridge prereqs` checks for it.

## Next

Open your [first workspace](@/docs/start/first-workspace.md), or read the [Manual](@/docs/_index.md).
