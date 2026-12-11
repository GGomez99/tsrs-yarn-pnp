#!/usr/bin/env node
// Serialized parity measurement for compiler binaries on one target.
//
//   node bench/parity.mjs --go <binary> --rust <binary> [--base <binary>] --root <dir> --target <path>
//                         [--alternations 3] [--sample-ms 25] [--sample]
//
// --base adds a third arm, an earlier tsrs build, so a before/after and the comparison with the
// reference share one session's machine conditions. Runs the arms one at a time after one
// unmeasured warm-up per arm, rotating which arm goes first each round.
//
// On macOS each run goes through /usr/bin/time -l, which reports the kernel's exact maximum
// resident set size and the instructions the process retired. (The kills once blamed on that
// wrapper were the private checkout's SDK-directory anomaly, notes/lsp-daemon-readiness.md; copies
// of the same binaries run under it elsewhere.) Elsewhere, or with --sample, the harness samples the
// running process's RSS instead, which can miss a spike shorter than the interval; every peak it
// prints says which of the two it is.
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const args = process.argv.slice(2);
const option = (name, fallback) => {
    const index = args.indexOf("--" + name);
    return index === -1 ? fallback : args[index + 1];
};
const go = option("go");
const rust = option("rust");
const base = option("base");
const root = option("root");
const target = option("target");
const alternations = Number(option("alternations", "3"));
const sampleMs = Number(option("sample-ms", "25"));
const exact = !args.includes("--sample") && process.platform === "darwin" && existsSync("/usr/bin/time");
if (!go || !rust || !root || !target) {
    console.error("usage: parity.mjs --go <binary> --rust <binary> [--base <binary>] --root <dir> --target <path> [--alternations N] [--sample-ms N] [--sample]");
    process.exit(2);
}

const identity = (path) => ({
    path,
    name: basename(path),
    digest: createHash("sha256").update(readFileSync(path)).digest("hex").slice(0, 16),
    version: spawnSync(path, ["--version"], { encoding: "utf8" }).stdout?.split("\n")[0]?.trim() ?? "",
});

const measure = (binary) => new Promise((done) => {
    const started = process.hrtime.bigint();
    // A target that names a file list (@path) is compiled as those files, without a project, so a
    // workload can span packages — something a single project argument cannot express, since both
    // compilers take one project per invocation.
    const argv = target.startsWith("@")
        ? ["--noEmit", "--ignoreConfig", ...readFileSync(target.slice(1), "utf8").split("\n").filter(Boolean)]
        : ["--noEmit", "-p", target];
    const child = exact
        ? spawn("/usr/bin/time", ["-l", binary, ...argv], { cwd: root, stdio: ["ignore", "pipe", "pipe"] })
        : spawn(binary, argv, { cwd: root, stdio: ["ignore", "pipe", "pipe"] });
    let peakKib = 0;
    let stdout = "";
    let stderr = "";
    const sampler = exact ? null : setInterval(() => {
        const sample = spawnSync("ps", ["-o", "rss=", "-p", String(child.pid)], { encoding: "utf8" });
        const kib = Number(sample.stdout?.trim() ?? "0");
        if (Number.isFinite(kib) && kib > peakKib) {
            peakKib = kib;
        }
    }, sampleMs);
    child.stdout.on("data", (chunk) => { stdout += chunk; });
    child.stderr.on("data", (chunk) => { stderr += chunk; });
    child.on("close", (code, signal) => {
        if (sampler) {
            clearInterval(sampler);
        }
        const counter = (name) => {
            const match = new RegExp("(\\d+)\\s+" + name).exec(stderr);
            return match ? Number(match[1]) : NaN;
        };
        done({
            wallSeconds: Number(process.hrtime.bigint() - started) / 1e9,
            peakMiB: exact ? counter("maximum resident set size") / 1048576 : peakKib / 1024,
            instructions: exact ? counter("instructions retired") : NaN,
            status: code,
            signal,
            killed: signal !== null || stderr.includes("terminated abnormally"),
            diagnostics: stdout.split("\n").filter((line) => line.includes("error TS")).length,
            stderrTail: stderr.trim().split("\n").slice(-2).join(" | ").slice(0, 200),
        });
    });
});

