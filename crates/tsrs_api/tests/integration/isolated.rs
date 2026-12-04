// Tests that measure the process's RSS run alone in a fresh process of this test binary.

use std::process::Command;

const CHILD: &str = "TSRS_ISOLATED_TEST";

/// Returns whether the caller should run its body. In the child process it returns true; otherwise it runs `test`
/// (its full name, as `--exact` takes it) alone in a child process, asserts that it passed and returns false.
#[cfg_attr(
    not(all(target_os = "linux", target_env = "gnu")),
    expect(dead_code, reason = "RSS memory tests using `in_child` only compile on Linux glibc.")
)]
pub fn in_child(test: &str) -> bool {
    in_child_with_env(test, &[])
}

/// Like `in_child`, setting extra environment variables on the isolated child process.
pub fn in_child_with_env(test: &str, envs: &[(&str, &str)]) -> bool {
    if std::env::var_os(CHILD).is_some_and(|name| name == test) {
        return true;
    }
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", test, "--nocapture", "--test-threads=1"]).env(CHILD, test);
    for &(k, v) in envs {
        cmd.env(k, v);
    }
    let output = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}{}", String::from_utf8_lossy(&output.stderr));
    assert!(stdout.contains("1 passed;"), "the child must run the isolated case:\n{stdout}");
    false
}
