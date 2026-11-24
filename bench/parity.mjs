#!/usr/bin/env node
// Serialized parity measurement for two compiler binaries on one target.
//
//   node bench/parity.mjs --go <binary> --rust <binary> --root <dir> --target <path> [--alternations 3] [--sample-ms 25]
//
// Runs the arms one at a time, alternating which goes first, and measures wall time plus peak
// resident set size by sampling the running process. Nothing is wrapped around the compiler: an
// earlier version measured through the system's time(1) and the reference arm was killed by the
// system on every attempt, which is a property of the wrapper and the machine rather than of either
// compiler. Sampling needs no wrapper, and it is the same instrument for both arms.
//
// The counters are wall time and peak RSS. Instructions retired are not available on this platform,
// and the note that surveys the prior art says why; no comparison here implies otherwise. Peak RSS
// from sampling can miss a spike shorter than the sampling interval, so the interval is a knob and
// the number is labelled as sampled.
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const args = process.argv.slice(2);
const option = (name, fallback) => {
    const index = args.indexOf("--" + name);
    return index === -1 ? fallback : args[index + 1];
};
const go = option("go");
const rust = option("rust");
const root = option("root");
const target = option("target");
const alternations = Number(option("alternations", "3"));
const sampleMs = Number(option("sample-ms", "25"));
if (!go || !rust || !root || !target) {
    console.error("usage: parity.mjs --go <binary> --rust <binary> --root <dir> --target <path> [--alternations N] [--sample-ms N]");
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
    const child = spawn(binary, argv, { cwd: root, stdio: ["ignore", "pipe", "pipe"] });
    let peakKib = 0;
    let stdout = "";
    let stderr = "";
    const sampler = setInterval(() => {
        const sample = spawnSync("ps", ["-o", "rss=", "-p", String(child.pid)], { encoding: "utf8" });
        const kib = Number(sample.stdout?.trim() ?? "0");
        if (Number.isFinite(kib) && kib > peakKib) {
            peakKib = kib;
        }
    }, sampleMs);
    child.stdout.on("data", (chunk) => { stdout += chunk; });
    child.stderr.on("data", (chunk) => { stderr += chunk; });
    child.on("close", (code, signal) => {
        clearInterval(sampler);
        done({
            wallSeconds: Number(process.hrtime.bigint() - started) / 1e9,
            peakMiB: peakKib / 1024,
            status: code,
            signal,
            killed: signal !== null,
            diagnostics: stdout.split("\n").filter((line) => line.includes("error TS")).length,
            stderrTail: stderr.trim().split("\n").slice(-2).join(" | ").slice(0, 200),
        });
    });
});

const arms = [
    { label: "reference", binary: resolve(go) },
    { label: "tsrs", binary: resolve(join(fileURLToPath(new URL("..", import.meta.url))), rust) },
].map((arm) => ({ ...arm, identity: identity(arm.binary) }));
if (arms[0].identity.digest === arms[1].identity.digest) {
    console.error("the two arms are the same binary; refusing to compare a file with itself");
    process.exit(2);
}
for (const arm of arms) {
    console.log(arm.label + ": " + arm.identity.name + " sha256:" + arm.identity.digest + " " + arm.identity.version);
}
console.log("target: " + target + " in " + root + ", " + alternations + " alternations, one arm at a time, RSS sampled every " + sampleMs + "ms\n");

const results = { reference: [], tsrs: [] };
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
              " peak " + warm.peakMiB.toFixed(0) + " MiB (not counted)"),
    );
}
console.log("");
for (let round = 0; round < alternations; round++) {
    const order = round % 2 === 0 ? arms : [...arms].reverse();
    for (const arm of order) {
        const result = await measure(arm.binary);
        results[arm.label].push(result);
        console.log(
            "round " + (round + 1) + " " + arm.label.padEnd(9) +
            (result.killed
                ? " KILLED by the system (signal " + result.signal + ") after " + result.wallSeconds.toFixed(2) + "s, no number to report"
                : " wall " + result.wallSeconds.toFixed(2) + "s" +
                  " peak " + result.peakMiB.toFixed(0) + " MiB (sampled)" +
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
        " peak " + median(runs.map((run) => run.peakMiB)).toFixed(0) + " MiB (sampled)" +
        " runs " + runs.length + "/" + results[arm.label].length,
    );
}
const counts = arms.map((arm) => results[arm.label].filter((run) => !run.killed).map((run) => run.diagnostics).join(","));
if (counts[0] === counts[1]) {
    console.log("\ndiagnostics per measured run match between arms");
} else {
    console.log("\ndiagnostics per run DIFFER between arms — inspect before drawing any conclusion");
    for (const arm of arms) {
        for (const run of results[arm.label]) {
            if (run.stderrTail) {
                console.log("  " + arm.label + ": " + run.stderrTail);
            }
        }
    }
}
console.log("counters: wall time and sampled peak RSS only; instructions retired are not available on this platform");
