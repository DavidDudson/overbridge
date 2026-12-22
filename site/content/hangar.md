+++
title = "Hangar"
template = "page.html"
+++

Everything you need to get overbridge aboard. You need `git`, `gh` and `tmux` on your PATH. The panes draw their icons with [Nerd Font](https://www.nerdfonts.com) glyphs, so use a Nerd Font in your terminal. A Mono variant such as FiraCode Nerd Font Mono keeps each glyph one column wide.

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

The package installs `ob`, `obd` and `ob-hook` and an `overbridge` wrapper of `ob` in one folder, so each finds the others.

</div>
<div class="panel">

```sh
brew install DavidDudson/tap/overbridge
export OVERBRIDGE_SELF=overbridge   # in your shell profile
```

The formula installs the release archive whole and links `overbridge`, `ob`, `obd` and `ob-hook` into `bin`, so `share/overbridge` is found. Intel Macs have no archive: `brew install --HEAD DavidDudson/tap/overbridge` builds from source. If brew refuses an untrusted tap, run `brew trust DavidDudson/tap` and install again.

</div>
<div class="panel">

Each [release](https://github.com/DavidDudson/overbridge/releases) attaches `overbridge-vX.Y.Z-<target>.tar.gz` for `x86_64-linux`, `aarch64-linux` and `aarch64-darwin`, with a `.sha256` file each. Unpack it and keep its folder whole: `ob`, `obd` and `ob-hook` sit beside `share/overbridge`, which holds the plugins and the bundled mods every workspace Claude loads.

Put the folder on your PATH, or link `ob` as `overbridge` from a PATH folder, and set `OVERBRIDGE_SELF=overbridge` in your shell profile.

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

</div>
</div>

## Upgrading

Homebrew: `brew upgrade overbridge`. Otherwise unpack the new release's archive over the previous one, `share/overbridge` included, and restart running Claude sessions.

## Check the install

```sh
overbridge --version
```

The version matches the one shown in this site's header.

## Next

Open your [first workspace](@/docs/start/first-workspace.md), or read the [Manual](@/docs/_index.md).
