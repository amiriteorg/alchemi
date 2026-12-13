export function loadItem(id: number) {
  return fetch(String(id));
}
export function localItem(id: number) {
  return id + 1;
}
export function middle(id: number) {
  return localItem(id);
}
export function save() { return true; }
