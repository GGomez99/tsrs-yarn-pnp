use std::sync::Arc;

use tsrs_core::context::Context;
use tsrs_lsproto as lsproto;
use tsrs_pnp::pnp::init_pnp_api;
use tsrs_project::Session;
use tsrs_project::new_session;

use crate::projecttestutil;

fn uri(s: &str) -> lsproto::DocumentUri {
    lsproto::DocumentUri(s.to_string())
}

fn ctx() -> Context {
    Context::background()
}

/// The loader script a Yarn install writes: the serialized state is a JavaScript string literal, so
/// the payload's quotes are escaped the way Yarn escapes them.
fn script(payload: &str) -> String {
    format!("const RAW_RUNTIME_STATE = '{}';", payload.replace('"', "\\\""))
}

/// A manifest that puts `pkg` at `package_location` and an `@types` package beside it.
fn payload(package_location: &str) -> String {
    format!(
        r#"{{"dependencyTreeRoots": [{{"name": "project", "reference": "workspace:."}}],
  "enableTopLevelFallback": false,
  "fallbackPool": [],
  "fallbackExclusionList": [],
  "packageRegistryData": [
    ["", [["", {{"packageLocation": "./", "packageDependencies": [["pkg", "npm:1.0.0"], ["@types/dep", "npm:1.0.0"]], "linkType": "SOFT"}}]]],
    ["pkg", [["npm:1.0.0", {{"packageLocation": "{package_location}", "packageDependencies": [], "linkType": "HARD"}}]]],
    ["@types/dep", [["npm:1.0.0", {{"packageLocation": "./cache/types/@types/dep/", "packageDependencies": [], "linkType": "HARD"}}]]]
  ]}}"#
    )
}

const SOURCE: &str = "/src/index.ts";
const SOURCE_CONTENT: &str = "import { value } from 'pkg';\nexport const x: number = value;\n";
const FIRST_DECLARATION: &str = "/first/index.d.ts";
const SECOND_DECLARATION: &str = "/second/index.d.ts";
/// The type root is the directory the package sits in, so the directive `dep` is looked up as
/// `<root>/dep` — the shape Yarn installs an `@types` package in.
const TYPES_DECLARATION: &str = "/cache/types/@types/dep/index.d.ts";

fn files(package_location: &str) -> Vec<(&'static str, String)> {
    vec![
        ("/.pnp.cjs", script(&payload(package_location))),
        (
            "/tsconfig.json",
            r#"{"files": ["/src/index.ts"], "compilerOptions": {"moduleResolution": "node10", "types": ["*"]}}"#
                .to_string(),
        ),
        (SOURCE, SOURCE_CONTENT.to_string()),
        ("/first/package.json", r#"{"name": "pkg", "types": "index.d.ts"}"#.to_string()),
        (FIRST_DECLARATION, "export declare const value: number;\n".to_string()),
        ("/second/package.json", r#"{"name": "pkg", "types": "index.d.ts"}"#.to_string()),
        (SECOND_DECLARATION, "export declare const value: string;\n".to_string()),
        (
            "/cache/types/@types/dep/package.json",
            r#"{"name": "@types/dep", "types": "index.d.ts"}"#.to_string(),
        ),
        (TYPES_DECLARATION, "declare const dep: number;\n".to_string()),
    ]
}

fn program_has(session: &Arc<Session>, path: &str) -> bool {
    let service = session.get_language_service(&ctx(), &uri("file:///src/index.ts")).unwrap();
    service.get_program().get_source_file(path).is_some()
}

#[test]
fn a_rewritten_manifest_refreshes_locations_and_type_roots() {
    let initial = files("./first/");
    let borrowed: Vec<(&str, &str)> =
        initial.iter().map(|(name, content)| (*name, content.as_str())).collect();
    let (mut init, utils) = projecttestutil::get_session_init_options(&borrowed, None);
    // The session resolves through the manifest it can read now.
    init.pnp_api = init_pnp_api(Arc::clone(&init.fs), "/").map(Arc::new);
    assert!(init.pnp_api.is_some(), "the manifest was not found");
    let session = new_session(&init);

    session.did_open_file(
        &ctx(),
        uri("file:///src/index.ts"),
        1,
        SOURCE_CONTENT.to_string(),
        lsproto::LanguageKind::TYPE_SCRIPT,
    );

    assert!(program_has(&session, FIRST_DECLARATION), "the package did not resolve");
    // The language service host answers with the snapshot's manifest, which the auto-import and
    // source-definition resolvers read.
    assert!(
        tsrs_ls::Host::pnp_api(&*session.snapshot()).is_some(),
        "the snapshot did not carry the manifest"
    );
    assert!(!program_has(&session, SECOND_DECLARATION));
    // The manifest's type roots reach the program through the automatic type directives.
    assert!(program_has(&session, TYPES_DECLARATION), "the type root did not resolve");

    // The install is replaced on disk, and the client reports the manifest change.
    utils.fs().write_file("/.pnp.cjs", &script(&payload("./second/"))).unwrap();
    session.did_change_watched_files(
        &ctx(),
        &[lsproto::FileEvent {
            type_: lsproto::FileChangeType::CHANGED,
            uri: uri("file:///.pnp.cjs"),
        }],
    );
    // Opening another project file flushes the queued change.
    session.did_open_file(
        &ctx(),
        uri("file:///src/other.ts"),
        1,
        "export {};".to_string(),
        lsproto::LanguageKind::TYPE_SCRIPT,
    );

    assert!(program_has(&session, SECOND_DECLARATION), "the new location did not resolve");
    assert!(
        !program_has(&session, FIRST_DECLARATION),
        "the program kept the location of the replaced install"
    );
}

#[test]
fn the_program_names_a_manifest_package_by_its_package_name() {
    // End to end: a session built on a manifest, a real program, and the specifier generation the
    // auto-import paths call. Nothing here injects the manifest into a mock host.
    let files = files("./first/");
    let borrowed: Vec<(&str, &str)> =
        files.iter().map(|(name, content)| (*name, content.as_str())).collect();
    let (mut init, _utils) = projecttestutil::get_session_init_options(&borrowed, None);
    init.pnp_api = init_pnp_api(Arc::clone(&init.fs), "/").map(Arc::new);
    let session = new_session(&init);
    session.did_open_file(
        &ctx(),
        uri("file:///src/index.ts"),
        1,
        SOURCE_CONTENT.to_string(),
        lsproto::LanguageKind::TYPE_SCRIPT,
    );

    let service = session.get_language_service(&ctx(), &uri("file:///src/index.ts")).unwrap();
    let program = service.get_program();
    let importing = program.get_source_file(SOURCE).expect("the project file is in the program");
    let (specifiers, _) = tsrs_modulespecifiers::get_module_specifiers_for_file_with_info(
        importing,
        FIRST_DECLARATION,
        &tsrs_core::CompilerOptions::default(),
        program,
        &tsrs_modulespecifiers::UserPreferences::default(),
        tsrs_modulespecifiers::ModuleSpecifierOptions::default(),
        true, /*forAutoImports*/
    );
    assert_eq!(specifiers, ["pkg"], "the manifest names the package the program resolved");
}