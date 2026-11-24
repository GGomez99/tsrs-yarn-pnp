#!/usr/bin/env node
// Serialized parity measurement for two compiler binaries on one target.
//
//   node bench/parity.mjs --go <binary> --rust <binary> --root <dir> --target <path> [--alternations 3] [--noEmit]
//
// Runs the arms one at a time, alternating which goes first, measuring wall time and peak resident
// set size with the system time(1) so the numbers come from the operating system rather than from
// either compiler. Nothing runs in parallel: the machine that hosts these measurements is
// memory-constrained, and a parallel arm would contaminate both the time and the peak.
//
// The counters this reports are wall time and peak RSS. Instructions retired are not available on
// this platform (notes/pnp-parity-perf-prior-art.md records that, and why), so a comparison here
// carries those two numbers and says so rather than implying more.
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { basename, resolve } from "node:path";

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
if (!go || !rust || !root || !target) {
    console.error("usage: parity.mjs --go <binary> --rust <binary> --root <dir> --target <path> [--alternations N]");
    process.exit(2);
}

const identity = (path) => {
    const digest = createHash("sha256").update(readFileSync(path)).digest("hex").slice(0, 16);
    const version = spawnSync(path, ["--version"], { encoding: "utf8" }).stdout?.split("\n")[0]?.trim() ?? "";
    return { path, name: basename(path), digest, version };
};

// Peak RSS and wall time come from the system's own reporting.
const measure = (binary) => {
    const started = process.hrtime.bigint();
    const run = spawnSync("/usr/bin/time", ["-l", binary, "--noEmit", "-p", target], {
        cwd: root,
        encoding: "utf8",
        maxBuffer: 256 << 20,
    });
    const wallSeconds = Number(process.hrtime.bigint() - started) / 1e9;
    const peak = /(d+)s+maximum resident set size/.exec(run.stderr ?? "");
    const diagnostics = (run.stdout ?? "").split("\n").filter((line) => line.includes("error TS")).length;
    const killed = (run.stderr ?? "").includes("terminated abnormally");
    return {
        wallSeconds,
        peakMiB: peak ? Number(peak[1]) / (1024 * 1024) : NaN,
        status: run.status,
        diagnostics,
        killed,
    };
};

const arms = [
    { label: "reference", binary: go },
    { label: "tsrs", binary: rust },
].map((arm) => ({ ...arm, identity: identity(resolve(arm.binary)) }));
if (arms[0].identity.digest === arms[1].identity.digest) {
    console.error("the two arms are the same binary; refusing to compare a file with itself");
    process.exit(2);
}
for (const arm of arms) {
    console.log(arm.label + ": " + arm.identity.name + " sha256:" + arm.identity.digest + " " + arm.identity.version);
}
console.log("target: " + target + " in " + root + ", " + alternations + " alternations, one arm at a time\n");

const results = { reference: [], tsrs: [] };
for (let round = 0; round < alternations; round++) {
    // Alternate the order so neither arm always pays for a cold page cache.
    const order = round % 2 === 0 ? arms : [...arms].reverse();
    for (const arm of order) {
        const result = measure(arm.binary);
        results[arm.label].push(result);
        console.log(
            "round " + (round + 1) + " " + arm.label.padEnd(9) +
            (result.killed
                ? " KILLED by the system after " + result.wallSeconds.toFixed(2) + "s, no number to report"
                : " wall " + result.wallSeconds.toFixed(2) + "s" +
                  " peak " + (Number.isNaN(result.peakMiB) ? "n/a" : result.peakMiB.toFixed(0) + " MiB") +
                  " exit " + result.status +
                  " errors " + result.diagnostics),
        );
    }
}

const median = (values) => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)];
console.log("\nsummary (median of " + alternations + "):");
for (const arm of arms) {
    const runs = results[arm.label].filter((run) => !run.killed);
    if (runs.length === 0) {
        console.log("  " + arm.label.padEnd(9) + " no measured runs: the system killed every one");
        continue;
    }
    console.log(
        "  " + arm.label.padEnd(9) +
        " wall " + median(runs.map((run) => run.wallSeconds)).toFixed(2) + "s" +
        " peak " + (Number.isNaN(median(runs.map((run) => run.peakMiB))) ? "n/a" : median(runs.map((run) => run.peakMiB)).toFixed(0) + " MiB") +
        " (min wall " + Math.min(...runs.map((run) => run.wallSeconds)).toFixed(2) + "s)",
    );
}
const mismatched = arms
    .map((arm) => results[arm.label].map((run) => run.diagnostics))
    .reduce((left, right) => (left.join(",") === right.join(",") ? left : null));
console.log("\ndiagnostics per run match between arms: " + (mismatched ? "yes" : "NO — inspect before drawing any conclusion"));
console.log("counters: wall time and peak RSS only; instructions retired are not available on this platform");
