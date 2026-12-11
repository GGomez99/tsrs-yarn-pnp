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


## What the first harness run established

`bench/parity.mjs` runs two binaries on one target, one arm at a time, alternating which arm goes
first, and reports wall time and peak resident set size from the system's own `time -l`. Its first
runs answered two of C1's open questions and surfaced a hard obstacle:

- **The counter question.** Instructions retired are not available here; the harness reports wall
  time and peak RSS and says so on every run rather than implying more. On the single run that
  produced numbers, peak RSS did not parse, so it prints `n/a` instead of a guess.
- **The obstacle.** Under the system's `time -l` wrapper the reference binary was killed ("command
  terminated abnormally", 0.01 s) on every attempt, while the same target's tsrs arm completed in
  0.50 s. The harness now reports a killed run as `KILLED by the system … no number to report` and
  refuses to compute a median from it, so nothing that measures a kill can be read as a measurement.
  This is the same class of death the earlier rounds saw for a release binary at the SDK path, and it
  points at memory pressure on this machine rather than at either compiler.
- **What that means for parity.** No before/after or arm-to-arm conclusion can be drawn on this host
  until the reference arm can run to completion under measurement; the harness is ready for that
  run, and the next step is a machine or a method where the reference binary is not killed — for
  example measuring without the `time` wrapper and taking peak RSS from the kernel another way.
- **Alternations.** One alternation is not a measurement; the harness takes `--alternations` and
  reports the median, and a real comparison should use at least three.


## The obstacle is the machine, not the harness

The harness now samples peak RSS instead of wrapping the compiler in the system's `time`, so a
measurement no longer depends on that wrapper. The reference arm is still stopped instantly:

```
round 1 reference KILLED by the system (signal SIGKILL) after 0.02s, no number to report
$ <the same command, run from a shell>
Killed: 9        (exit 137, 0.02s, no output)
```

The same binary ran the same target to completion earlier in this work — exit 0, no diagnostics,
under a second — and now dies before it prints anything, from a shell and from the harness alike.
That is the system killing a large process on a memory-constrained host, and it is the same death
earlier rounds saw for a release build at the SDK path. On this machine, at this time, the reference
arm cannot run at all, so no arm-to-arm parity number can be produced here whatever the harness
does. The harness stays as it is: it reports such a run as killed, keeps it out of the medians, and
labels every counter it prints; the measurement belongs on a host where the reference arm survives.


## Which reference binary the tables measured

The reference build that the private checkout’s tooling resolves is managed and rotated by that
tooling, and it changed at least twice during this work. In the order the digests appeared:

1. `a1037855…`, version 1.15;
2. `0de0e079…`, still version 1.15, rotated by the tooling around November 20;
3. `37e415ac01ab4d64ac1d2b8b599349de6e1da9a886b3996de4ea2797437b864c`, version 1.16, which is what
   the checkout resolves now.

What this means for the tables below:

- The per-change before/after tables (changes 1–3) compare tsrs with tsrs. They do not depend on
  the reference binary at all.
- The final table, “Where the three changes leave the comparison”, measured `37e415ac…`: the
  harness printed that digest on every run.
- For the earliest tables, the raw harness output is no longer available, and accounts of which
  reference binary they measured have conflicted. Their reference identity cannot now be
  re-verified. So the “before these changes, 1.2–1.5× slower and 1.4–1.5× heavier” comparison
  rests on an uncertain baseline and is indicative only.

## The first parity numbers, and the path that will not execute

Two findings, one measurement. The measurement (target: a 165-file package of the private monorepo;
three alternations, one arm at a time, release against release, peak RSS sampled every 25 ms):

Reference arm: the Go build of the reference compiler with Yarn PnP support that the checkout’s tooling resolves (version string 7.1.0-dev); which digest this table measured cannot now be re-verified from logs (see “Which reference binary the tables measured” above). It was run from a copy outside the checkout because the checkout’s SDK path is the one this machine kills. The checkout’s tooling manages and rotates that file, so the copy measured here is identified by its digest, not by its name in the checkout. Tsrs arm: this repository’s release profile, sha256 93baa08f… (tag `pnp-v1`).

| arm | wall (median) | peak RSS (median) | runs | diagnostics |
| --- | --- | --- | --- | --- |
| reference build | 0.43 s | 277 MiB (sampled) | 3/3 | none |
| tsrs, release profile | 0.64 s | 393 MiB (sampled) | 3/3 | none, same as the reference |

Diagnostics matched on every run, so the two arms did the same work; the difference is time and
memory, roughly one and a half times on the wall and a little under one and a half on peak RSS for
this target. Instructions retired are still not available here, so the comparison rests on wall time
and sampled peak RSS, and sampled peak can miss a spike shorter than the interval.

