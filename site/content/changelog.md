+++
title = "Changelog"
template = "page.html"
+++

## v2026.12.52

*2026-12-27*

### Breaking changes

Gated changes stay off outside nightlies and OVERBRIDGE_NEXT=1.

- fix!: config keys, help text and up/upgrade do what they say (#3096)
## What's Changed
* feat(check): record why a check failed by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3079
* feat(armada): set a focus item that the armada finishes first by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3092
* feat(history): group check time and spend by work type by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3091
* feat(check): record the tree a check ran on by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3087
* feat(tracker): assign claimed GitHub issues by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3100
* fix!: config keys, help text and up/upgrade do what they say by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3096
* fix(perf): show only footer keys that work by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3097
* feat(checks): split check trends by kind and workspace by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3084
* feat(gui): stack CPU and queue graphs by kind or workspace by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3085
* feat(history): add check outcomes to the stats export by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3081
* feat(check): record tool, targets and counts by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3093
* feat(gui): draw the CI mark on the CI step by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3101


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.51...v2026.12.52

## v2026.12.51

*2026-12-27*

### Breaking changes

Gated changes stay off outside nightlies and OVERBRIDGE_NEXT=1.

- feat(history)!: scope the MCP history default to one workspace (#3073)
## What's Changed
* docs: audit user docs against current behaviour by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3072
* fix(armada): count a stack merge as landed by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3006
* feat(history)!: scope the MCP history default to one workspace by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3073
* fix(gui): replace an older obd when the window opens by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3074
* feat(gui): check icons on the checks step by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3078


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.50...v2026.12.51

## v2026.12.50

*2026-12-27*

### What's Changed
* feat(gui): hide blocked work by default by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2996
* feat(gui): group the Work list by repo by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2999
* chore(gui): cover terminals and more in gui-bench by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3007
* fix(gui): keep full-diff keys and typed replies by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2970
* feat(gui): act on diffs and proposals by mouse by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2975


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.49...v2026.12.50

## v2026.12.49

*2026-12-27*

### What's Changed
* fix(check): don't queue light checks behind a capped heavy one by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2995
* feat(gui): check icons in the main CI hover by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2998
* fix(gui): drop Holders from the version hover by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3001
* perf(history): read history views from obd without lock contention by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3002
* feat(gui): wrap sidebar card titles and box the ticket by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/3003
* fix(gui): drop "main" from the status bar by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2997


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.48...v2026.12.49

## v2026.12.48

*2026-12-27*

### What's Changed
* feat(perf): drop tasks and ACs from Perf views by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2982
* feat(gui): open a sorted table from every Perf card by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2983
* perf(view): reuse the sidebar's state.json parse by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2993
* fix(gui): label the weekly limit meter 7d by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2994


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.47...v2026.12.48

## v2026.12.47

*2026-12-27*

### What's Changed
* feat(gui): list only running apps, with a started-at column by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2991
* feat(gui): colour and flash the needed bell by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2986
* fix(gui): leave stuck workspaces out of the bell by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2985


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.46...v2026.12.47

## v2026.12.46

*2026-12-27*

### What's Changed
* fix(obd): apply diff settings to the Reviews diff by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2988
* feat(gui): one icon and colour for CPU and memory by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2989
* perf(analytics): drop the record_ts index by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2978
* feat(gui): drop tool calls from the hover card by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2990
* perf(obd): read only appended history in @checks views by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2981
* perf(obd): parse each diff side once, in parallel by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2979
* fix(gui): highlight whole files off the UI thread by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2974
* perf(gui): place diff comments once, not every frame by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2973
* fix(gui): land on the edited line when following an edit by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2972
* feat(gui): list in-progress tickets first on Work by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2992


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.45...v2026.12.46

## v2026.12.45

*2026-12-27*

### What's Changed
* feat: cleanup mark for a repo-less workspace by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2971
* feat(gui): jump to what needs you with Alt+Space by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2980
* fix: turn main CI green (format, GUI pins) by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2977


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.44...v2026.12.45

## v2026.12.44

*2026-12-27*

### What's Changed
* fix(gui): read the diff off-thread when opening by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2965
* fix(gui): read a dropped armada blocker as gone by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2966
* fix(gui): show only reviews in the Reviews sidebar by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2967
* fix(gui): read old stats and name an older server by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2968
* fix(gui): centre the collapsed sidebar's counts by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2969


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.43...v2026.12.44

## v2026.12.43

*2026-12-27*

### What's Changed
* fix(gui): underline only on the selected top tab by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2964


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.42...v2026.12.43

## v2026.12.42

*2026-12-27*

### What's Changed
* fix(gui): make hunk actions index-aware by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2955


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.41...v2026.12.42

## v2026.12.41

*2026-12-27*

### What's Changed
* fix(gui): handle drawers that cover the pane by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2958
* fix(gui): refuse to open a black window by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2961


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.40...v2026.12.41

## v2026.12.40

*2026-12-27*

### What's Changed
* fix(gui): keep the place on a panel re-read by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2946
* perf(obd): halve the memory the Perf rebuild keeps by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2950
* fix(ci): repair rust doc and static on main by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2952
* fix: turn rust / doc and static green by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2953
* fix: repair format and doc checks on main by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2956
* fix(gui): show the collapsed sidebar on every screen by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2948
* fix(gui): wrap long diff lines and scroll the review by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2951
* fix(gui): read and patch the diff off-thread by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2957
* fix(gui): show the split wherever both sides fit by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2959


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.39...v2026.12.40

## v2026.12.39

*2026-12-27*

### What's Changed
* feat(hook): log agent-scheduled cron jobs and wake-ups by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2944
* feat(gui): hide or maximize either split side by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2931
* feat(review): draft your own review comments by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2934
* feat(gui): write and send your review comments by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2935
* feat(gui): resize and keep the right drawer by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2940
* feat(gui): add left and bottom drawers by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2941
* perf(hook): bound the Stop snapshot to 5 s by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2945
* fix(perf): fit 7d and all in the GUI reply limit by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2949
* fix(gui): list untracked files in the diff by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2947


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.38...v2026.12.39

## v2026.12.38

*2026-12-27*

### What's Changed
* fix(gui): repair diff patching, notes, scrolling and reload by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2920
* feat(check): opt-in sccache for cargo checks by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2921
* perf(check): start a queued check sooner by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2923
* perf(obd): cache @checks rows per workspace by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2933
* fix(obd): keep a stopped agent down by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2932
* feat(gui): a content picker per split side by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2924
* feat(obd): log automated actions to the automation log by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2925
* perf(gui): compile highlight queries once by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2943
* perf(obd): open and re-read large diffs faster by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2937


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.37...v2026.12.38

## v2026.12.37

*2026-12-27*

### What's Changed
* fix: repair main CI goldens, fmt and doc links by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2922


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.36...v2026.12.37

## v2026.12.36

*2026-12-27*

### What's Changed
* feat(obd): order CPU priority in tiers by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2849
* feat(watch): log watch actions to the automation log by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2847
* feat(gui): say why a workspace is held by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2846
* feat(watch): store every repo's main CI by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2875
* feat(ci): add ci main and the main_ci tool by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2876
* feat(guard): point agents at main_ci by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2877
* fix(gui): keep both split sides in view by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2912


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.35...v2026.12.36

## v2026.12.35

*2026-12-27*

### What's Changed
* feat(gui): ask the review agent about a change by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2835
* feat(gui): drag the split between Claude and the diff by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2836
* feat(gui): usage chips with graph popovers by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2817
* feat(gui): draw local checks with check icons by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2824
* feat(gui): show PR CI as icons with a job graph by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2833
* fix: repair main CI after concurrent merges by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2848


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.34...v2026.12.35

## v2026.12.34

*2026-12-27*

### What's Changed
* feat(receipts): compare screenshots on a diff page by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2819
* feat(gui): open a Repos screen from main CI by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2816
* feat(gui): go to a main row's repo from Running by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2820
* fix: count only working workspaces in the limit by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2834


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.33...v2026.12.34

## v2026.12.33

*2026-12-27*

### What's Changed
* feat(gui): redraw the Checks screen as a table with usage graphs by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2813
* feat(gui): inbox, task and criteria icons by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2818
* feat(gui): keep a workspace shown on Fleet by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2822
* feat(gui): switch the orchestrator model in its header by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2828
* fix(armada): never strand a stacked child PR by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2827


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.32...v2026.12.33

## v2026.12.32

*2026-12-26*

### What's Changed
* feat(gh): read issue links, PR base and shared PR text by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2789
* perf(gh): stop re-reading unchanged GitHub facts by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2794
* feat(guard): send raw job-log reads to ci logs by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2795
* feat(gui): show a finished workspace's step outcomes by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2780
* feat(gui): redesign the Fleet context panel by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2815
* feat(pr): re-request a Copilot review once a head by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2807
* feat(checks): send usage series with the checks views by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2812


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.31...v2026.12.32

## v2026.12.31

*2026-12-26*

### What's Changed
* feat(perf): show real tokens apart from cache by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2805
* feat(history): add one bounded automation log by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2809
* fix(gui): remove the wordmark from the top bar by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2810
* feat(gui): open a proposal as the whole file by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2811


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.30...v2026.12.31

## v2026.12.30

*2026-12-26*

### What's Changed
* feat(gui): colour every diff with tree-sitter by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2802
* fix(armada): retry passing start failures by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2804


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.29...v2026.12.30

## v2026.12.29

*2026-12-26*

### What's Changed
* feat(state): derive a workspace's step list by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2767
* feat(state): show each workspace's steps on its card by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2768
* feat(diff): list added, removed, changed and moved items per file by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2781
* feat(gui): show changed items in the diff view by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2783
* feat(gui): fold the focused diff by function by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2792
* feat(gui): Perf graph readouts and limit projections by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2782
* feat(gui): Perf problem filters and counts by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2790
* feat(gui): Perf check runs by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2793
* feat(gh): read issue comments and list issues by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2785
* feat(item): edit, comment on and reopen issues by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2786
* feat(guard): send agents to overbridge for issues by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2787
* feat(gui): levels table and tracker-backed "Link them" by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2796
* fix(obd): close the holder reconnect edge cases by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2765
* feat(check): share one cargo job budget by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2771
* feat(gh): meter GitHub spend per caller by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2770
* feat(gui): show a workspace's steps and how close it is to done by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2778


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.28...v2026.12.29

## v2026.12.28

*2026-12-26*

### What's Changed
* style: apply rustfmt to fix rs-fmt on main by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2766
* feat: learn a max-workspaces limit from check history by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2763
* fix: attach the @root tab to a hosted agent by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2764


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.27...v2026.12.28

## v2026.12.27

*2026-12-26*

### What's Changed
* perf(obd): fold perf from cached per-workspace parts by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2762


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.26...v2026.12.27

## v2026.12.26

*2026-12-26*

### What's Changed
* perf(check): let quick heavy checks skip the queue by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2761


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.25...v2026.12.26

## v2026.12.25

*2026-12-26*

### What's Changed
* feat(gui): tab counts, no on-screen keybinds by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2759
* fix(check): make the Bash call outlast a check's time limit by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2760


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.24...v2026.12.25

## v2026.12.24

*2026-12-26*

### What's Changed
* fix(obd): reconnect to a dropped agent holder by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2756
* fix(obd): bound POST /history memory and reads by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2754
* fix(inbox): run verified ship requests unasked by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2753
* feat(gui): show errors behind a status bar icon by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2757
* feat(mcp): add orchestrator admin tools by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2758


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.23...v2026.12.24

## v2026.12.23

*2026-12-26*

### What's Changed
* fix(watch): check out stacked PRs in a fresh tree by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2749
* perf(obd): read @checks history by window by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2750
* fix(gui): replace an agent pane whose session ended by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2746
* fix(plugin): name native tools in skills and hints by @DavidDudson in https://github.com/DavidDudson/overbridge/pull/2736


**Full Changelog**: https://github.com/DavidDudson/overbridge/compare/v2026.12.22...v2026.12.23

