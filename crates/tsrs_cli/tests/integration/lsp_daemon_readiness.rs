use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A directory installed the way Yarn installs one without a `node_modules` tree: a manifest naming a
/// package that sits in the project, a config, and a source file that imports it.
fn write_fixture(dir: &std::path::Path, source: &str) {
    std::fs::write(
        dir.join(".pnp.cjs"),
        "const RAW_RUNTIME_STATE = '{\"dependencyTreeRoots\": [{\"name\": \"project\", \"reference\": \"workspace:.\"}], \"enableTopLevelFallback\": false, \"fallbackPool\": [], \"fallbackExclusionList\": [], \"packageRegistryData\": [[\"\", [[\"\", {\"packageLocation\": \"./\", \"packageDependencies\": [[\"pkg\", \"npm:1.0.0\"]], \"linkType\": \"SOFT\"}]]], [\"pkg\", [[\"npm:1.0.0\", {\"packageLocation\": \"./packages/pkg/\", \"packageDependencies\": [], \"linkType\": \"HARD\"}]]]]}';",
    )
    .unwrap();
    std::fs::write(
        dir.join("tsconfig.json"),
        "{\"files\": [\"src/index.ts\"]}",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/index.ts"), source).unwrap();
    std::fs::create_dir_all(dir.join("packages/pkg")).unwrap();
    std::fs::write(
        dir.join("packages/pkg/package.json"),
        "{\"name\": \"pkg\", \"types\": \"index.d.ts\"}",
    )
    .unwrap();
    std::fs::write(dir.join("packages/pkg/index.d.ts"), "export declare const value: number;\n")
        .unwrap();
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("tsrs-daemon-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The editor daemon spawns the resolved binary with no arguments before its LSP session, and only
/// waits ten seconds for it. In a directory whose config covers a project the binary used to compile
/// that project instead of returning, which is what made the daemon report a startup failure.
#[test]
fn a_bare_invocation_returns_at_once_and_reports_nothing() {
    let dir = scratch("bare");
    // A file with an error: a command line that did the work would report it.
    write_fixture(&dir, "import { value } from 'pkg';\nexport const x: string = value;\n");

    let start = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_tsrs"))
        .current_dir(&dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let elapsed = start.elapsed();

    assert!(output.status.success(), "exit {:?}", output.status.code());
    assert!(output.stdout.is_empty(), "{:?}", String::from_utf8_lossy(&output.stdout));
    assert!(output.stderr.is_empty(), "{:?}", String::from_utf8_lossy(&output.stderr));
    assert!(
        elapsed < Duration::from_secs(5),
        "the bare invocation must stay far inside the daemon's ten second probe, took {elapsed:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The daemon's readiness is the response to the initialize it sends right after spawning the binary
/// with `--lsp --stdio`; the request below is that request, copied field for field.
#[test]
fn the_daemon_initialize_is_answered_inside_the_readiness_budget() {
    let dir = scratch("initialize");
    write_fixture(&dir, "import { value } from 'pkg';\nexport const x: number = value;\n");

    let mut child = Command::new(env!("CARGO_BIN_EXE_tsrs"))
        .args(["--lsp", "--stdio"])
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let root_uri = format!("file://{}", dir.display());
    let request = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"initialize\",\"params\":{{\"processId\":{},\"rootUri\":\"{root_uri}\",\"capabilities\":{{\"workspace\":{{\"configuration\":true,\"didChangeConfiguration\":{{\"dynamicRegistration\":true}},\"workspaceFolders\":true}},\"textDocument\":{{\"publishDiagnostics\":{{\"relatedInformation\":true,\"tagSupport\":{{\"valueSet\":[1,2]}},\"codeDescriptionSupport\":true,\"dataSupport\":true}},\"diagnostic\":{{\"relatedInformation\":true,\"tagSupport\":{{\"valueSet\":[1,2]}},\"codeDescriptionSupport\":true,\"dataSupport\":true,\"dynamicRegistration\":true}}}}}},\"workspaceFolders\":[{{\"uri\":\"{root_uri}\",\"name\":\"workspace\"}}]}}}}",
        std::process::id()
    );

    let start = Instant::now();
    let stdin = child.stdin.as_mut().unwrap();
    write!(stdin, "Content-Length: {}\r\n\r\n{request}", request.len()).unwrap();
    stdin.flush().unwrap();

    // The daemon reads frames until it sees the one whose id matches its initialize request, and
    // ignores the rest (the server sends a window/logMessage notification first).
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut response = String::new();
    let mut elapsed = start.elapsed();
    while elapsed < Duration::from_secs(10) {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap() == 0 {
            break;
        }
        let length: usize = header
            .trim()
            .strip_prefix("Content-Length: ")
            .expect("the server frames its messages the way the protocol says")
            .parse()
            .unwrap();
        let mut separator = [0u8; 2];
        reader.read_exact(&mut separator).unwrap();
        assert_eq!(&separator, b"\r\n");
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body).unwrap();
        let frame = String::from_utf8_lossy(&body).to_string();
        if frame.contains("\"id\":0") {
            response = frame;
            elapsed = start.elapsed();
            break;
        }
        elapsed = start.elapsed();
    }

    assert!(response.contains("\"result\""), "{response}");
    assert!(
        elapsed < Duration::from_secs(5),
        "readiness must be well inside the daemon's ten second budget, took {elapsed:?}"
    );
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}