const repository = fileURLToPath(new URL("..", import.meta.url));
const arms = [
    { label: "reference", binary: resolve(go) },
    ...(base ? [{ label: "base", binary: resolve(join(repository), base) }] : []),
    { label: "tsrs", binary: resolve(join(repository), rust) },
].map((arm) => ({ ...arm, identity: identity(arm.binary) }));
if (new Set(arms.map((arm) => arm.identity.digest)).size !== arms.length) {
    console.error("two arms are the same binary; refusing to compare a file with itself");
    process.exit(2);
}
for (const arm of arms) {
    console.log(arm.label + ": " + arm.identity.name + " sha256:" + arm.identity.digest + " " + arm.identity.version);
}
const peakLabel = exact ? "(exact)" : "(sampled)";
const instructions = (run) => (Number.isNaN(run.instructions) ? "" : " instr " + (run.instructions / 1e9).toFixed(2) + "G");
console.log("target: " + target + " in " + root + ", " + alternations + " alternations, one arm at a time, " +
    (exact ? "peak RSS and instructions from /usr/bin/time -l" : "RSS sampled every " + sampleMs + "ms") + "\n");

const results = Object.fromEntries(arms.map((arm) => [arm.label, []]));
// One unmeasured warm-up per arm, so a first-run effect (cold caches in either compiler) lands in
// the warm-up instead of in round one: without it, a bimodal arm hides one of its modes behind the
// median, which is what the five-alternation run of the 504-file workload exposed.
for (const arm of arms) {
    const warm = await measure(arm.binary);
    console.log(
        "warm-up " + arm.label.padEnd(9) +
        (warm.killed
            ? " KILLED by the system, no number to report"
            : " wall " + warm.wallSeconds.toFixed(2) + "s" +
              " peak " + warm.peakMiB.toFixed(0) + " MiB " + peakLabel + instructions(warm) + " (not counted)"),
    );
}
console.log("");
for (let round = 0; round < alternations; round++) {
    const order = [...arms.slice(round % arms.length), ...arms.slice(0, round % arms.length)];
    for (const arm of order) {
        const result = await measure(arm.binary);
        results[arm.label].push(result);
        console.log(
            "round " + (round + 1) + " " + arm.label.padEnd(9) +
            (result.killed
                ? " KILLED by the system (signal " + result.signal + ") after " + result.wallSeconds.toFixed(2) + "s, no number to report"
                : " wall " + result.wallSeconds.toFixed(2) + "s" +
                  " peak " + result.peakMiB.toFixed(0) + " MiB " + peakLabel + instructions(result) +
                  " exit " + result.status +
                  " errors " + result.diagnostics),
        );
    }
}

const median = (values) => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)];
console.log("\nsummary (median of the runs that were not killed):");
for (const arm of arms) {
    const runs = results[arm.label].filter((run) => !run.killed);
    if (runs.length === 0) {
        console.log("  " + arm.label.padEnd(9) + " no measured runs: the system killed every one");
        continue;
    }
    console.log(
        "  " + arm.label.padEnd(9) +
        " wall " + median(runs.map((run) => run.wallSeconds)).toFixed(2) + "s" +
        " peak " + median(runs.map((run) => run.peakMiB)).toFixed(0) + " MiB " + peakLabel +
        (exact ? " instr " + (median(runs.map((run) => run.instructions)) / 1e9).toFixed(2) + "G" : "") +
        " runs " + runs.length + "/" + results[arm.label].length,
    );
}
const counts = arms.map((arm) => results[arm.label].filter((run) => !run.killed).map((run) => run.diagnostics).join(","));
console.log("");
for (let i = 0; i < arms.length; i++) {
    for (let j = i + 1; j < arms.length; j++) {
        console.log("diagnostics per measured run " + arms[i].label + " vs " + arms[j].label + ": " +
            (counts[i] === counts[j] ? "match" : "DIFFER (" + counts[i] + " vs " + counts[j] + ") — inspect before drawing any conclusion"));
    }
}
console.log(exact
    ? "counters: wall time, exact peak RSS and instructions retired (/usr/bin/time -l)"
    : "counters: wall time and sampled peak RSS; run on macOS without --sample for exact peak RSS and instructions retired");
