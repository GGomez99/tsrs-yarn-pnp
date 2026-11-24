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
