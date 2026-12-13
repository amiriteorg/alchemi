// Record JSON with stable object key order. Preserve array order.
export async function record() {
  const module = await import(source);
  const target = Object.hasOwn(module, key) ? module[key] : module.default?.[key];
  const result = await observe(target, input);
  return JSON.stringify(result, (_, value) => {
    if (["undefined", "function", "symbol"].includes(typeof value) ||
        (typeof value === "number" && !Number.isFinite(value))) throw Error("Invalid JSON output");
    if (value && typeof value === "object" && !Array.isArray(value)) {
      return Object.fromEntries(Object.keys(value).sort().map(k => [k, value[k]]));
    }
    return value;
  });
}
