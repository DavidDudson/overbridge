+++
title = "Component gallery"
template = "page.html"

[extra]
noindex = true
+++

Every component the theme ships, for review. Switch theme with the button in the header.

## Buttons and frame

<p><a class="btn" href="#">Install</a> <a class="btn ghost" href="#">Read the manual</a></p>

<div class="hud"><div class="in">A HUD frame with notched corners.</div></div>

## Readouts

<ul class="readouts">
<li><b>Guard</b><span>Blocks file access outside the workspace.</span></li>
<li><b>Watch</b><span>Wakes the agent when CI fails or a review lands.</span></li>
</ul>

## Install tabs

<div class="tabs">
<input type="radio" name="g" id="g1" checked><label for="g1">nix</label>
<input type="radio" name="g" id="g2"><label for="g2">cargo</label>
<input type="radio" name="g" id="g3"><label for="g3">binary</label>
<div class="panel">

```sh
nix run github:DavidDudson/overbridge
```

</div>
<div class="panel">

```sh
cargo install --git https://github.com/DavidDudson/overbridge ob
```

</div>
<div class="panel">

Download an archive from the releases page.

</div>
</div>

## Callouts

<div class="callout" role="note"><p>A note.</p></div>

<div class="callout warn" role="note"><p>A warning.</p></div>

## Table

| Token | Use |
|---|---|
| accent | links and focus |
| cyan | data |
