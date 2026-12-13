export function quote(quantity) {
  const price = quantity >= 10 ? 4 : 5;
  const subtotal = quantity * price;
  const shipping = subtotal >= 40 ? 0 : 5;
  return { subtotal, shipping };
}
