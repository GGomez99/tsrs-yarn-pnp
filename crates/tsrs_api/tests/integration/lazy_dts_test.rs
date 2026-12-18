// Tests for opt-in lazy declaration-file member list parsing in standalone --api sessions
// (eager by default, including under TSRS_FAST=1 alone; opt-in via explicit TSRS_LAZY_DTS=1),
// including ParseCache reuse, closeProjects/release, getSourceFile/createSourceFile encoding,
// getMembersOfSymbol/getExportsOfSymbol/getSymbolOfDeclaration, ordered bind diagnostics,
// file-Region ownership of forced members/diagnostics, and TSRS_ARENA_POISON=1.

use std::sync::Arc;

use crate::common::*;
use tsrs_ast::SourceFileParseOptions;
use tsrs_core::arena::Region;
use tsrs_core::json::{self, Value};
use tsrs_core::tspath::Path;
use tsrs_core::{ScriptKind, tspath};
use tsrs_project::{SessionInit, SessionOptions as ProjectSessionOptions, new_snapshot_host};
use tsrs_vfs::{FS, bundled, osvfs};

fn arr(v: &Value) -> &Vec<Value> {
    match v {
        Value::Array(a) => a,
        _ => panic!("not an array: {}", json::marshal(v).unwrap()),
    }
}

fn diag_codes(v: &Value) -> Vec<i64> {
    arr(v)
        .iter()
        .map(|d| match get(d, "code") {
            Value::Number(n) => *n as i64,
            other => panic!("unexpected diagnostic code: {other:?}"),
        })
        .collect()
}

fn diag_code_and_pos(v: &Value) -> Vec<(i64, u64)> {
    arr(v).iter().map(|d| (num_of(get(d, "code")) as i64, num_of(get(d, "pos")))).collect()
}

fn snapshot_id(r: &Value) -> u64 {
    match get(r, "snapshot") {
        Value::Number(n) => *n as u64,
        other => panic!("unexpected snapshot id: {other:?}"),
    }
}

fn project_handle_for_config(r: &Value, cfg: &str) -> u64 {
    arr(get(r, "projects"))
        .iter()
        .find(|p| matches!(p, Value::Object(m) if m.get("configFileName") == Some(&Value::String(cfg.to_string()))))
        .map_or_else(
            || panic!("config {cfg} not found in {}", json::marshal(r).unwrap()),
            |p| num_of(get(p, "handle")),
        )
}

fn probe_dts_creates_lazy_lists() -> bool {
    let opts = SourceFileParseOptions {
        file_name: "/probe.d.ts".to_string(),
        path: Path::new("/probe.d.ts"),
        ..Default::default()
    };
    let sf = tsrs_parser::parse_source_file(
        opts,
        "export interface Probe { a: number; b: string; }
",
        ScriptKind::TS,
    );
    !sf.lazy_lists.get().is_empty()
}

