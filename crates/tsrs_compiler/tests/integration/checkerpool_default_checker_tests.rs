use std::process::Command;
use std::sync::Arc;

use tsrs_compiler::checkerpool::{
    CheckerPoolImpl, default_checkers_for_parallelism, fast_build_builders, fast_build_checkers,
};
use tsrs_compiler::{ProgramOptions, checker_count_upper_bound, new_compiler_host, new_program, worker_pool};
use tsrs_core::{CompilerOptions, P, Tristate};
use tsrs_tsoptions::{self as tsoptions, ParseConfigHost};
use tsrs_vfs::{FS, vfstest};

const CHILD_ENV: &str = "TSRS_ISOLATED_CHECKERPOOL_TEST";

fn in_child_with_env(test: &str, envs: &[(&str, &str)]) -> bool {
    if std::env::var_os(CHILD_ENV).is_some_and(|name| name == test) {
        return true;
    }
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(CHILD_ENV, test)
        .env_remove("TSRS_FAST")
        .env_remove("TSRS_CHECKERS")
        .env_remove("TSRS_WORKERS")
        .env_remove("RAYON_NUM_THREADS");
    for &(k, v) in envs {
        cmd.env(k, v);
    }
    let output = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}{}", String::from_utf8_lossy(&output.stderr));
    assert!(stdout.contains("1 passed;"), "the child must run the isolated case:\n{stdout}");
    false
}

struct ParseConfigHostImpl {
    fs: Arc<dyn FS>,
}

impl ParseConfigHost for ParseConfigHostImpl {
    fn fs(&self) -> &dyn FS {
        &*self.fs
    }
    fn get_current_directory(&self) -> &'static str {
        "/"
    }
}

fn program_with_files(count: usize, explicit_checkers: Option<i64>, single_threaded: bool) -> &'static tsrs_compiler::Program {
    let mut files: Vec<(String, vfstest::MapFile)> = Vec::with_capacity(count + 1);
    let mut file_names = Vec::with_capacity(count);
    for i in 0..count {
        let name = format!("f{i}.ts");
        files.push((format!("/src/{name}"), vfstest::MapFile::from(format!("export const v{i}: number = {i};"))));
        file_names.push(format!("\"{name}\""));
    }
    files.push((
        "/src/tsconfig.json".to_string(),
        vfstest::MapFile::from(format!(
            r#"{{"compilerOptions":{{"noLib":true}},"files":[{}]}}"#,
            file_names.join(",")
        )),
    ));
    let fs: Arc<dyn FS> = Arc::new(vfstest::from_map(files, true));
    let config_host: &'static ParseConfigHostImpl =
        Box::leak(Box::new(ParseConfigHostImpl { fs: Arc::clone(&fs) }));
    let extend = CompilerOptions {
        checkers: explicit_checkers,
        single_threaded: if single_threaded { Tristate::True } else { Tristate::Unknown },
        ..Default::default()
    };
    let (config, diagnostics) = tsoptions::get_parsed_command_line_of_config_file(
        "/src/tsconfig.json",
        Some(&extend),
        None,
        config_host,
        None,
    );
    assert_eq!(diagnostics, [] as [tsrs_core::P<tsrs_ast::Diagnostic>; 0]);
    let config = config.unwrap();
    let mut opts = ProgramOptions::new(
        P::new(config),
        new_compiler_host("/", fs, "", None, None, None),
    );
    if single_threaded {
        opts.single_threaded = Tristate::True;
    }
    new_program(&tsrs_compiler::Context::background(), opts).unwrap()
}

/// The default is every core up to 16, half the cores above that, never below Go's 4 or above 32: a 17-33 core
/// machine keeps 16 (half its cores rounds below the small-machine count), 34 cores get 17, 64 or more get 32.
#[test]
fn every_core_up_to_sixteen_then_half_the_cores() {
    let table = [
        (1, 4),
        (2, 4),
        (4, 4),
        (6, 6),
        (8, 8),
        (9, 9),
        (12, 12),
        (16, 16),
        (18, 16),
        (32, 16),
        (33, 16),
        (34, 17),
        (48, 24),
        (64, 32),
        (128, 32),
    ];
    for (cores, checkers) in table {
        assert_eq!(default_checkers_for_parallelism(cores), checkers, "{cores} cores");
    }
}

/// `-b --fast` builds a project per core up to 8, then a quarter of the cores, never fewer than Go's 4 or more
/// than 16.
#[test]
fn fast_build_runs_a_builder_per_core_up_to_eight_then_a_quarter_of_the_cores() {
    let table =
        [(1, 4), (2, 4), (4, 4), (6, 6), (8, 8), (16, 8), (32, 8), (48, 12), (64, 16), (128, 16)];
    for (cores, builders) in table {
        assert_eq!(fast_build_builders(cores), builders, "{cores} cores");
    }
}

