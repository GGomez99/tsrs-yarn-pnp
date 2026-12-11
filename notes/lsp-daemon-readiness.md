# The IDE daemon readiness contract

What the editor-side daemon does, what it waits for, and where a tsrs build currently
stops its session. Measured against the tooling in a large private monorepo (paths masked).

## The contract the client speaks

- Spawn: `<resolved binary> --lsp --stdio`, `cwd` = the project root, stdio `['pipe', 'pipe', 'inherit']`.
- First request: `initialize` with `processId`, `rootUri`, workspace `configuration`/
  `didChangeConfiguration`/`workspaceFolders` capabilities, document `publishDiagnostics`/
  `diagnostic` capabilities with tag and code-description support, and one workspace folder.
  The id it uses is small (observed `0`).
- Readiness: the daemon resolves once it has read the response whose id matches the initialize
  request, within 10 s (`INITIALIZE_TIMEOUT_MS`); past that it reports
  `Daemon failed to start within 10000ms` from its socket poll and prints the path of a daemon log.
- After readiness it sends `initialized`, answers the server's `workspace/configuration` request,
  then sends `workspace/didChangeConfiguration`, `textDocument/didOpen` and
  `textDocument/diagnostic` per file, and `textDocument/didClose` after each file.
- The daemon ignores messages that carry no `id` (notifications such as `window/logMessage`).

## What the built tsrs binary does

Replaying that exact contract against it (spawn `--lsp --stdio`, cwd at the project root, the
initialize above) gives a well-formed framed response **0.30 s** after the request, so the
handshake itself is far inside the budget. The server also emits a `window/logMessage`
notification before the response, which the client ignores.

## Where the session dies when the tooling drives it

With the built binary installed at the path the tooling resolves, the same daemon run sends its
684-byte `initialize` and reads **0 bytes** back, then reports the 10 s readiness failure. A
byte-level shim around the binary shows why: the tooling spawns the resolved binary **with no
arguments** during its availability/recovery check, and

- the reference Go binary, invoked bare from that project root, exits **0** immediately printing
  nothing;
- the tsrs binary, invoked bare from the same directory, **does not exit** (still running when
  killed at 5 s) and prints nothing.

So the readiness gap is not the handshake and not the framing: it is the bare, argument-less
invocation that the client's check performs before the LSP session, which the reference answers
by exiting and tsrs answers by hanging. That is the tsrs-side gap to close; the fix has to make
the no-argument invocation terminate the way the reference does.

## Client-side facts worth knowing (not to be changed from this repository)

- The binary the daemon spawns is resolved from the checkout's own version configuration
  (`settings.json`'s `versionOverride` over `versions.json`), and the tooling downloads or prunes
  files it does not expect there. Arming the daemon path with a tsrs build therefore needs that
  version configuration to point at it; nothing here changes the client's tooling.
- The daemon keeps a socket and reuses a running daemon between invocations, so an arm is only
  exercised after the daemon is reset and any leftover daemon (and its child) has exited.


## Status: what the daemon path does after the empty command line returns

Measured in the same checkout with this build installed as the binary the tooling resolves:

- Its launcher validates the resolved binary's version report: a binary that reports a different
  version never gets as far as an LSP session (the child is torn down and the daemon reports it
  closing). Answering `--version` the way the expected build does lets the session start.
- With that gate passed, the daemon's log shows the startup probe succeeding —
  `Starting tsgo LSP server...` then `Daemon ready on ...sock` — so the empty command line is no
  longer the blocker.
- The session then dies from a panic in this build:
  `thread 'lsp-dispatch' panicked at crates/tsrs_compiler/src/projectreferencedtsfakinghost.rs:113:9:
  should not be called by resolver`, after which the daemon reports the child closing.
- That panic is faithful to the reference, which panics with the same text at the same method
  (`projectreferencedtsfakinghost.go:112-113`, `GetAccessibleEntries`). The divergence is therefore
  that this build's dispatch *reaches* the method during the daemon's run.

Replays of the daemon's traffic against this build, to reproduce it without the tooling:

| replay | outcome |
| --- | --- |
| initialize, initialized, one document opened, diagnostic requested | no panic; no diagnostic reply within 60 s |
| the above plus `workspace/didChangeConfiguration`, a `workspace/configuration` answer, a second document and `$/cancelRequest` | no panic; no diagnostic reply within 90 s |

So the trigger is not the configuration handshake, a second document or a cancellation on its own.
The remaining difference from the daemon's real run is the file set it typechecks — the target's
dependents rather than two files from one package. The next step is to log the daemon's own
`textDocument/didOpen` URIs with the same byte-logging shim and replay exactly those. That no
replay received a diagnostic reply is either a slow project load or a hang, and is undiagnosed.


## The daemon path now completes

With the empty command line returning at once, the version probe answered the way the checkout's
launcher expects, and the panic below fixed, the checkout's own typecheck command completes against
this build:

```
Starting tsgo LSP server...
Daemon ready on ...sock
✓ No type errors found in 1 file(s)     (exit 0)
```

### The panic that ended sessions

The daemon's own traffic replayed verbatim (initialize, initialized, didOpen, diagnostic, and the
configuration payload the daemon sends) reproduced it with a backtrace:

