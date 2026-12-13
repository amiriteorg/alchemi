import { z } from "zod";

const size = z.number().int().min(1).max(32768);
const time = z.number().nonnegative().max(10000);
const level = z.strictObject({
  size, samplesMs: z.array(time).length(21), medianMs: time, medianIntervalMs: z.array(time).length(2),
  p95Ms: time, madMs: time,
});
const ratio = z.number().nonnegative().max(100000);
const trial = z.strictObject({
  levels: z.array(level).length(3), growth: ratio, growthInterval: z.array(ratio).length(2),
});
export const measurement = z.strictObject({
  input: z.enum(["size", "range", "cycle"]), sizes: z.array(size).length(3),
  maxGrowth: z.number().positive().nullable(), maxP95Ms: z.number().positive().nullable(),
  warmups: z.literal(3), floorMs: z.literal(0.1),
  status: z.enum(["passed", "failed", "unverified"]),
  reason: z.enum(["withinBudget", "growth", "tail", "uncertain", "mismatch", "mutation", "unavailable", "callFailed"]),
  mutatedSizes: z.array(size).min(1).max(3).optional(),
  mismatchSizes: z.array(size).max(3), runs: z.array(trial).max(2),
});
type Measurement = z.infer<typeof measurement>;
export type Measurements = Record<string, Measurement>;

const sorted = (xs: number[]) => xs.toSorted((a, b) => a - b);
const near = (a: number, b: number) => Math.abs(a - b) <= 1e-10 * Math.max(1, Math.abs(b));
const bracket = (pair: number[], xs: number[]) => near(pair[0]!, xs[5]!) && near(pair[1]!, xs[15]!);

// Recompute the CLI's summaries before accepting timing evidence from the transport.
export function consistentMeasurement(m: Measurement): boolean {
  const { maxGrowth, maxP95Ms, reason, runs, status, mismatchSizes } = m;
  if ((!maxGrowth && !maxP95Ms) || m.sizes.some((s, i) => i > 0 && s <= m.sizes[i-1]!)) return false;
  for (const run of runs) {
    for (const [i, level] of run.levels.entries()) {
      const times = sorted(level.samplesMs);
      const deviations = sorted(times.map(x => Math.abs(x - times[10]!)));
      if (level.size !== m.sizes[i] || !near(level.medianMs, times[10]!) || !bracket(level.medianIntervalMs, times) ||
          !near(level.p95Ms, times[19]!) || !near(level.madMs, deviations[10]!)) return false;
    }
    const ratios = sorted(run.levels[2]!.samplesMs.map((x, i) =>
      x / Math.max(m.floorMs, run.levels[0]!.samplesMs[i]!)));
    if (!near(run.growth, ratios[10]!) || !bracket(run.growthInterval, ratios)) return false;
  }
  const subset = (xs:number[]) => xs.every((s, i) => m.sizes.includes(s) && (!i || s > xs[i-1]!));
  if (m.mutatedSizes || mismatchSizes.length) return runs.length < 2 && status === "failed" &&
    reason === (m.mutatedSizes ? "mutation" : "mismatch") && subset(mismatchSizes) && subset(m.mutatedSizes ?? []);
  if (runs.length < 2) return (reason === "unavailable" && status === "unverified") ||
    (reason === "callFailed" && status === "failed");
  if (maxGrowth && runs.every(r => r.growthInterval[0]! > maxGrowth)) return reason === "growth" && status === "failed";
  if (maxP95Ms && runs.every(r => r.levels[2]!.p95Ms > maxP95Ms)) return reason === "tail" && status === "failed";
  if (runs.every(r => (!maxGrowth || r.growthInterval[1]! <= maxGrowth) &&
      (!maxP95Ms || r.levels[2]!.p95Ms <= maxP95Ms))) return reason === "withinBudget" && status === "passed";
  return reason === "uncertain" && status === "unverified";
}

export function sameWorkloads(before: Measurements, after: Measurements): boolean {
  return Object.entries(before).every(([key, m]) => {
    const next = after[key];
    return next && next.input === m.input && next.maxGrowth === m.maxGrowth &&
      next.maxP95Ms === m.maxP95Ms && next.sizes.every((s, i) => s === m.sizes[i]);
  });
}

export function clearsScaling(before: Measurements, after: Measurements): boolean {
  return sameWorkloads(before, after) && Object.entries(before).every(([key, m]) =>
    m.reason !== "growth" || after[key]!.runs.every(next => m.runs.every(prior =>
      next.levels[2]!.medianIntervalMs[1]! < prior.levels[2]!.medianIntervalMs[0]!)));
}
