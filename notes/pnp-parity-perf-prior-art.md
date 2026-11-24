# Performance parity work: what already exists before proposing anything

Prior art inside this repository, read before designing the parity measurement that compares this
compiler against the reference build on a manifest-installed monorepo plus its plain counterpart.

## Measurement infrastructure that is already here

- `bench/bench.mjs` is the single entry point for benchmarks (Node 24), with pinned projects and
  commits in `bench/projects.json` and TypeScript 7 adjustments in `bench/overlays/`; the inputs are
  never changed during a measurement.
- `bench/measure.mjs` and `bench/count.mjs` carry the measurement and counting helpers,
  `bench/RESULTS.md` records published results, and `bench/README.md` documents that the compiler
  benchmarks enable the fast preset (`TSRS_FAST=1`) while the `release` comparison deliberately
  measures both modes.
- Memory work has its own notes (`notes/mem-*.md`, `notes/lsp-mem*.md`, `notes/bun-check-memory.md`)
  and its own concept: reclaimed pages, checker recycling, freeing a program after a build. Peak RSS
  on a large graph has been measured before (`notes/mem-build-free-programs.md` reports a synthetic
  7,500-project graph), so a parity measurement should follow that shape rather than invent one.
- The determinism harness (`tasks/determinism`) already runs serialized, repeated comparisons against
  committed references and prints per-run results; it is the closest existing example of the
  alternating, serialized discipline this work needs.

## Build profiles, and what the numbers must be produced with

- `[profile.release]` is fat LTO with `codegen-units = 1`, `strip = "symbols"` and `debug = false`;
  the manifest comments say to set those two for debug information. A parity run that needs symbols
  (`perf`/counters) must therefore override them rather than measure the shipped profile — for
  example with `CARGO_PROFILE_RELEASE_STRIP=false` and `CARGO_PROFILE_RELEASE_DEBUG=true` on the
  build, which keeps the shipped profile untouched.
- `[profile.ci]` is the optimized-but-fast profile (LTO off, 16 code units). It is not the release
  profile, so a timing comparison against the reference's release build must not use it.

## Discipline the earlier rounds established

- One arm, one heavy job at a time: the machine has been memory-constrained throughout, and a release
  build that died at the SDK path was a memory-pressure kill until proven otherwise.
- A wall-time comparison is only meaningful release-to-release; a dev-profile number may not stand
  beside the reference's optimized build.
- The reference build for this comparison is the binary the private checkout's own tooling
  resolves, run against the same targets from the same directory as ours.

## What the parity work still has to decide

Which counter carries the comparison (`perf stat`'s instructions retired on Linux would not port to
this machine's macOS, where `sample`/`/usr/bin/time -l` give peak RSS but no retire count), how many
alternations are enough for a stable median, and which targets are big enough to show a difference
without spending the whole measurement budget on one run. Those are C1's open questions, and the note
records them rather than assuming an answer.