The finding that made the measurement possible: **the reference binary is killed by the system when
it is executed from the checkout's SDK path, and runs when the byte-identical copy under /tmp is
executed instead.** Same bytes, same `com.apple.provenance` attribute, valid signature — only the
path differs. Every attempt to run it in place, from a shell or from the harness, ends in
`Killed: 9` in about twenty milliseconds, with free memory in abundance, so this is not the
memory pressure that was first suspected. It is also the same shape as the death earlier rounds saw
for a release build at that path, which suggests something on this machine refuses to execute
binaries from the checkout's SDK directory — worth settling on the client side, because the tooling
that spawns from there is exactly what the daemon work depends on.


A second target confirms the shape (a 220-file package, the same method and the same arms):

Reference arm: the Go build of the reference compiler with Yarn PnP support that the checkout’s tooling resolves (version string 7.1.0-dev); which digest this table measured cannot now be re-verified from logs (see “Which reference binary the tables measured” above). It was run from a copy outside the checkout because the checkout’s SDK path is the one this machine kills. The checkout’s tooling manages and rotates that file, so the copy measured here is identified by its digest, not by its name in the checkout. Tsrs arm: this repository’s release profile, sha256 93baa08f… (tag `pnp-v1`).

| arm | wall (median) | peak RSS (median) | runs |
| --- | --- | --- | --- |
| reference build | 0.62 s | 269 MiB (sampled) | 3/3 |
| tsrs, release profile | 0.76 s | 404 MiB (sampled) | 3/3 |

Same diagnostics on every run again. Across the two targets the reference is the faster and the
smaller of the two by roughly a fifth to a half on the wall and about half on peak RSS, which is a
consistent first picture rather than a single reading — and, because these targets are package-sized,
it says nothing yet about a whole-project or multi-package run, which the next measurement should take
up.


A third run took the repository root's own project (`--target tsconfig.json`) with one alternation:

Reference arm: the Go build of the reference compiler with Yarn PnP support that the checkout’s tooling resolves (version string 7.1.0-dev); which digest this table measured cannot now be re-verified from logs (see “Which reference binary the tables measured” above). It was run from a copy outside the checkout because the checkout’s SDK path is the one this machine kills. The checkout’s tooling manages and rotates that file, so the copy measured here is identified by its digest, not by its name in the checkout. Tsrs arm: this repository’s release profile, sha256 93baa08f… (tag `pnp-v1`).

| arm | wall | peak RSS | exit |
| --- | --- | --- | --- |
| reference build | 0.70 s | 212 MiB (sampled) | 0 |
| tsrs, release profile | 0.54 s | 412 MiB (sampled) | 0 |

Same diagnostics again, but the numbers say something about the method rather than about the two
compilers: the root project is small enough that both arms finish in well under a second, so at this
size the comparison is dominated by start-up and the wall time can tip either way (here tsrs is the
quicker and still the larger in memory). Package-sized targets land in the same regime — a few
hundred milliseconds, a few hundred mebibytes — which is why the next measurement needs a genuinely
large workload: a file list spanning many packages, or a project whose own file set is large, rather
than more repetitions of a small one. The harness can take that with an argument shape of its own;
what it cannot do is pass several `-p` projects, because both compilers take one project per
invocation.


## A parity defect the measurement surfaced

While measuring, one small package's own project (`-p <package>` from the repository root) came out
differently in the two arms: this build reports a single TS2322 — a value of type `string | null`
assigned to a property typed as a union of two string literals and null — and the reference reports
none at all (exit 2 against exit 0). The same extra diagnostic appears in the larger workload over
1500 files, where both arms agree on every other diagnostic exactly (the same counts of TS2304,
TS2305, TS2339 and the rest).

It is filed as a board task of its own rather than fixed here, because it belongs to the checker
rather than to the daemon, file-set and performance work this note covers, and because a fix needs
the same reference-first treatment as the other parity cases.


## Correction: the extra diagnostic is the library set, not the checker

The one-diagnostic difference above has a plain explanation, and the board task filed for it is wrong.
The property in that assignment is declared in the standard library the project compiles against:

- the reference build's own `lib/lib.dom.d.ts`: `crossOrigin: string | null;`
- this build's bundled `libs/lib.dom.d.ts`: `crossOrigin: "anonymous" | "use-credentials" | null;`

With the reference's declaration the assignment is legal, which is why the reference reports nothing;
with this build's it is a TS2322, which is why this build reports one. That is the same kind of
difference as the three bundled library files recorded earlier in this work — the library set this
port carries, not resolution and not the checker. No checker work is owed for it, and the
discrepancy in what the two arms typecheck is exactly the library text they read.


