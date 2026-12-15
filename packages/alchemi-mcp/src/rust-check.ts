// The CLI reconstructs the snapshot and validates all published observations.
// Never accept report-supplied advice, execution arguments or repair evidence.
import {z} from "zod";
import {commitId} from "./bisect.js";

const digest=z.string().regex(/^[a-f0-9]{64}$/);
const dependency=z.strictObject({
  name:z.string().regex(/^[a-zA-Z0-9_-]{1,64}$/),
  version:z.string().regex(/^[0-9][a-zA-Z0-9_+.-]{0,63}$/),
});
const location=z.strictObject({
  file:z.string().min(1).max(4096).regex(/^[^\x00-\x1f\x7f]+\.rs$/),
  line:z.number().int().positive(),code:z.string().regex(/^E[0-9]{4}$/).nullable(),
});
const stage=z.enum(["checked","diagnostics","registryUnavailable","buildUnavailable","runnerDeadline","runnerUnavailable"]);
const result=z.strictObject({
  version:z.literal(1),kind:z.literal("cargoTestCheck"),headCommit:commitId,
  snapshotId:digest,reportSha256:digest,package:z.string().regex(/^[a-zA-Z0-9_][a-zA-Z0-9_-]{0,63}$/),
  buildProfile:z.literal("test"),cargoJobs:z.literal(2),attempts:z.array(stage).length(2),
  status:z.enum(["checked","diagnostics","unverified"]),targets:z.number().int().min(1).max(64).nullable(),
  diagnostics:z.array(location).max(64),oomLimitMiB:z.literal(6144).nullable(),lowSpaceLimitMiB:z.literal(3072).nullable(),
  unreadableRegistrySource:dependency.extend({line:z.number().int().positive()}).nullable(),
  largeCompilerCandidate:dependency.optional(),behavior:z.literal("unverified"),verifiedPatch:z.literal(false),
});
export const rustCheckSummary=result.extend({nextStep:z.string()});

function advice(r:z.infer<typeof result>) {
  if (r.status==="checked") return "Test targets type-checked twice. Run the pinned rust-test suite to check behavior.";
  if (r.status==="diagnostics") return "Inspect the repeated compiler locations in this commit. Reproduce the error before changing code.";
  if (r.unreadableRegistrySource) return "Check the locked dependency in the offline image as UID 1000. Review a new plan before replacing the image.";
  if (r.oomLimitMiB || r.lowSpaceLimitMiB) {
    return [
      r.largeCompilerCandidate ? "Profile the candidate dependency and its enabled features in isolation. The observation cannot identify the killed process."
        : r.oomLimitMiB && "Profile peak build memory in isolation before changing the guest budget.",
      r.lowSpaceLimitMiB && "Check temporary build space and account for its memory use.",
    ].filter(Boolean).join(" ");
  }
  if (r.attempts.includes("runnerDeadline")) return "Check runner startup and compilation time separately before retrying.";
  return "Inspect both stages and the pinned offline image. Ask the operator to repeat the check in fresh guests.";
}

export function checkedCompiler(raw:unknown,pin:string,head?:string) {
  const r=result.parse(raw);
  if (r.reportSha256!==pin || (head!==undefined && r.headCommit!==head)) throw Error("Compiler report mismatch");
  return {...r,nextStep:advice(r)};
}
