# Charts

Pick the form from the shape of the data. The default is no chart: a chart has to show a pattern the reader cannot get from a few numbers.

## Pick the form

| The data | Form | How |
| --- | --- | --- |
| One number, or one before/after pair | No chart | the `perf` table |
| Two metrics, or metrics better in opposite directions | No chart | the `perf` table |
| p50, p95, max | As any other metrics | one metric per percentile; three or more get ratio bars |
| Value against a budget | No chart | the metric's `target` |
| Three or more metrics, before and after | Ratio bars | automatic; no `chart` file |
| Cost split over four or more parts | Sorted bars | `chart`: Breakdown |
| Cost over four or more input sizes or points in time | Line | `chart`: Scaling |
| Where the time goes in one operation, steps in order or parallel | Timeline | `chart`: Timeline |
| Where CPU time goes across stacks | Flame graph | `screenshot` of the profiler's differential view |

`chart` is a Mermaid file on a `perf` receipt, shown under its table in place of the automatic bars. `metrics` still carry the runs:

```json
{"id": "C", "title": "History load", "kind": "perf", "setup": "release build", "chart": "c.mmd", "metrics": [
  {"name": "load 1M rows", "unit": "ms", "better": "lower", "before": [2100, 2140, 2090], "after": [840, 851, 833]}]}
```

## Rules

- Plot only measured numbers. Never estimate or interpolate a point.
- Bars start at 0. One unit per axis, named in the title.
- Sort parts largest first. More than eight: keep seven and sum the rest as `other`.
- Mermaid `xychart-beta` draws no legend: one series per chart. A receipt takes one `chart` file holding one diagram, so for `xychart-beta` plot the after side and let the table carry the comparison.
- No pie, no 3D, no second y-axis.

## Templates

### Breakdown

```mermaid
xychart-beta horizontal
  title "CI runner time by job, %"
  x-axis ["nix", "rust test", "clippy", "other"]
  y-axis 0 --> 70
  bar [62, 18, 12, 8]
```

### Scaling

`x-axis` labels are evenly spaced, so space the measured sizes evenly or by a constant factor, and say which.

```mermaid
xychart-beta
  title "history load after, ms, by rows (x10 steps)"
  x-axis ["1k", "10k", "100k", "1M"]
  y-axis 0 --> 900
  line [12, 31, 118, 840]
```

### Timeline

Times are milliseconds from the start: `:start, end`. Both sides go in one chart, so they share the axis.

```mermaid
gantt
  title workspace start, seconds
  dateFormat x
  axisFormat %S
  section before
    fetch           :0, 2700
    second fetch    :2700, 5400
    checkout        :5400, 6100
  section after
    fetch           :0, 2700
    checkout        :2700, 3400
```