/// A project of a `-b --fast` build gets a checker per 8 cores, from 1 to Go's 4, and one more per 32 checked files
/// up to what a program checked alone gets: small projects share the cores with the other builders, and a large one,
/// which the projects after it wait for, is not held to their count.
#[test]
fn fast_build_checkers_follow_the_cores_and_the_project_size() {
    // (cores, checked files, checkers)
    let table = [
        (4, 30, 1),
        (8, 30, 1),
        (16, 30, 2),
        (32, 30, 4),
        (64, 30, 4),
        (4, 250, 4),
        (8, 250, 7),
        (32, 250, 7),
        (8, 1500, 8),
        (16, 1500, 16),
        (32, 1500, 16),
        (64, 1500, 32),
    ];
    for (cores, files, checkers) in table {
        assert_eq!(fast_build_checkers(cores, files), checkers, "{cores} cores, {files} files");
    }
    // The default builders, each checking a small project, use every core.
    for cores in [8, 16, 24, 32, 48, 64] {
        assert_eq!(
            fast_build_builders(cores) * fast_build_checkers(cores, 1),
            cores,
            "{cores} cores"
        );
    }
}

#[test]
fn tsrs_checkers_overrides_default_and_fast_mode() {
    if !in_child_with_env(
        "checkerpool_default_checker_tests::tsrs_checkers_overrides_default_and_fast_mode",
        &[("TSRS_FAST", "1"), ("TSRS_CHECKERS", "2")],
    ) {
        return;
    }
    assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), false), 2);
    let program = program_with_files(10, None, false);
    assert_eq!(CheckerPoolImpl::new(program, None).checker_count(), 2);

    let explicit_opts = CompilerOptions { checkers: Some(5), ..Default::default() };
    assert_eq!(checker_count_upper_bound(&explicit_opts, false), 5);
    let explicit_program = program_with_files(10, Some(5), false);
    assert_eq!(CheckerPoolImpl::new(explicit_program, None).checker_count(), 5);

    assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), true), 1);
    let single_program = program_with_files(10, None, true);
    assert_eq!(CheckerPoolImpl::new(single_program, None).checker_count(), 1);
}

#[test]
fn tsrs_checkers_one_is_not_raised_to_go_default() {
    if !in_child_with_env(
        "checkerpool_default_checker_tests::tsrs_checkers_one_is_not_raised_to_go_default",
        &[("TSRS_FAST", "1"), ("TSRS_CHECKERS", "1")],
    ) {
        return;
    }
    assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), false), 1);
    let program = program_with_files(10, None, false);
    assert_eq!(CheckerPoolImpl::new(program, None).checker_count(), 1);
}

#[test]
fn tsrs_workers_caps_worker_pool_and_fast_default_checkers() {
    if !in_child_with_env(
        "checkerpool_default_checker_tests::tsrs_workers_caps_worker_pool_and_fast_default_checkers",
        &[("TSRS_FAST", "1"), ("TSRS_WORKERS", "4"), ("RAYON_NUM_THREADS", "12")],
    ) {
        return;
    }
    assert_eq!(worker_pool().current_num_threads(), 4);
    assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), false), 4);
}

#[test]
fn rayon_num_threads_used_when_tsrs_workers_invalid() {
    if !in_child_with_env(
        "checkerpool_default_checker_tests::rayon_num_threads_used_when_tsrs_workers_invalid",
        &[("TSRS_FAST", "1"), ("TSRS_WORKERS", "0"), ("RAYON_NUM_THREADS", "6")],
    ) {
        return;
    }
    assert_eq!(worker_pool().current_num_threads(), 6);
    assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), false), 6);
}

#[test]
fn tsrs_checkers_overrides_tsrs_workers_under_fast_mode() {
    if !in_child_with_env(
        "checkerpool_default_checker_tests::tsrs_checkers_overrides_tsrs_workers_under_fast_mode",
        &[("TSRS_FAST", "1"), ("TSRS_WORKERS", "6"), ("TSRS_CHECKERS", "3")],
    ) {
        return;
    }
    assert_eq!(worker_pool().current_num_threads(), 6);
    assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), false), 3);
    let program = program_with_files(10, None, false);
    assert_eq!(CheckerPoolImpl::new(program, None).checker_count(), 3);
}

#[test]
fn unset_env_vars_keep_default_mode_go_parity() {
    if !in_child_with_env(
        "checkerpool_default_checker_tests::unset_env_vars_keep_default_mode_go_parity",
        &[],
    ) {
        return;
    }
    let expected_workers =
        std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(32);
    assert_eq!(worker_pool().current_num_threads(), expected_workers);
    assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), false), 4);
    let program = program_with_files(10, None, false);
    assert_eq!(CheckerPoolImpl::new(program, None).checker_count(), 4);
}

