export function distinctCount(ids) {
  return ids.filter((id, index) => ids.indexOf(id) === index).length;
}
