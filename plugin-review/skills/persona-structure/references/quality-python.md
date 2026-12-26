# persona-structure: Python (scripts and tooling) code-quality rules

Read when the diff changes non-test `.py` source. Part of [../SKILL.md](../SKILL.md) (code quality lane): its Source of truth, Out of lane, Severity and Output sections apply.

- **P1. Stdlib reuse (Change Requested / Nit).** Hand-rolled logic the stdlib already has. Prefer `pathlib` over `os.path` string joins. Prefer `collections.Counter`/`defaultdict` over manual count dicts. Prefer `itertools` (`groupby`, `chain`, `pairwise`, `batched`) over index loops. Prefer `json`/`csv` over string splitting. Prefer `subprocess.run(..., check=True)` over hand-checked return codes. Prefer `datetime`/`timedelta` over string date arithmetic. Prefer `argparse` over manual `sys.argv` parsing.
- **P2. Oversized / multi-responsibility functions (Change Requested / Nit).** A `main()` that fetches, transforms, plots and prints is several functions. Split fetch / transform / render so each can be read, cached or tested alone.
- **P3. Duplication (Nit).** The same query, request loop or parsing block pasted with small changes (three near-identical GraphQL pagination loops) → one parameterised helper.
- **P4. Mutation and shared state (Nit).** Module-level mutable globals written from functions. Mutable default arguments (`def f(x=[])` is Change Requested: it is shared across calls). In-place mutation of a caller's list/dict where returning a new value works.
- **P5. Imperative accumulation (Nit).** `for` loops that only build a list/dict/set → comprehensions; `any()`/`all()`/`sum()`/`max(key=…)` over flag-and-break loops.
- **P6. Resource cleanup (Change Requested).** Files, sockets, or temp dirs opened without `with` (or `tempfile.TemporaryDirectory()`), so an exception leaks the handle or leaves junk on disk.
- **P7. Boolean flag parameters (Nit).** Split into separate functions or use an `Enum`/`Literal[...]`.

Python correctness defects (a wrong date boundary, an unchecked subprocess failure caching an empty result) are a general code-review concern. The exception is a defect that is a direct consequence of a structure rule above.
