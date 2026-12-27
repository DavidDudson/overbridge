+++
title = "Upgrading"
description = "What to do when a release breaks something: who is affected, the steps, how to check and how to go back."
sort_by = "weight"
template = "migrations.html"
page_template = "migration.html"
+++

One guide per breaking change or manual migration since 2.0, newest first. `overbridge upgrade` runs the automatic [migrations](@/docs/reference/manual.md#upgrade-and-migrate) itself.

A change marked **next major** is off on a stable release. A nightly build, or `OVERBRIDGE_NEXT=1` in the environment that starts overbridge, turns it on.