## The first clean large-workload numbers

A file-list workload of 504 files from three mostly library-level packages, two alternations, both
arms reporting **identical diagnostics** (2,764 errors each, from compiling without a project):

Reference arm: the Go build of the reference compiler with Yarn PnP support that the checkout’s tooling resolves (version string 7.1.0-dev); which digest this table measured cannot now be re-verified from logs (see “Which reference binary the tables measured” above). It was run from a copy outside the checkout because the checkout’s SDK path is the one this machine kills. The checkout’s tooling manages and rotates that file, so the copy measured here is identified by its digest, not by its name in the checkout. Tsrs arm: this repository’s release profile, sha256 93baa08f… (tag `pnp-v1`).

| arm | wall (median) | peak RSS (median) | runs |
| --- | --- | --- | --- |
| reference build | 2.13 s | 360 MiB (sampled) | 2/2 |
| tsrs, release profile | 1.12 s | 399 MiB (sampled) | 2/2 |

So on a workload this size the picture turns: this build is about twice as fast on the wall and about
a tenth larger in peak RSS, where on the package-sized targets it was slower and about half larger.
The earlier 1500-file run pointed the same way but could not be used, because its diagnostics differed
— and the difference was the library text each arm reads, not the work. Two readings is not a curve:
this is a preliminary point, and the rule stands that nothing is proposed as a performance change
until more targets are measured and the shape (start-up versus work) is understood.


## Five alternations on the same workload: the reference is bimodal, so the medians are not comparable

The same 504-file workload with five alternations (diagnostics identical on all ten runs, 2,764
each) produced this pair of medians — reference 2.48 s and 368 MiB (sampled), this build 1.01 s and 393 MiB (sampled) —
but the individual runs say the medians should not be read as they stand: the reference's wall times
split into two clusters, about 2.5 s in some rounds and about 0.7 s in others, while this build's
stayed between 0.6 s and 1.1 s. A median over a bimodal sample describes neither mode.

So the previous section's "about twice as fast" is withdrawn: what the data supports is that this
build's wall time is steady on this workload and the reference's is not, and that no ratio should be
quoted until the modes are explained — most likely a first-run effect in the reference (its own
library files being read, or its internal caches warming), which a warm-up run before measuring would
separate from the measured rounds. That warm-up is the next change to the harness, and until it is
there the honest reading of every timing above is "one of two modes".


## Warm-up protocol: the 504-file workload, re-measured, and the medians compared

With one unmeasured warm-up per arm before the measured rounds, the bimodality is gone from the
reference on this workload — its rounds now sit between 0.66 s and 0.78 s where before they split
between 0.7 s and 2.5 s — so the earlier five-alternation medians were indeed a cold first run, not
a property of either compiler. What the protocol shows, per round (all runs completed, identical
diagnostics in all ten):

- reference: 0.66, 0.67, 0.78, 0.74, 0.66 s — median 0.74 s, peak 358 MiB (sampled)
- tsrs: 0.62, 0.59, 0.62, 0.61, 0.80 s — median 0.62 s, peak 394 MiB (sampled)

On this 504-file workload, wall time is a wash (0.62 s against 0.74 s, both far inside run-to-run
spread on this machine) and peak RSS is 394 MiB (sampled) against 358 MiB (sampled) (both sampled), about a tenth more for this build.
That is the first stable number the harness has produced, and it is per-round above so the spread is
visible rather than hidden behind a median.

The package-sized target (220 files, five alternations with the same protocol) keeps its earlier
shape, cleanly this time:

- reference: median 0.44 s, peak 249 MiB (sampled) (sampled; rounds 0.35–0.46 s)
- tsrs: median 0.61 s, peak 400 MiB (sampled) (sampled; rounds 0.55–0.61 s)

So at small sizes this build is slower and larger on both counts; at the 504-file size the wall is a
wash and the memory difference is about a tenth. No performance change is proposed from this: the
counters available here are wall time and sampled peak RSS (instructions retired are not obtainable
on this platform), the sample is two targets, and the next measurement should be a genuinely large
workload — a file list of several thousand files — with the same protocol, before anything is called
a curve or a regression.


## The three differing diagnostics on the large workload: the library text again, and one new port gap

Diffing the arms' unique diagnostic lines for the 2,536-file workload:

- **Line numbers inside the bundled library differ wholesale** (about 350 lines), which is expected:
  the two `lib.dom.d.ts` files are different texts with different numbering.
