export function price(items) {
  const rate = items > 10 ? 4 : 5;
  return items * rate;
}
