export let seats = 0;

export function reserve(quantity) {
  if (quantity < 4) seats = quantity;
}
