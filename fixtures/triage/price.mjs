import { rate } from "./rate.mjs";

export function price(items) {
  return items * rate(items);
}