#[test]
fn api_stays_eager_by_default_and_under_fast_alone() {
    if !crate::isolated::in_child_with_env_cleared(
        "lazy_dts_test::api_stays_eager_by_default_and_under_fast_alone",
        &[("TSRS_FAST", "1")],
        &["TSRS_LAZY_DTS"],
    ) {
        return;
    }

    assert!(
        !tsrs_compiler::lazy_dts_api_allowed(),
        "TSRS_FAST=1 alone must not opt standalone --api into lazy .d.ts parsing"
    );

    let dir = TempDir::new("lazydts_api_eager_default");
    let dts = dir.write(
        "types.d.ts",
        "export interface Foo { a: number; b: string; }
",
    );
    dir.write(
        "index.ts",
        "import type { Foo } from './types';
export const x: Foo = { a: 1, b: 'ok' };
",
    );
    let cfg = dir.write(
        "tsconfig.json",
        r#"{"compilerOptions":{"strict":true,"noEmit":true,"skipLibCheck":true,"noLib":true},"include":["index.ts","types.d.ts"]}"#,
    );

    let s = session(&dir.dir(), false);
    assert!(
        !probe_dts_creates_lazy_lists(),
        "Session::new must keep .d.ts parsing eager when TSRS_LAZY_DTS is unset (even with TSRS_FAST=1)"
    );

    let r = call(&s, "createSnapshot", &format!(r#"{{"openProjects":[{}]}}"#, quote(&cfg)));
    let snap = snapshot_id(&r);
    let proj = project_handle_for_config(&r, &cfg);
    let sem =
        call(&s, "getSemanticDiagnostics", &format!(r#"{{"snapshot":{snap},"project":{proj}}}"#));
    assert!(arr(&sem).is_empty(), "expected 0 diagnostics, got {}", json::marshal(&sem).unwrap());
    let sf = call(
        &s,
        "getSourceFile",
        &format!(r#"{{"snapshot":{snap},"project":{proj},"file":{}}}"#, quote(&dts)),
    );
    assert!(!matches!(sf, Value::Null));
    call(&s, "release", &format!(r#"{{"snapshot":{snap}}}"#));
}

#[test]
fn api_stays_eager_with_no_env_vars() {
    if !crate::isolated::in_child_with_env_cleared(
        "lazy_dts_test::api_stays_eager_with_no_env_vars",
        &[],
        &["TSRS_FAST", "TSRS_LAZY_DTS"],
    ) {
        return;
    }

    assert!(!tsrs_compiler::lazy_dts_api_allowed());
    let dir = TempDir::new("lazydts_api_no_env");
    let _s = session(&dir.dir(), false);
    assert!(
        !probe_dts_creates_lazy_lists(),
        "Session::new must keep .d.ts parsing eager by default"
    );
}

#[test]
fn api_opt_in_with_tsrs_lazy_dts_alone_creates_lazy_lists() {
    if !crate::isolated::in_child_with_env_cleared(
        "lazy_dts_test::api_opt_in_with_tsrs_lazy_dts_alone_creates_lazy_lists",
        &[("TSRS_LAZY_DTS", "1")],
        &["TSRS_FAST"],
    ) {
        return;
    }

    assert!(tsrs_compiler::lazy_dts_api_allowed());
    let dir = TempDir::new("lazydts_api_optin_only");
    let _s = session(&dir.dir(), false);
    assert!(
        probe_dts_creates_lazy_lists(),
        "Session::new with TSRS_LAZY_DTS=1 must enable lazy .d.ts member lists"
    );
}

#[test]
fn lazy_dts_api_semantics_source_file_symbols_and_close_projects() {
    if !crate::isolated::in_child_with_env_cleared(
        "lazy_dts_test::lazy_dts_api_semantics_source_file_symbols_and_close_projects",
        &[("TSRS_FAST", "1"), ("TSRS_LAZY_DTS", "1")],
        &[],
    ) {
        return;
    }

    let dir = TempDir::new("lazydts_api");
    let shared_dts = dir.write(
        "shared/types.d.ts",
        concat!(
            "export interface SharedUsed {
",
            "  id: number;
",
            "  label: string;
",
            "}
",
            "export interface SharedUnused {
",
            "  unusedA: boolean;
",
            "  unusedB: string[];
",
            "}
",
            "export interface HasBindError {
",
            "  dup(a: number, a: string): void;
",
            "}
",
        ),
    );
    let pkg1_dts = dir.write(
        "pkg1/local.d.ts",
        "export interface LocalOnly {
  count: number;
}
export class LocalClass {
  static version: string;
  value: number;
}
",
    );
    let _pkg1_src = dir.write(
        "pkg1/index.ts",
        "import type { SharedUsed } from '../shared/types';
import type { LocalOnly, LocalClass } from './local';
export const bad: SharedUsed = { id: 'wrong', label: 'ok' };
export const ok: LocalOnly = { count: 1 };
export const v: string = LocalClass.version;
",
    );
    let pkg1_cfg = dir.write(
        "pkg1/tsconfig.json",
        r#"{"compilerOptions":{"strict":true,"noEmit":true,"skipLibCheck":true,"noLib":true},"include":["index.ts","local.d.ts"]}"#,
    );

    let _pkg2_src = dir.write(
        "pkg2/index.ts",
        "import type { SharedUsed, SharedUnused } from '../shared/types';
export const good: SharedUsed = { id: 42, label: 'hi' };
export const also: SharedUnused = { unusedA: true, unusedB: ['x'] };
",
    );
    let pkg2_cfg = dir.write(
        "pkg2/tsconfig.json",
        r#"{"compilerOptions":{"strict":true,"noEmit":true,"skipLibCheck":true,"noLib":true},"include":["index.ts"]}"#,
    );

    // Project 3 checks declaration files (skipLibCheck: false) to ensure lazy member bind
    // diagnostics are never lost when a checked project shares ParseCache with a skipped project.
    let pkg3_cfg = dir.write(
        "pkg3/tsconfig.json",
        r#"{"compilerOptions":{"strict":true,"noEmit":true,"skipLibCheck":false,"noLib":true},"include":["index.ts"]}"#,
    );
    let _pkg3_src = dir.write(
        "pkg3/index.ts",
        "import type { SharedUsed } from '../shared/types';
export const x: SharedUsed = { id: 1, label: 'a' };
",
    );

    let s = session(&dir.dir(), false);
    assert!(probe_dts_creates_lazy_lists(), "expected lazy .d.ts to be enabled");

    // 1. Open pkg1 (skipLibCheck: true), verify semantic diagnostics force referenced .d.ts members.
    let r1 = call(&s, "createSnapshot", &format!(r#"{{"openProjects":[{}]}}"#, quote(&pkg1_cfg)));
    let snap1 = snapshot_id(&r1);
    let proj1 = project_handle_for_config(&r1, &pkg1_cfg);
    let sem1 =
        call(&s, "getSemanticDiagnostics", &format!(r#"{{"snapshot":{snap1},"project":{proj1}}}"#));
    let codes1 = diag_codes(&sem1);
    assert!(codes1.contains(&2322), "expected TS2322 on bad SharedUsed assignment, got {codes1:?}");

    // 2. Symbol table API readers (getMembersOfSymbol / getExportsOfSymbol) on lazy .d.ts classes/interfaces.
    let local_sym = call(
        &s,
        "getSymbolOfSourceFile",
        &format!(r#"{{"snapshot":{snap1},"project":{proj1},"file":{}}}"#, quote(&pkg1_dts)),
    );
    let exports = call(
        &s,
        "getExportsOfModule",
        &format!(
            r#"{{"snapshot":{snap1},"project":{proj1},"symbol":{}}}"#,
            json::marshal(get(&local_sym, "reference")).unwrap()
        ),
    );
    let class_sym = arr(&exports)
        .iter()
        .find(|sym| get(sym, "name") == &Value::String("LocalClass".into()))
        .expect("LocalClass export");
    let class_members = call(
        &s,
        "getMembersOfSymbol",
        &format!(r#"{{"symbol":{}}}"#, json::marshal(get(class_sym, "reference")).unwrap()),
    );
    let member_names: Vec<&str> = arr(&class_members)
        .iter()
        .filter_map(|sym| match get(sym, "name") {
            Value::String(name) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(member_names, vec!["value"], "expected LocalClass instance member 'value'");

    let class_exports = call(
        &s,
        "getExportsOfSymbol",
        &format!(r#"{{"symbol":{}}}"#, json::marshal(get(class_sym, "reference")).unwrap()),
    );
    let static_names: Vec<&str> = arr(&class_exports)
        .iter()
        .filter_map(|sym| match get(sym, "name") {
            Value::String(name) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        static_names,
        vec!["version", "prototype"],
        "expected LocalClass static member 'version' plus 'prototype'"
    );

    // 3. Encoding a declaration file via getSourceFile and standalone createSourceFile must force lazy lists safely.
    let sf_local = call(
        &s,
        "getSourceFile",
        &format!(r#"{{"snapshot":{snap1},"project":{proj1},"file":{}}}"#, quote(&pkg1_dts)),
    );
    assert!(!matches!(sf_local, Value::Null));
    let created_dts = call(
        &s,
        "createSourceFile",
        r#"{"fileName":"standalone.d.ts","sourceText":"export interface Created { a: number; b: string; }\n"}"#,
    );
    assert!(!matches!(created_dts, Value::Null));

    // 4. Explicit getBindDiagnostics on shared.d.ts must surface duplicate parameter TS2300.
    let bind_shared = call(
        &s,
        "getBindDiagnostics",
        &format!(r#"{{"snapshot":{snap1},"project":{proj1},"files":[{}]}}"#, quote(&shared_dts)),
    );
    let bind_codes = diag_codes(&bind_shared);
    assert!(
        bind_codes.contains(&2300),
        "expected TS2300 duplicate parameter bind diagnostic from lazy .d.ts list, got {bind_codes:?}"
    );

    // 5. Switch to pkg2, closing pkg1 and releasing snap1 (frees/poisons pkg1/local.d.ts region
    //    while keeping shared/types.d.ts alive in ParseCache).
    let r2 = call(
        &s,
        "createSnapshot",
        &format!(
            r#"{{"openProjects":[{}],"closeProjects":[{}]}}"#,
            quote(&pkg2_cfg),
            quote(&pkg1_cfg)
        ),
    );
    let snap2 = snapshot_id(&r2);
    let proj2 = project_handle_for_config(&r2, &pkg2_cfg);
    call(&s, "release", &format!(r#"{{"snapshot":{snap1}}}"#));

    let sem2 =
        call(&s, "getSemanticDiagnostics", &format!(r#"{{"snapshot":{snap2},"project":{proj2}}}"#));
    assert!(
        arr(&sem2).is_empty(),
        "expected 0 diagnostics in pkg2, got {}",
        json::marshal(&sem2).unwrap()
    );
    let sf_shared = call(
        &s,
        "getSourceFile",
        &format!(r#"{{"snapshot":{snap2},"project":{proj2},"file":{}}}"#, quote(&shared_dts)),
    );
    assert!(!matches!(sf_shared, Value::Null));

    // 6. Open pkg3 (skipLibCheck: false) closing pkg2; verify semantic diagnostics on pkg3 include
    //    TS2300 from shared/types.d.ts even though shared/types.d.ts was originally parsed lazily.
    let r3 = call(
        &s,
        "createSnapshot",
        &format!(
            r#"{{"openProjects":[{}],"closeProjects":[{}]}}"#,
            quote(&pkg3_cfg),
            quote(&pkg2_cfg)
        ),
    );
    let snap3 = snapshot_id(&r3);
    let proj3 = project_handle_for_config(&r3, &pkg3_cfg);
    call(&s, "release", &format!(r#"{{"snapshot":{snap2}}}"#));

    let sem3 =
        call(&s, "getSemanticDiagnostics", &format!(r#"{{"snapshot":{snap3},"project":{proj3}}}"#));
    let codes3 = diag_codes(&sem3);
    assert!(
        codes3.contains(&2300),
        "expected TS2300 from checked .d.ts when skipLibCheck is false, got {codes3:?}"
    );
    call(&s, "release", &format!(r#"{{"snapshot":{snap3}}}"#));
}

#[test]
fn lazy_dts_bind_diagnostics_preserve_exact_source_order() {
    if !crate::isolated::in_child_with_env_cleared(
        "lazy_dts_test::lazy_dts_bind_diagnostics_preserve_exact_source_order",
        &[("TSRS_LAZY_DTS", "1")],
        &["TSRS_FAST"],
    ) {
        return;
    }

    let dir = TempDir::new("lazydts_bind_order");
    let dts = dir.write(
        "ordered.d.ts",
        concat!(
            "export declare function before(x: number, x: string): void;
",
            "export interface FirstLazy {
",
            "  m1(a: number, a: string): void;
",
            "}
",
            "export declare function middle(y: number, y: string): void;
",
            "export interface SecondLazy {
",
            "  m2(b: number, b: string): void;
",
            "}
",
            "export declare function after(z: number, z: string): void;
",
        ),
    );
    dir.write(
        "index.ts",
        "export {};
",
    );
    let cfg = dir.write(
        "tsconfig.json",
        r#"{"compilerOptions":{"strict":true,"noEmit":true,"skipLibCheck":false,"noLib":true},"include":["index.ts","ordered.d.ts"]}"#,
    );

    let s = session(&dir.dir(), false);
    assert!(probe_dts_creates_lazy_lists());

    let r = call(&s, "createSnapshot", &format!(r#"{{"openProjects":[{}]}}"#, quote(&cfg)));
    let snap = snapshot_id(&r);
    let proj = project_handle_for_config(&r, &cfg);

    let bind = call(
        &s,
        "getBindDiagnostics",
        &format!(r#"{{"snapshot":{snap},"project":{proj},"files":[{}]}}"#, quote(&dts)),
    );
    let bind_pairs = diag_code_and_pos(&bind);
    // 5 duplicate parameter pairs -> 10 TS2300 diagnostics in strictly non-decreasing source order.
    assert_eq!(bind_pairs.len(), 10, "expected all 10 TS2300 bind diagnostics, got {bind_pairs:?}");
    assert!(bind_pairs.iter().all(|&(code, _)| code == 2300));
    assert!(
        bind_pairs.windows(2).all(|w| w[0].1 <= w[1].1),
        "bind diagnostics must be sorted in source order, got {bind_pairs:?}"
    );

    let sem = call(
        &s,
        "getSemanticDiagnostics",
        &format!(r#"{{"snapshot":{snap},"project":{proj},"files":[{}]}}"#, quote(&dts)),
    );
    let sem_pairs = diag_code_and_pos(&sem);
    assert_eq!(
        sem_pairs, bind_pairs,
        "getSemanticDiagnostics must match getBindDiagnostics order for ordered.d.ts"
    );
    call(&s, "release", &format!(r#"{{"snapshot":{snap}}}"#));
}

#[test]
fn lazy_dts_forced_members_and_diagnostics_live_in_file_region_and_free_with_it() {
    if !crate::isolated::in_child_with_env_cleared(
        "lazy_dts_test::lazy_dts_forced_members_and_diagnostics_live_in_file_region_and_free_with_it",
        &[("TSRS_LAZY_DTS", "1")],
        &["TSRS_FAST"],
    ) {
        return;
    }

    tsrs_compiler::enable_lazy_dts();

    let fs: Arc<dyn FS> = Arc::new(bundled::wrap_fs(osvfs::fs()));
    let host = new_snapshot_host(&SessionInit {
        background_ctx: tsrs_core::context::Context::background(),
        options: Arc::new(ProjectSessionOptions {
            current_directory: "/".to_string(),
            default_library_path: bundled::lib_path(),
            typings_location: String::new(),
            position_encoding: tsrs_lsproto::PositionEncodingKind::UTF8,
            watch_enabled: false,
            logging_enabled: false,
            telemetry_enabled: false,
            push_diagnostics_enabled: false,
            run_external_code: false,
            initial_workspace_roots: None,
            initial_workspace_folders: Vec::new(),
            debounce_delay: std::time::Duration::ZERO,
            checker_pool_options: tsrs_project::CheckerPoolOptions::default(),
        }),
        fs,
        client: None,
        logger: None,
        npm_executor: None,
        spawner: None,
        content_mapper_logger: None,
        parse_cache: None,
        content_mapped_parse_cache: None,
    });
    let text = concat!(
        "export interface Owned {
",
        "  a: number;
",
        "  b: string;
",
        "  dup(x: number, x: string): void;
",
        "}
",
    );
    let file_name = "/owned.d.ts";
    let opts = SourceFileParseOptions {
        file_name: file_name.to_string(),
        path: tspath::Path::new(file_name),
        ..Default::default()
    };
    let lease = host.acquire_source_file(opts, text, ScriptKind::TS);
    let file = lease.source_file();
    let file_addr = file.addr();
    let file_region = Region::containing(file_addr).expect("ParseCache file must live in a Region");

    let lazy_lists = file.lazy_lists.get();
    assert_eq!(lazy_lists.len(), 1, "expected exactly 1 lazy member list on Owned");
    assert_eq!(
        lazy_lists[0].state(),
        tsrs_ast::lazylist::DEFERRED,
        "lazy list should start DEFERRED after ParseCache bind"
    );

    let used_before = file_region.used_bytes();

    // Simulate a checker forcing the lazy list while entered in its own scratch region + diagnostic route.
    let checker_scratch = Region::new_scratch(64 << 10);
    let diag_region = Region::new_scratch(64 << 10);
    let (member_addrs, diag_addrs) = {
        let _scratch = checker_scratch.enter_scratch();
        let _route = diag_region.route_diagnostics();
        let iface = file.statements.nodes()[0];
        let members = iface.as_interface_declaration().members().nodes();
        assert_eq!(members.len(), 3, "expected 3 forced interface members");
        let diags = lazy_lists[0].bind_diagnostics();
        assert_eq!(diags.len(), 2, "expected 2 TS2300 bind diagnostics for duplicate parameter");
        (
            members.iter().map(|m| m.addr()).collect::<Vec<_>>(),
            diags.iter().map(|d| d.addr()).collect::<Vec<_>>(),
        )
    };
    drop(checker_scratch);
    drop(diag_region);

    assert!(
        file_region.used_bytes() > used_before,
        "forcing lazy list must allocate inside the owning file's Region"
    );
    for addr in &member_addrs {
        let r = Region::containing(*addr)
            .expect("forced member node must live in file Region, not thread arena");
        assert!(r.ptr_eq(&file_region), "forced member node landed in wrong Region");
    }
    for addr in &diag_addrs {
        let r = Region::containing(*addr)
            .expect("forced bind diagnostic must live in file Region, not thread arena");
        assert!(r.ptr_eq(&file_region), "forced bind diagnostic landed in wrong Region");
    }

    // Releasing the ParseCache lease drops the file Region, freeing both the file and forced data.
    drop(file_region);
    lease.release();
    assert!(
        Region::containing(file_addr).is_none(),
        "file Region must be freed on ParseCache eviction"
    );
    for addr in member_addrs.iter().chain(diag_addrs.iter()) {
        assert!(
            Region::containing(*addr).is_none(),
            "forced member/diagnostic address must be unregistered when file Region is freed"
        );
    }
}

fn run_mutated_reloads_check() {
    let dir = TempDir::new("lazydts_region");
    let cfg = dir.write(
        "tsconfig.json",
        r#"{"compilerOptions":{"strict":true,"noEmit":true,"skipLibCheck":true,"noLib":true},"include":["index.ts","lib.d.ts"]}"#,
    );
    let s = session(&dir.dir(), false);

    // Open, typecheck (forcing Big's lazy list into lib.d.ts's file region), release, and repeat
    // with mutated content so the previous file region is evicted (and poisoned when TSRS_ARENA_POISON=1).
    let mut prev_snap: Option<u64> = None;
    for i in 0..3 {
        dir.write(
            "lib.d.ts",
            &format!("export interface Big {{\n  a: string;\n  b: number;\n  v{i}: boolean;\n}}\n"),
        );
        dir.write(
            "index.ts",
            &format!(
                "import type {{ Big }} from './lib';\nexport const x: Big = {{ a: 's', b: 1, v{i}: true }};\n"
            ),
        );
        let r = call(&s, "createSnapshot", &format!(r#"{{"openProjects":[{}]}}"#, quote(&cfg)));
        let snap = snapshot_id(&r);
        let proj = project_handle_for_config(&r, &cfg);
        if let Some(p) = prev_snap.replace(snap) {
            call(&s, "release", &format!(r#"{{"snapshot":{p}}}"#));
        }
        let sem = call(
            &s,
            "getSemanticDiagnostics",
            &format!(r#"{{"snapshot":{snap},"project":{proj}}}"#),
        );
        assert!(
            arr(&sem).is_empty(),
            "round {i} unexpected diags: {}",
            json::marshal(&sem).unwrap()
        );
    }
    if let Some(p) = prev_snap {
        call(&s, "release", &format!(r#"{{"snapshot":{p}}}"#));
    }
}

#[test]
fn lazy_dts_forced_members_survive_mutated_reloads() {
    if !crate::isolated::in_child_with_env_cleared(
        "lazy_dts_test::lazy_dts_forced_members_survive_mutated_reloads",
        &[("TSRS_FAST", "1"), ("TSRS_LAZY_DTS", "1")],
        &["TSRS_ARENA_POISON"],
    ) {
        return;
    }
    run_mutated_reloads_check();
}

#[test]
fn lazy_dts_forced_members_survive_mutated_reloads_and_poison() {
    if !crate::isolated::in_child_with_env_cleared(
        "lazy_dts_test::lazy_dts_forced_members_survive_mutated_reloads_and_poison",
        &[("TSRS_FAST", "1"), ("TSRS_LAZY_DTS", "1"), ("TSRS_ARENA_POISON", "1")],
        &[],
    ) {
        return;
    }
    run_mutated_reloads_check();
}

#[test]
fn lazy_dts_api_eager_and_lazy_modes_match_diagnostics_and_source_file() {
    const ROLE: &str = "TSRS_PARITY_ROLE";
    const DIR: &str = "TSRS_PARITY_DIR";
    const OUT: &str = "TSRS_PARITY_OUT";

    if let Ok(role) = std::env::var(ROLE) {
        let root = std::env::var(DIR).unwrap();
        let out_path = std::env::var(OUT).unwrap();
        let cfg_skip = format!("{root}/skip/tsconfig.json");
        let cfg_check = format!("{root}/check/tsconfig.json");
        let dts_path = format!("{root}/shared/types.d.ts");

        let s = session(&root, false);
        let expect_lazy = role == "lazy";
        assert_eq!(
            probe_dts_creates_lazy_lists(),
            expect_lazy,
            "role={role} lazy_dts state mismatch"
        );

        let r = call(
            &s,
            "createSnapshot",
            &format!(r#"{{"openProjects":[{},{}]}}"#, quote(&cfg_skip), quote(&cfg_check)),
        );
        let snap = snapshot_id(&r);
        let p_skip = project_handle_for_config(&r, &cfg_skip);
        let p_check = project_handle_for_config(&r, &cfg_check);

        let sem_skip = diag_code_and_pos(&call(
            &s,
            "getSemanticDiagnostics",
            &format!(r#"{{"snapshot":{snap},"project":{p_skip}}}"#),
        ));
        let bind_skip = diag_code_and_pos(&call(
            &s,
            "getBindDiagnostics",
            &format!(r#"{{"snapshot":{snap},"project":{p_skip},"files":[{}]}}"#, quote(&dts_path)),
        ));
        let sem_check = diag_code_and_pos(&call(
            &s,
            "getSemanticDiagnostics",
            &format!(r#"{{"snapshot":{snap},"project":{p_check}}}"#),
        ));
        let bind_check = diag_code_and_pos(&call(
            &s,
            "getBindDiagnostics",
            &format!(r#"{{"snapshot":{snap},"project":{p_check},"files":[{}]}}"#, quote(&dts_path)),
        ));
        let sf = call(
            &s,
            "getSourceFile",
            &format!(r#"{{"snapshot":{snap},"project":{p_skip},"file":{}}}"#, quote(&dts_path)),
        );
        assert!(
            matches!(get(&sf, "data"), Value::String(encoded) if !encoded.is_empty()),
            "expected non-empty encoded getSourceFile payload, got {}",
            json::marshal(&sf).unwrap()
        );
        call(&s, "release", &format!(r#"{{"snapshot":{snap}}}"#));

        let payload = format!(
            "sem_skip={sem_skip:?}\nbind_skip={bind_skip:?}\nsem_check={sem_check:?}\nbind_check={bind_check:?}\nsf={}\n",
            json::marshal(&sf).unwrap()
        );
        std::fs::write(&out_path, payload).unwrap();
        return;
    }

    let dir = TempDir::new("lazydts_parity");
    dir.write(
        "shared/types.d.ts",
        concat!(
            "export declare function before(x: number, x: string): void;\n",
            "export interface First {\n",
            "  id: number;\n",
            "  m1(a: number, a: string): void;\n",
            "}\n",
            "export declare class Widget {\n",
            "  label: string;\n",
            "  run(v: number, v: string): boolean;\n",
            "}\n",
            "export type Box = { tag: string; dup(k: number, k: string): void };\n",
            "export declare function after(z: number, z: string): void;\n",
        ),
    );
    dir.write(
        "skip/index.ts",
        "import type { First, Widget, Box } from '../shared/types';\n\
         export const ok: First = { id: 1, m1() {} };\n\
         export declare const w: Widget;\n\
         export const bad: number = w.label;\n\
         export const b: Box = { tag: 'x', dup() {} };\n",
    );
    dir.write(
        "skip/tsconfig.json",
        r#"{"compilerOptions":{"strict":true,"noEmit":true,"skipLibCheck":true,"noLib":true},"include":["index.ts","../shared/types.d.ts"]}"#,
    );
    dir.write(
        "check/index.ts",
        "import type { First } from '../shared/types';\n\
         export const bad: First = { id: 'wrong', m1() {} };\n",
    );
    dir.write(
        "check/tsconfig.json",
        r#"{"compilerOptions":{"strict":true,"noEmit":true,"skipLibCheck":false,"noLib":true},"include":["index.ts","../shared/types.d.ts"]}"#,
    );

    let run_role = |role: &str, lazy_env: Option<&str>| -> String {
        let out_file = format!("{}/{role}.out", dir.dir());
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "lazy_dts_test::lazy_dts_api_eager_and_lazy_modes_match_diagnostics_and_source_file",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(ROLE, role)
        .env(DIR, dir.dir())
        .env(OUT, &out_file)
        .env_remove("TSRS_FAST")
        .env_remove("TSRS_LAZY_DTS");
        if let Some(val) = lazy_env {
            cmd.env("TSRS_LAZY_DTS", val);
        }
        let output = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "role={role} failed:\n{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(stdout.contains("1 passed;"), "role={role} did not run:\n{stdout}");
        std::fs::read_to_string(&out_file).unwrap()
    };

    let eager = run_role("eager", None);
    let lazy = run_role("lazy", Some("1"));
    assert!(eager.contains("(2300,"), "expected TS2300 bind diagnostics in fixture:\n{eager}");
    assert!(eager.contains("(2322,"), "expected TS2322 semantic diagnostics in fixture:\n{eager}");
    assert_eq!(eager, lazy, "default eager and opted-in TSRS_LAZY_DTS=1 --api outputs must match");
}