- **One real difference, two diagnostics**: in a CSS-custom-highlights unit test, this build reports
  TS2322 (`typeof HighlightRegistry` not assignable to `{ new (): HighlightRegistry; ... }`) and
  TS2719 (`HighlightRegistry` not assignable to `HighlightRegistry` — two unrelated types with this
  name). The cause is in the bundled library text: this build's `lib.dom.d.ts` declares
  `highlightsFromPoint` on `HighlightRegistry`, which the project's own type test augments
  alongside, so the two `HighlightRegistry` interfaces never merge; the reference's library text
  lacks that method and the declaration merges as one. This is a library-set provenance difference of
  the same kind recorded before, but it is also the first observed case where the difference changes
  what user code type-checks — so the bundled-library divergence is no longer only additive and a
  follow-up that reconciles this build's DOM library with the reference's text is worth a task of its
  own.
- The remaining per-line difference (a TS7053 message whose type summary renders at a different
  length) is presentation, not a difference in what is reported: same code, same file, same count.

With the two arms' diagnostics now explained line by line, the timing from the large workload becomes
quotable with that caveat: reference 7.92 s and 1,779 MiB (sampled) against this build's 3.29 s and 943 MiB (sampled) —
but only two alternations were completed before the machine's pressure returned, so it stays a
point, not a curve, and the warm-up protocol should re-measure it before any ratio is quoted.


## The large workload re-measured with the warm-up protocol, twice

Two more two-alternation runs, each with a warm-up per arm:

- run A: reference 5.85 s / 1,706 MiB (sampled), this build 4.03 s / 950 MiB (sampled) and 2.02 s / 937 MiB (sampled)
- run B: reference 5.05 s / 1,691 MiB (sampled), this build 2.02 s / 937 MiB (sampled) and 2.02 s / 937 MiB (sampled)

Combined with the first measurement (7.92 s / 1,779 MiB (sampled) and 3.29 s / 943 MiB (sampled)), the reference spans
5.05–7.92 s across six rounds while this build spans 2.02–4.03 s: the reference's earlier bimodality
on the small workload appears here too, and the tsrs side is steady. Peak RSS is consistent on both
sides (reference 1,691–1,779 MiB (sampled), tsrs 937–950 MiB (sampled)) across all six rounds, which is the more reliable
of the two counters on this machine. The diagnostics differ by the explained library text (the
HighlightRegistry case, filed), so these timings carry that caveat; nothing is proposed as a
performance change, but the memory picture across six rounds on a 2,536-file workload — about 45%
less peak RSS for this build — is now the best-supported number the harness has produced.

## Control and fixed-cost isolation (round 3)

Corrections first. An earlier edit labelled the tables above with a1037855… as if that were
certain; it is not, and the labels now say so (see “Which reference binary the tables measured”). Second,
instructions retired *are* available on this machine: macOS `/usr/bin/time -l` reports
`instructions retired` and `peak memory footprint` along with the kernel’s exact maximum resident
set size. The earlier kills under that wrapper were the SDK-path anomaly
(notes/lsp-daemon-readiness.md), not the wrapper, and they do not happen to copies outside that
directory. The numbers below are exact kernel values, not samples.

### Control: a non-PnP project of similar size

The upstream compiler at the pinned `ts-ref` commit (Go, built from the read-only checkout to
/tmp, sha256 prefix shown by `shasum`), against this build’s release binary. The target is a
117-source-file package from a public checkout with a real `node_modules` tree, type-checked
through a wrapper config in /tmp that extends the package config with `composite` and
`incremental` off, so both arms check everything. That is 305 program files and 98,186 lines,
with identical diagnostics in all ten runs (107 each). One warm-up per arm, then five
alternations:

| round | upstream Go wall / peak RSS (exact) | tsrs wall / peak RSS (exact) |
| --- | --- | --- |
| 1 | 0.15 s / 150 MiB | 0.06 s / 79 MiB |
| 2 | 0.15 s / 151 MiB | 0.06 s / 79 MiB |
| 3 | 0.16 s / 155 MiB | 0.06 s / 79 MiB |
| 4 | 0.15 s / 150 MiB | 0.08 s / 79 MiB |
| 5 | 0.15 s / 158 MiB | 0.06 s / 79 MiB |

So without PnP this build is about 2.5× faster and about half the peak memory on a
package-sized program. The general engine is not the source of the PnP-target gap: **the gap
appears only with PnP, so it is ours to fix.**

### The fixed cost of finding the manifest

One empty source file, `--noEmit --ignoreConfig`, run from /tmp (no manifest) and from the
monorepo root (the 39 MB `.pnp.cjs` is found and loaded, and nothing else is resolved). One
warm-up, then one measured run each:

