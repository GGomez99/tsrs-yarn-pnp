// Tests for lazy declaration-file member list parsing in standalone --api sessions
// (TSRS_FAST=1 / TSRS_LAZY_DTS=1), including ParseCache reuse, closeProjects/release,
// getSourceFile encoding, skipLibCheck: false bind/semantic diagnostics, and TSRS_ARENA_POISON=1.

use crate::common::*;
use tsrs_core::json::{self, Value};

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

fn snapshot_id(r: &Value) -> u64 {
    match get(r, "snapshot") {
        Value::Number(n) => *n as u64,
        other => panic!("unexpected snapshot id: {other:?}"),
    }
}

fn project_id_for_config(r: &Value, cfg: &str) -> String {
    arr(get(r, "projects"))
        .iter()
        .find(|p| matches!(p, Value::Object(m) if m.get("configFileName") == Some(&Value::String(cfg.to_string()))))
        .map_or_else(
            || panic!("config {cfg} not found in {}", json::marshal(r).unwrap()),
            |p| str_of(get(p, "id")).to_string(),
        )
}

#[test]
fn lazy_dts_api_semantics_source_file_and_close_projects() {
    if !crate::isolated::in_child_with_env(
        "lazy_dts_test::lazy_dts_api_semantics_source_file_and_close_projects",
        &[("TSRS_FAST", "1"), ("TSRS_LAZY_DTS", "1")],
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

    // 1. Open pkg1 (skipLibCheck: true), verify semantic diagnostics force referenced .d.ts members.
    let r1 = call(&s, "createSnapshot", &format!(r#"{{"openProjects":[{}]}}"#, quote(&pkg1_cfg)));
    let snap1 = snapshot_id(&r1);
    let proj1 = project_id_for_config(&r1, &pkg1_cfg);
    let sem1 = call(
        &s,
        "getSemanticDiagnostics",
        &format!(r#"{{"snapshot":{snap1},"project":{}}}"#, quote(&proj1)),
    );
    let codes1 = diag_codes(&sem1);
    assert!(codes1.contains(&2322), "expected TS2322 on bad SharedUsed assignment, got {codes1:?}");

    // 2. Encoding a declaration file via getSourceFile must force lazy member lists safely.
    let sf_local = call(
        &s,
        "getSourceFile",
        &format!(
            r#"{{"snapshot":{snap1},"project":{},"file":{}}}"#,
            quote(&proj1),
            quote(&pkg1_dts)
        ),
    );
    assert!(!matches!(sf_local, Value::Null));

    // 3. Explicit getBindDiagnostics on shared.d.ts must surface duplicate parameter TS2300.
    let bind_shared = call(
        &s,
        "getBindDiagnostics",
        &format!(
            r#"{{"snapshot":{snap1},"project":{},"files":[{}]}}"#,
            quote(&proj1),
            quote(&shared_dts)
        ),
    );
    let bind_codes = diag_codes(&bind_shared);
    assert!(
        bind_codes.contains(&2300),
        "expected TS2300 duplicate parameter bind diagnostic from lazy .d.ts list, got {bind_codes:?}"
    );

    // 4. Switch to pkg2, closing pkg1 and releasing snap1 (frees/poisons pkg1/local.d.ts region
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
    let proj2 = project_id_for_config(&r2, &pkg2_cfg);
    call(&s, "release", &format!(r#"{{"snapshot":{snap1}}}"#));

    let sem2 = call(
        &s,
        "getSemanticDiagnostics",
        &format!(r#"{{"snapshot":{snap2},"project":{}}}"#, quote(&proj2)),
    );
    assert!(arr(&sem2).is_empty(), "expected 0 diagnostics in pkg2, got {}", json::marshal(&sem2).unwrap());
    let sf_shared = call(
        &s,
        "getSourceFile",
        &format!(
            r#"{{"snapshot":{snap2},"project":{},"file":{}}}"#,
            quote(&proj2),
            quote(&shared_dts)
        ),
    );
    assert!(!matches!(sf_shared, Value::Null));

    // 5. Open pkg3 (skipLibCheck: false) closing pkg2; verify semantic diagnostics on pkg3 include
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
    let proj3 = project_id_for_config(&r3, &pkg3_cfg);
    call(&s, "release", &format!(r#"{{"snapshot":{snap2}}}"#));

    let sem3 = call(
        &s,
        "getSemanticDiagnostics",
        &format!(r#"{{"snapshot":{snap3},"project":{}}}"#, quote(&proj3)),
    );
    let codes3 = diag_codes(&sem3);
    assert!(
        codes3.contains(&2300),
        "expected TS2300 from checked .d.ts when skipLibCheck is false, got {codes3:?}"
    );
    call(&s, "release", &format!(r#"{{"snapshot":{snap3}}}"#));
}

#[test]
fn lazy_dts_forced_members_survive_mutated_reloads_and_poison() {
    if !crate::isolated::in_child_with_env(
        "lazy_dts_test::lazy_dts_forced_members_survive_mutated_reloads_and_poison",
        &[("TSRS_FAST", "1"), ("TSRS_LAZY_DTS", "1")],
    ) {
        return;
    }

    let dir = TempDir::new("lazydts_region");
    let cfg = dir.write(
        "tsconfig.json",
        r#"{"compilerOptions":{"strict":true,"noEmit":true,"skipLibCheck":true,"noLib":true},"include":["index.ts","lib.d.ts"]}"#,
    );
    let s = session(&dir.dir(), false);

    // Open, typecheck (forcing Big's lazy list into lib.d.ts's file region), release, and repeat
    // with mutated content so the previous file region is evicted and poisoned under TSRS_ARENA_POISON=1.
    let mut prev_snap: Option<u64> = None;
    for i in 0..3 {
        dir.write(
            "lib.d.ts",
            &format!("export interface Big {{
  a: string;
  b: number;
  v{i}: boolean;
}}
"),
        );
        dir.write(
            "index.ts",
            &format!(
                "import type {{ Big }} from './lib';
export const x: Big = {{ a: 's', b: 1, v{i}: true }};
"
            ),
        );
        let r = call(&s, "createSnapshot", &format!(r#"{{"openProjects":[{}]}}"#, quote(&cfg)));
        let snap = snapshot_id(&r);
        let proj = project_id_for_config(&r, &cfg);
        if let Some(p) = prev_snap.replace(snap) {
            call(&s, "release", &format!(r#"{{"snapshot":{p}}}"#));
        }
        let sem = call(
            &s,
            "getSemanticDiagnostics",
            &format!(r#"{{"snapshot":{snap},"project":{}}}"#, quote(&proj)),
        );
        assert!(arr(&sem).is_empty(), "round {i} unexpected diags: {}", json::marshal(&sem).unwrap());
    }
    if let Some(p) = prev_snap {
        call(&s, "release", &format!(r#"{{"snapshot":{p}}}"#));
    }
}