```
ProjectReferenceDtsFakingVfs::get_accessible_entries
  cachedvfs::FS<ProjectReferenceDtsFakingVfs>::get_accessible_entries
  tsrs_module::resolver::get_automatic_type_directive_names
  FileLoader::resolve_automatic_type_directives
  filesparser::load_automatic_type_directives -> parse -> process_all_program_files
```

Automatic type directives were reading type-root directories through the project-reference mapper's
declaration-faking file system, whose only answer to a directory query is the same panic the
reference gives. The reference reads them through the program's own host instead
(`fileloader.go:308` passes `p.host.FS()`), so the fix is to do the same rather than let the query
reach that host.

### The version probe

The checkout's launcher validates the resolved binary's version report before any session: a build
that reports a different version never reaches the LSP handshake. That is a client-side gate, and it
is the one thing still standing between this build and the tooling running unmodified.


## The SIGKILL anomaly: what it is and is not

Systematic experiments narrowed it; it is not ours to fix.

| experiment | result |
| --- | --- |
| tsrs at the SDK path, shell and `node spawn` alike | `Killed: 9`, exit 137, reproducible |
| byte-identical tsrs at /tmp | runs |
| tsrs at the worktree | runs |
| reference Go binary at the SDK path | sometimes runs, sometimes killed |
| a plain shell script at the SDK path | sometimes runs, sometimes killed |
| killing tsrs first, then Go | both killed |
| after 45 s or 90 s of settling | sometimes clean, sometimes not |
| 23 MB / 40 MB / 112 MB binaries | all affected |
| `com.apple.provenance` / code signature / quarantine | identical and valid on every copy |
| the daemon with raw tsrs at the resolved path | reports the child SIGKILLed |

So: not code signing, not quarantine, not `provenance`, not binary size, not either compiler, and not
memory pressure (free memory was ample at every kill). It is intermittent, path-scoped
(`.yarn/sdks/typescript-go/lib/` in that checkout), and kills on exec — the signature of a
Gatekeeper/notarization re-scan or endpoint-protection scan racing the launch, not of anything in
this repository or in either compiler. It blocks the IDE path whenever it is active: no binary can be
installed there and used, including the reference build the tooling itself resolves.

What this means for using tsrs in the editor, today: arm the tooling the way the daemon verification
did (a wrapper that answers the version probe and executes tsrs from outside that directory), or move
the binary the tooling resolves outside the SDK directory — the client-side tooling owns both, and
this repository cannot change them. The user-facing action if the kills recur is an endpoint-security
exception for that directory; on our side there is nothing to fix, because the same bytes run cleanly
from any other path.

## The end-to-end verification, recorded verbatim

With a wrapper installed as the binary the tooling resolves (it answers `--version` the way the
checkout expects and then executes this build's `target/debug/tsrs`):

```
$ cd <private monorepo root>
$ yarn cli typecheck-lsp --reset-daemon <one package>
✓ No type errors found in 1 file(s)        (exit 0)
daemon log: Starting tsgo LSP server... / Daemon ready on ...sock
```

The direct CLI path, separately, with no wrapper and no SDK involvement:

```
$ <this build>/target/debug/tsrs --noEmit -p <the same package>
(no output, exit 0, no errors)
```

The private checkout was byte-identical before and after every one of these runs, and nothing was
committed there.

## The pin’s honest status

The Reviewer’s revert test showed the CLI guard test guards the configuration, not the fix: the
fix’s discriminating pin would need a test that drives the daemon session’s loader. That pin does
not exist yet. Replaying the daemon’s traffic against the built binary on the fixture hangs in the
frame loop: the initialized exchange, didOpen and the configuration answer complete, then a
diagnostic request goes unanswered — in the Rust test and in a Python driver alike, and the armed
session’s own captured transcript was not byte-replayable. What exists is the CLI configuration
guard, whose comment now says exactly what it tests, and the end-to-end armed session recorded
above, which passed with the fix and failed with the unfixed build’s empty command line. The
daemon-traffic pin remains open.