#[test]
fn unset_env_vars_keep_fast_mode_machine_default() {
    if !in_child_with_env(
        "checkerpool_default_checker_tests::unset_env_vars_keep_fast_mode_machine_default",
        &[("TSRS_FAST", "1")],
    ) {
        return;
    }
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    assert_eq!(worker_pool().current_num_threads(), cores.min(32));
    assert_eq!(
        checker_count_upper_bound(&CompilerOptions::default(), false),
        default_checkers_for_parallelism(cores as i64) as usize
    );
}

#[test]
fn tsrs_checkers_one_in_default_mode_is_not_raised_to_go_default() {
    if !in_child_with_env(
        "checkerpool_default_checker_tests::tsrs_checkers_one_in_default_mode_is_not_raised_to_go_default",
        &[("TSRS_CHECKERS", "1")],
    ) {
        return;
    }
    assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), false), 1);
    let program = program_with_files(10, None, false);
    assert_eq!(CheckerPoolImpl::new(program, None).checker_count(), 1);
}

#[test]
fn tsrs_workers_one_under_fast_mode_keeps_go_checker_floor() {
    if !in_child_with_env(
        "checkerpool_default_checker_tests::tsrs_workers_one_under_fast_mode_keeps_go_checker_floor",
        &[("TSRS_FAST", "1"), ("TSRS_WORKERS", "1")],
    ) {
        return;
    }
    assert_eq!(worker_pool().current_num_threads(), 1);
    assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), false), 4);
    let program = program_with_files(10, None, false);
    assert_eq!(CheckerPoolImpl::new(program, None).checker_count(), 4);
}

#[test]
fn tsrs_checkers_above_cores_clamps_to_256_and_file_count() {
    if !in_child_with_env(
        "checkerpool_default_checker_tests::tsrs_checkers_above_cores_clamps_to_256_and_file_count",
        &[("TSRS_FAST", "1"), ("TSRS_CHECKERS", "512")],
    ) {
        return;
    }
    assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), false), 256);
    let program = program_with_files(10, None, false);
    assert_eq!(CheckerPoolImpl::new(program, None).checker_count(), 10);
}

#[test]
fn tsrs_workers_above_cores_sets_pool_directly_and_clamps_fast_checkers() {
    let target =
        std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(32) + 2;
    let target_str = target.to_string();
    if !in_child_with_env(
        "checkerpool_default_checker_tests::tsrs_workers_above_cores_sets_pool_directly_and_clamps_fast_checkers",
        &[("TSRS_FAST", "1"), ("TSRS_WORKERS", &target_str)],
    ) {
        return;
    }
    assert_eq!(worker_pool().current_num_threads(), target);
    assert_eq!(
        checker_count_upper_bound(&CompilerOptions::default(), false),
        default_checkers_for_parallelism(target as i64) as usize
    );
}

#[test]
fn tsrs_workers_huge_clamps_fast_checkers_without_wrap() {
    if !in_child_with_env(
        "checkerpool_default_checker_tests::tsrs_workers_huge_clamps_fast_checkers_without_wrap",
        &[("TSRS_FAST", "1"), ("TSRS_WORKERS", "18446744073709551615")],
    ) {
        return;
    }
    assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), false), 32);
}

#[test]
fn invalid_env_values_fall_back_cleanly() {
    let test = "checkerpool_default_checker_tests::invalid_env_values_fall_back_cleanly";
    if std::env::var_os(CHILD_ENV).is_some_and(|name| name == test) {
        let expected_workers =
            std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(32);
        assert_eq!(worker_pool().current_num_threads(), expected_workers);
        assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), false), 4);
        let program = program_with_files(10, None, false);
        assert_eq!(CheckerPoolImpl::new(program, None).checker_count(), 4);
        return;
    }
    for invalid in ["", "   ", "abc", "0", "-1"] {
        assert!(!in_child_with_env(
            test,
            &[
                ("TSRS_CHECKERS", invalid),
                ("TSRS_WORKERS", invalid),
                ("RAYON_NUM_THREADS", invalid),
            ],
        ));
    }
}

#[test]
fn trimmed_whitespace_env_values_are_accepted() {
    if !in_child_with_env(
        "checkerpool_default_checker_tests::trimmed_whitespace_env_values_are_accepted",
        &[("TSRS_FAST", "1"), ("TSRS_WORKERS", " 3 "), ("TSRS_CHECKERS", " 2 ")],
    ) {
        return;
    }
    assert_eq!(worker_pool().current_num_threads(), 3);
    assert_eq!(checker_count_upper_bound(&CompilerOptions::default(), false), 2);
    let program = program_with_files(10, None, false);
    assert_eq!(CheckerPoolImpl::new(program, None).checker_count(), 2);
}
