export function distinct(visits) {
  return visits.filter((id, i) => i === 0 || id !== visits[i - 1]).length;
}
