import { postage } from "./postage.mjs";

export function total(subtotal) {
  return subtotal + postage(subtotal);
}
