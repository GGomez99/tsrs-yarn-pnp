// Tests that measure the process's RSS or its compressed-pointer range run alone in a fresh process of this test
// binary.

use std::process::Command;

const CHILD: &str = "TSRS_ISOLATED_TEST";

/// Returns whether the caller should run its body. In the child process it returns true; otherwise it runs `test`
/// (its full name, as `--exact` takes it) alone in a child process, asserts that it passed and returns false.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn in_child(test: &str) -> bool {
    in_child_with_env(test, &[])
}

/// `in_child`, with `env` set in the child process.
#[cfg(unix)]
pub fn in_child_with_env(test: &str, env: &[(&str, &str)]) -> bool {
    in_child_with_env_cleared(test, env, &[])
}

/// `in_child`, removing `remove` and setting `env` in the child process.
pub fn in_child_with_env_cleared(test: &str, env: &[(&str, &str)], remove: &[&str]) -> bool {
    if std::env::var_os(CHILD).is_some_and(|name| name == test) {
        return true;
    }
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", test, "--nocapture", "--test-threads=1"]).env(CHILD, test);
    for &key in remove {
        cmd.env_remove(key);
    }
    let output = cmd.envs(env.iter().copied()).output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}{}", String::from_utf8_lossy(&output.stderr));
    assert!(stdout.contains("1 passed;"), "the child must run the isolated case:\n{stdout}");
    false
}
