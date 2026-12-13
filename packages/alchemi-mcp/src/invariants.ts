import { isDeepStrictEqual } from "node:util";
import { z } from "zod";

const index = z.number().int().min(1).max(16);
const position = z.number().int().min(1).max(32);
const invariant = z.strictObject({
  case: position, firstCase: position,
  rule: z.union([
    z.strictObject({ permutations: index }), z.strictObject({ reverse: index }),
    z.strictObject({ duplicateEach: index }), z.strictObject({ swap: z.tuple([index,index]) }),
  ]),
  pattern: z.array(index).min(1).max(16),
  orders: z.array(z.array(index).min(1).max(17)).min(1).max(31),
});
export const invariants = z.array(invariant).min(1).max(31);
type Group = z.infer<typeof invariant>;
type Case = { module: string; export: string; scaling?: unknown; errorCheck?: unknown; inputCheck?: unknown; maxMedianMs: number | null };

// Rebuild the positions from the equality pattern, without ever receiving argument values.
// Stop after the first extra order, even for a forged 16-element permutation request.
function ordersFor({ pattern, orders, rule }: Group): number[][] {
  const identity = pattern.map((_,i)=>i+1);
  if ("swap" in rule) {
    const [a,b] = rule.swap;
    if (a >= b || b > pattern.length || pattern[a-1] === pattern[b-1]) return [];
    identity[a-1] = b;
    identity[b-1] = a;
    return [identity];
  }
  if ("reverse" in rule) {
    return isDeepStrictEqual(pattern,[...pattern].reverse()) ? [] : [identity.reverse()];
  }
  if ("duplicateEach" in rule) {
    return identity.flatMap((n,i)=>i && pattern[i-1] === pattern[i] ? [] :
      [[...identity.slice(0,i),n,...identity.slice(i)]]);
  }
  const result: number[][] = [];
  function visit(prefix: number[], remaining: number[]) {
    if (result.length > orders.length) return;
    if (!remaining.length && !isDeepStrictEqual(prefix,identity)) result.push(prefix);
    for (const [i,n] of remaining.entries()) {
      if (remaining.findIndex(m=>pattern[m-1] === pattern[n-1]) !== i) continue;
      visit([...prefix,n],remaining.filter(m=>m!==n));
    }
  }
  visit([],identity);
  return result;
}

export function consistentInvariants(groups: Group[], cases: Case[], end: number, explicit: number): boolean {
  const patterns = new Map<string,number[]>(), seen = new Set<string>();
  let next = groups[0]?.firstCase;
  if (!next || next <= explicit || end > cases.length) return false;
  for (const g of groups) {
    const seed = cases[g.case-1];
    if (!seed || seed.errorCheck || seed.scaling || g.case > explicit || g.firstCase !== next ||
        next + g.orders.length - 1 > end || !g.orders.length ||
        g.pattern.some((v,i)=>v>i+1 || g.pattern[v-1]!==v) ||
        !isDeepStrictEqual(g.orders,ordersFor(g))) return false;
    const target = g.case + "/" + ("swap" in g.rule ? "args" : Object.values(g.rule)[0]);
    if (patterns.has(target) && !isDeepStrictEqual(patterns.get(target),g.pattern)) return false;
    patterns.set(target,g.pattern);
    for (const order of g.orders) {
      const signature = target + "/" + order.map(n=>g.pattern[n-1]).join(",");
      if (seen.has(signature)) return false;
      seen.add(signature);
      const c = cases[next++ - 1];
      if (!c || c.module !== seed.module || c.export !== seed.export || c.scaling ||
          !!c.inputCheck !== !!seed.inputCheck || c.maxMedianMs !== seed.maxMedianMs) return false;
    }
  }
  return next === end + 1;
}
