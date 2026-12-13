export function price(items) {
  const fullPrice = items * 5;
  const bulkPrice = items * 4;
  return items >= 10 ? bulkPrice : fullPrice;
}
