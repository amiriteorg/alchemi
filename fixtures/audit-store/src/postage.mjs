export function postage(subtotal) {
  return subtotal > 50 ? 0 : 5;
}
