import { loadItem, localItem, middle, save } from "./logic.ts";
export function list(ids: number[]) {
  for (const id of ids) loadItem(id);
}
export function total(id: number) {
  return middle(id);
}
export function register(router, authorize) {
  router.post("/PRIVATE_ROUTE", save);
  router.post("/PRIVATE_CONTROL", authorize, save);
}
export function controls(ids: number[]) {
  for (const id of ids) localItem(id);
  loadItem(1);
  return middle(42);
}
export function transform(id: number) {
  return middle(id + 1);
}
export function withDefault(id: number = 1) {
  return middle(id);
}
