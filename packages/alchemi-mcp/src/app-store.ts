import { z } from "zod";

export const usage = z.enum(["camera", "contacts", "location", "location-always", "microphone", "photos", "photos-add", "tracking"]);
export const api = z.enum(["active-keyboards", "disk-space", "file-timestamp", "system-boot-time", "user-defaults"]);
const id = z.string().regex(/^[a-f0-9]{64}$/);
const sorted = (values: string[]) => values.every((v, i) => !i || values[i - 1]! < v);
const usages = z.array(usage).max(8).refine(sorted);
const apis = z.array(api).max(5).refine(sorted);
const rule = z.enum([
  "unsigned", "ad-hoc", "missing-manifest", "debug", "identifier", "arbitrary-loads",
  "missing-reasons", "collection-details", "tracking-domains",
  ...usage.options.map(key => "usage-" + key), ...api.options.map(key => "api-" + key),
].map(key => "alchemi.app-store." + key));

export const appStoreReport = z.strictObject({
  version: z.literal(1), scope: z.literal("main-ios-app"), snapshotId: id,
  signature: z.enum(["unsigned", "ad-hoc", "embedded"]), signatureVerified: z.literal(false),
  manifest: z.boolean(), manifestRequired: z.boolean(),
  detectedUsage: usages, describedUsage: usages, requiredUsage: usages,
  detectedApis: apis, declaredApis: apis, requiredApis: apis,
  findings: z.array(z.strictObject({
    id, ruleId: rule, layer: z.literal("deterministic"), platform: z.literal("apple"),
    category: z.enum(["privacy", "security"]), severity: z.enum(["high", "medium"]),
    confidence: z.number().min(0).max(1),
    location: z.strictObject({ file: z.enum(["Info.plist", "PrivacyInfo.xcprivacy"]),
      startLine: z.literal(1), endLine: z.literal(1) }),
    title: z.string().max(128), evidence: z.string().max(512), impact: z.string().max(512),
  })).max(32),
});

export function consistentAppStore(report: z.infer<typeof appStoreReport>, code: number,
  expectedUsage: string[], expectedApis: string[], requireManifest: boolean) {
  const { findings, manifest, signature, detectedUsage, detectedApis } = report;
  const rules = new Set(findings.map(f => f.ruleId.slice("alchemi.app-store.".length)));
  const expected = new Set([...expectedUsage, ...detectedUsage]);
  if (expected.has("location-always")) expected.add("location");
  if (code !== (findings.length ? 1 : 0) || rules.size !== findings.length ||
      new Set(findings.map(f => f.id)).size !== findings.length ||
      report.requiredUsage.join() !== expectedUsage.join() || report.requiredApis.join() !== expectedApis.join() ||
      report.manifestRequired !== (requireManifest || !!expectedApis.length || !!detectedApis.length) ||
      rules.has("missing-manifest") !== (report.manifestRequired && !manifest) ||
      rules.has("unsigned") !== (signature === "unsigned") || rules.has("ad-hoc") !== (signature === "ad-hoc") ||
      (rules.has("debug") && signature === "unsigned") || (rules.has("identifier") && signature !== "embedded") ||
      (!manifest && report.declaredApis.length)) return false;
  for (const key of usage.options) {
    const missing = rules.has("usage-" + key);
    if (report.describedUsage.includes(key) ? missing : expected.has(key) && !missing) return false;
  }
  for (const key of api.options) {
    const required = expectedApis.includes(key) || detectedApis.includes(key);
    if (rules.has("api-" + key) !== (manifest && required && !report.declaredApis.includes(key))) return false;
  }
  return findings.every(f => {
    const privacy = /\.(api-[\w-]+|missing-reasons|collection-details|tracking-domains)$/.test(f.ruleId);
    return privacy ? manifest && f.location.file === "PrivacyInfo.xcprivacy" : f.location.file === "Info.plist";
  });
}