| arm | no manifest | manifest loaded | cost of the manifest |
| --- | --- | --- | --- |
| tsrs | 0.06 s, 47 MiB, 0.79 G instructions | 0.43 s, 309 MiB, 6.52 G instructions | +0.37 s, +262 MiB, +5.7 G |
| reference (Go, PnP) | 0.40 s, 97 MiB, 2.82 G instructions | 0.35 s, 182 MiB, 5.34 G instructions | +85 MiB, +2.5 G |

This is the fixed per-run cost the small targets showed: the manifest costs this build about three
times the memory and more than twice the instructions it costs the reference. It accounts for
most of the package-sized gap (for example the 220-file package’s 400 against 249 MiB) and for
the tiny root project’s 412 against 212 MiB. The manifest load is the first thing to profile.
### Profile of the manifest load

xctrace Time Profiler on a symbolized release build (`CARGO_PROFILE_RELEASE_DEBUG=true`,
`CARGO_PROFILE_RELEASE_STRIP=false`), the empty file at the monorepo root, 298 samples:
`tsrs_pnp::pnp::init_pnp_api` was 70.8% inclusive, and `tsrs_core::json::unmarshal` alone 42.3%.
The inclusive split showed two loads of the manifest per run, one under the config host
(`execute::parse_config_host`, 34.6%) and one under the compiler host (`init_pnp_project`, 36.2%).
The reference reads it once per process (`tsc/cmd/tsc/sys.go`) and shares it. Within one load, the
generic JSON tree (`JsonParser::parse_string`, UTF-8 decoding, allocator growth) dominated, with
the payload extraction and the typed registry and trie build behind it. Everything else in this
run was the bundled library check (about 19%).

### Change 1: read the manifest once per compile (the reference’s shape)

The CLI compile now reuses the manifest the config host already read, wrapping `fs` in the archive
overlay for it (`pnp::pnp_project_for`). Before is the `pnp-v1` binary; after is the release build
with the change. Exact kernel numbers from `/usr/bin/time -l`, one warm-up each, alternating rounds:

| target | round | before: wall / peak RSS / instructions | after: wall / peak RSS / instructions |
| --- | --- | --- | --- |
| empty file at the root | 1 | 0.48 s / 311 MiB / 6.53 G | 0.26 s / 233 MiB / 3.67 G |
| | 2 | 0.46 s / 311 MiB / 6.52 G | 0.26 s / 233 MiB / 3.67 G |
| | 3 | 0.45 s / 308 MiB / 6.52 G | 0.25 s / 233 MiB / 3.68 G |
| 220-file package | 1 | 0.57 s / 401 MiB / 8.57 G | 0.36 s / 308 MiB / 5.69 G |
| | 2 | 0.55 s / 401 MiB / 8.58 G | 0.39 s / 321 MiB / 5.71 G |
| | 3 | 0.73 s / 416 MiB / 8.56 G | 0.39 s / 319 MiB / 5.76 G |
| 2,536-file workload | 1 | 1.62 s / 947 MiB / 35.82 G | 1.68 s / 843 MiB / 33.12 G |
| | 2 | 1.75 s / 935 MiB / 35.79 G | 1.61 s / 828 MiB / 32.94 G |
| | 3 | 1.81 s / 960 MiB / 35.86 G | 1.63 s / 856 MiB / 32.97 G |

Diagnostics were identical in every round (0, 0 and 14,641). The second parse cost about 2.9 G
instructions and about 80–100 MiB of peak on every target, so removing it helps all three, the
large workload included. This is a PnP-path win, not an engine one: the work removed is a manifest
parse. Behavior: the four PnP cases pass 4/4 in every baseline group, tsrs_pnp (14), tsrs_vfs
(101), tsrs_module (40) and tsrs_project (150) pass, and `tools/regressions.sh` passes 57 with
none failing.
### Change 2: move the tree’s strings into the registry, and free the payload first

The reference builds the same generic tree (`map[string]any`) and then a typed registry from it,
but its registry shares the tree’s strings: a Go string is an immutable view, so copying one copies
a pointer. This port cloned every string into the registry, and it kept the 36 MB payload alive
while it did. The manifest holds 13,793 package names, 16,365 versions, 219,929 dependency pairs
and about 652,000 strings, so each copy is large. The parse now consumes the tree by value, moving
its strings into the registry, and drops the payload as soon as the tree exists. A repeated key
still keeps its last value, as a Go map does. Before is change 1’s release build, after is this one:

| target | round | before: wall / peak RSS / instructions | after: wall / peak RSS / instructions |
| --- | --- | --- | --- |
| empty file at the root | 1 | 0.27 s / 232 MiB / 3.68 G | 0.25 s / 178 MiB / 3.56 G |
| | 2 | 0.26 s / 233 MiB / 3.68 G | 0.25 s / 178 MiB / 3.55 G |
| | 3 | 0.25 s / 232 MiB / 3.67 G | 0.25 s / 178 MiB / 3.56 G |
| 220-file package | 1 | 0.41 s / 320 MiB / 5.82 G | 0.33 s / 275 MiB / 5.62 G |
| | 2 | 0.36 s / 323 MiB / 5.76 G | 0.34 s / 271 MiB / 5.61 G |
| | 3 | 0.43 s / 321 MiB / 5.76 G | 0.49 s / 280 MiB / 5.67 G |
| 2,536-file workload | 1 | 1.37 s / 853 MiB / 32.82 G | 1.40 s / 830 MiB / 33.29 G |
| | 2 | 1.47 s / 854 MiB / 32.77 G | 1.47 s / 832 MiB / 33.01 G |
| | 3 | 1.42 s / 847 MiB / 32.85 G | 1.39 s / 844 MiB / 32.67 G |

Diagnostics were identical in every round. On the small targets this removes about 45–55 MiB of
peak and about 0.15 G instructions; wall time is within spread. On the large workload the peak
falls only about 15 MiB and the instruction difference is inside the run-to-run spread (before
32.77–32.85 G, after 32.67–33.29 G), so no instruction claim is made for it. That is the expected
shape: the change shrinks a transient of the load, and only on small targets does the load set
the peak. Behavior: the four PnP cases pass 4/4 in every baseline group, tsrs_pnp (14), tsrs_vfs
(101), tsrs_module (40, plus one test that was already ignored) and tsrs_project (150) pass, and
`tools/regressions.sh` passes 57 with none failing.
### Change 3: parse each archive’s central directory once

Every file read out of an archive rebuilt the `zip` crate’s archive, walking the whole central
directory again to find one entry, even though the overlay had already parsed it to build its
index. The overlay now keeps the parsed archive and clones it per read; a clone shares the parse
(`zip` 2.6 keeps it behind an `Arc`). Before is change 2’s release build, after is this one:

| target | round | before: wall / peak RSS / instructions | after: wall / peak RSS / instructions |
| --- | --- | --- | --- |
| root project | 1 | 0.31 s / 308 MiB / 5.57 G | 0.29 s / 272 MiB / 4.65 G |
| | 2 | 0.30 s / 316 MiB / 5.57 G | 0.29 s / 271 MiB / 4.65 G |
| | 3 | 0.30 s / 296 MiB / 5.56 G | 0.29 s / 272 MiB / 4.66 G |
| 220-file package | 1 | 0.31 s / 279 MiB / 5.56 G | 0.32 s / 269 MiB / 4.97 G |
| | 2 | 0.30 s / 277 MiB / 5.53 G | 0.30 s / 270 MiB / 4.96 G |
| | 3 | 0.30 s / 277 MiB / 5.54 G | 0.32 s / 269 MiB / 4.97 G |
| 2,536-file workload | 1 | 1.35 s / 843 MiB / 32.61 G | 1.29 s / 834 MiB / 29.76 G |
| | 2 | 1.34 s / 817 MiB / 32.58 G | 1.33 s / 829 MiB / 29.78 G |
| | 3 | 1.34 s / 843 MiB / 32.61 G | 1.34 s / 842 MiB / 29.82 G |

Diagnostics were identical in every round. The change helps every target: 0.6–0.9 G fewer
instructions on the small ones and 2.8 G (about 9%) on the large one, with the root project’s
peak also down about 35 MiB, since each re-parse allocated its own transient directory. Wall time
moves little; the runs are parallel, and the removed work was spread across threads. Behavior: the
four PnP cases pass 4/4 in every baseline group, tsrs_pnp (14), tsrs_vfs (101), tsrs_module (40)
and tsrs_project (150) pass, and `tools/regressions.sh` passes 57 with none failing.
### Where the three changes leave the comparison

`bench/parity.mjs` now reads exact peak RSS and instructions retired from `/usr/bin/time -l` on
macOS (sampling remains for other platforms and behind `--sample`). Reference arm 37e415ac…, tsrs
arm this build’s release profile with changes 1–3, warm-up plus three alternations, exact numbers:

