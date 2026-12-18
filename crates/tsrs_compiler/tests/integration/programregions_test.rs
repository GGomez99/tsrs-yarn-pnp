use std::sync::Arc;

use tsrs_compiler::{
    ProgramOptions, ProgramRegions, free_unshared_program, new_compiler_host, new_program,
};
use tsrs_core::{CompilerOptions, P, Tristate, tspath};
use tsrs_tsoptions::new_parsed_command_line;
use tsrs_vfs::vfstest;

#[test]
fn deferred_binding_uses_program_regions() {
    for single_threaded in [Tristate::True, Tristate::False] {
        let regions = Arc::new(ProgramRegions::default());
        let config = new_parsed_command_line(
            P::new(CompilerOptions {
                no_lib: Tristate::True,
                types: Some(Vec::new()),
                ..Default::default()
            }),
            vec!["/index.ts".into()],
            Vec::new(),
            tspath::ComparePathsOptions::default(),
        );
        let host = new_compiler_host(
            "/",
            Arc::new(vfstest::from_map([("/index.ts", "export const value = 1;")], true)),
            "",
            None,
            None,
            None,
        );
        let mut options = ProgramOptions::new(P::new(config), host);
        options.single_threaded = single_threaded;
        options.regions = Some(Arc::clone(&regions));
        let program = new_program(&tsrs_compiler::Context::default(), options).unwrap();
        let file = program.get_source_file("/index.ts").unwrap();
        assert!(!file.is_bound());
        program.bind_source_files();
        let locals = file.locals().unwrap().addr();
        assert!(regions.0.lock().unwrap().values().any(|region| {
            region.chunks().iter().any(|&(start, size)| (start..start + size).contains(&locals))
        }));
        // SAFETY: this program has no shared versions or live checker handles; regions remain owned here.
        unsafe { free_unshared_program(program) };
    }
}

#[test]
fn free_program_releases_compiler_host_with_automatic_type_directives() {
    let config = new_parsed_command_line(
        P::new(CompilerOptions {
            no_lib: Tristate::True,
            // Request an automatic type directive so FileLoader resolves type directives via the host.
            types: Some(vec!["foo".to_string()]),
            ..Default::default()
        }),
        vec!["/index.ts".into()],
        Vec::new(),
        tspath::ComparePathsOptions::default(),
    );
    let host = new_compiler_host(
        "/",
        Arc::new(vfstest::from_map(
            [
                ("/index.ts", "export const value = 1;"),
                ("/node_modules/@types/foo/index.d.ts", "declare const foo: number;"),
            ],
            true,
        )),
        "",
        None,
        None,
        None,
    );
    let weak_host = Arc::downgrade(&host);
    let program = new_program(&tsrs_compiler::Context::background(), ProgramOptions::new(P::new(config), host)).unwrap();
    assert!(program.get_source_file("/node_modules/@types/foo/index.d.ts").is_some());
    // SAFETY: this program has no shared versions or live checker handles.
    unsafe { free_unshared_program(program) };
    assert_eq!(
        weak_host.strong_count(),
        0,
        "CompilerHost must not be leaked after freeing the program"
    );
}