| target | reference rounds: wall / peak / instructions | tsrs rounds: wall / peak / instructions |
| --- | --- | --- |
| one small package | 0.28, 0.28, 0.27 s / 200, 194, 196 MiB / 5.59, 5.49, 5.59 G | 0.25, 0.25, 0.26 s / 230, 233, 234 MiB / 3.81, 3.81, 3.80 G |
| root project | 0.32, 0.33, 0.34 s / 249, 249, 249 MiB / 7.54, 7.58, 7.80 G | 0.30, 0.31, 0.31 s / 273, 272, 273 MiB / 4.67, 4.68, 4.68 G |
| 165-file package | 0.40, 0.39, 0.35 s / 286, 291, 232 MiB / 8.55, 8.71, 7.45 G | 0.30, 0.33, 0.30 s / 275, 274, 273 MiB / 4.87, 4.96, 4.86 G |
| 220-file package | 0.37, 0.37, 0.35 s / 273, 274, 232 MiB / 8.46, 8.27, 7.38 G | 0.31, 0.31, 0.30 s / 267, 269, 269 MiB / 4.81, 4.97, 4.83 G |
| 2,536-file workload | 2.86, 2.74, 2.55 s / 1835, 1720, 1709 MiB / 83.9, 86.9, 88.0 G | 1.43, 1.31, 1.23 s / 844, 846, 851 MiB / 29.9, 29.8, 30.2 G |

Diagnostics matched on every package target. On the large workload the arms differ by the three
diagnostics explained above (the bundled DOM library’s `HighlightRegistry`), which is library text,
not resolution, so its row carries that caveat. Against the reference, this build is now faster on
the wall on every target and retires 30–65% fewer instructions. Peak memory is at parity on the
packages (the reference’s own rounds range over 50 MiB there). It is above the reference on the
root project by about 9% (249 against 273 MiB median, +24 MiB) and on the smallest package by about
19% (196 against 233 MiB median, +37 MiB; reference rounds 194–200 MiB, tsrs rounds 230–234 MiB),
and about half the reference on the large workload. Before
these changes, on the same targets, this build was 1.2–1.5× slower and 1.4–1.5× heavier (an
indicative figure only: the reference binary those earlier tables measured cannot now be
re-verified, see “Which reference binary the tables measured”);
the non-PnP control showed that gap was the PnP path, and the profile showed it was the manifest
load first and archive reads second.

### Identified and not landed

- `--build` reads the manifest twice too, once for its config host and once in the build
  orchestrator (`build/orchestrator.rs`). The fix would be change 1’s, but a measurement needs a
  `--build` run, which writes outputs into the private checkout, and that checkout is not to be
  modified. It stays unlanded until it can be measured on a disposable copy.
- What remains of the small targets’ extra peak is the generic JSON tree itself, built once (the
  reference builds the same shape). Going below it would mean deserializing straight into the
  typed registry, which changes the reader’s shape away from the reference’s; it is not attempted.
## v1 against v2 against the reference, one session (2026-11-25)

All three arms measured together on the same five targets as the final table above, from the
monorepo root with the same flags: `node bench/parity.mjs --go <reference> --base <v1> --rust <v2>
--root <monorepo root> --target <target> --alternations 3`, with exact counters from
`/usr/bin/time -l`, one unmeasured warm-up per arm and three measured rounds per arm. Each round
rotates which arm goes first, and everything runs one process at a time (07:46–07:47 UTC).

- v1: the saved checkpoint, tag `pnp-v1` (commit 82c53775), release profile, sha256
  `93baa08fde50f69e080762fdffb705742530ce64312a649277b8e6f6276f7a57`.
- v2: this branch’s release build at 24dd4da5 (the product code is as of 957eb546, changes 1–3),
  same profile, sha256 `d51b83ad1c15acaab41ef750ce77a78490ff87e68582fcd8008382d835d83400`.
- Reference: the Go build with Yarn PnP support that the checkout’s tooling resolves (version
  string 7.1.0-dev), sha256 `37e415ac01ab4d64ac1d2b8b599349de6e1da9a886b3996de4ea2797437b864c`,
  run from a byte-identical copy outside the checkout.

Medians over the three rounds. A change is marked **(wash)** when the two arms’ per-round ranges
overlap, that is, when the run-to-run spread is as large as the difference.

| target | metric | v1 | v2 | Go | v1 → v2 | v2 vs Go |
| --- | --- | --- | --- | --- | --- | --- |
| one small package | wall | 0.71 s | 0.44 s | 0.36 s | -38% (wash) | +22% (wash) |
|  | peak | 359 MiB | 230 MiB | 199 MiB | -36% | +16% |
|  | instr | 7.20 G | 3.82 G | 5.81 G | -47% | -34% |
| root project | wall | 0.65 s | 0.47 s | 0.46 s | -28% | +2% (wash) |
|  | peak | 440 MiB | 270 MiB | 248 MiB | -39% | +9% |
|  | instr | 8.61 G | 4.71 G | 7.53 G | -45% | -37% |
| 165-file package | wall | 0.60 s | 0.36 s | 0.46 s | -40% | -22% |
|  | peak | 403 MiB | 274 MiB | 286 MiB | -32% | -4% |
|  | instr | 8.72 G | 5.01 G | 8.88 G | -43% | -44% |
| 220-file package | wall | 0.58 s | 0.37 s | 0.45 s | -36% | -18% (wash) |
|  | peak | 402 MiB | 269 MiB | 268 MiB | -33% | +0% (wash) |
|  | instr | 8.43 G | 5.00 G | 8.53 G | -41% | -41% |
| 2,536-file workload | wall | 1.62 s | 1.42 s | 3.03 s | -12% | -53% |
|  | peak | 942 MiB | 841 MiB | 1702 MiB | -11% | -51% |
|  | instr | 36.12 G | 30.10 G | 88.32 G | -17% | -66% |

Diagnostics: v1 and v2 matched each other exactly in every round on all five targets (0 on the
packages, 14,641 on the large workload). The reference matched both on every package target and
differs on the large workload only by its known three library-text diagnostics (14,638).

Reading it:

- **v1 → v2.** Instructions fall 41–47% on the package targets and 17% on the large workload, and
  peak memory falls 32–39% on the packages and 11% on the large workload, none of it a wash. Wall
  time falls 28–40% on the packages except the smallest, where v2’s first round (0.84 s) overlaps
  v1’s range, so that one is a wash, and 12% on the large workload.
- **v2 against the reference.** v2 retires 34–66% fewer instructions on every target. Wall time is
  lower on the 165-file package (−22%) and the large workload (−53%); on the other three the
  spread is as large as the difference, so those are a wash. Peak memory is lower on the 165-file
  package (−4%) and the large workload (−51%), a wash on the 220-file package, and higher on the
  root project (+9%) and the smallest package (+16%).

Per-round values (wall / peak RSS / instructions):

**one small package**

- v1: 0.71 s / 359 MiB / 7.20 G; 0.83 s / 359 MiB / 7.25 G; 0.54 s / 357 MiB / 7.18 G (errors 0)
- v2: 0.84 s / 232 MiB / 3.87 G; 0.44 s / 230 MiB / 3.82 G; 0.32 s / 229 MiB / 3.79 G (errors 0)
- Go: 0.36 s / 199 MiB / 5.56 G; 0.38 s / 201 MiB / 5.93 G; 0.36 s / 199 MiB / 5.81 G (errors 0)

****


**root project**

- v1: 0.61 s / 440 MiB / 8.59 G; 0.92 s / 412 MiB / 8.61 G; 0.65 s / 449 MiB / 8.63 G (errors 0)
- v2: 0.38 s / 270 MiB / 4.68 G; 0.57 s / 268 MiB / 4.73 G; 0.47 s / 272 MiB / 4.71 G (errors 0)
- Go: 0.41 s / 248 MiB / 7.53 G; 0.57 s / 247 MiB / 7.70 G; 0.46 s / 248 MiB / 7.49 G (errors 0)

****


**165-file package**

- v1: 0.59 s / 399 MiB / 8.68 G; 0.60 s / 407 MiB / 8.77 G; 0.66 s / 403 MiB / 8.72 G (errors 0)
- v2: 0.36 s / 274 MiB / 5.01 G; 0.36 s / 276 MiB / 5.07 G; 0.34 s / 274 MiB / 4.91 G (errors 0)
- Go: 0.45 s / 283 MiB / 9.06 G; 0.46 s / 286 MiB / 8.73 G; 0.47 s / 286 MiB / 8.88 G (errors 0)

****


**220-file package**

- v1: 0.58 s / 387 MiB / 8.43 G; 0.59 s / 404 MiB / 8.60 G; 0.56 s / 402 MiB / 8.41 G (errors 0)
- v2: 0.47 s / 272 MiB / 5.02 G; 0.36 s / 269 MiB / 5.00 G; 0.37 s / 269 MiB / 4.88 G (errors 0)
- Go: 0.45 s / 268 MiB / 8.97 G; 0.52 s / 268 MiB / 8.53 G; 0.45 s / 274 MiB / 8.42 G (errors 0)

****


**2,536-file workload**

- v1: 1.62 s / 927 MiB / 36.12 G; 1.67 s / 942 MiB / 35.87 G; 1.62 s / 950 MiB / 36.41 G (errors 14641)
- v2: 1.45 s / 841 MiB / 30.67 G; 1.33 s / 845 MiB / 29.97 G; 1.42 s / 839 MiB / 30.10 G (errors 14641)
- Go: 3.75 s / 1698 MiB / 88.32 G; 2.90 s / 1841 MiB / 88.43 G; 3.03 s / 1702 MiB / 87.38 G (errors 14638)
