import { total } from "./price.mjs";

const quantity = document.getElementById("quantity");
const amount = document.getElementById("amount");
document.getElementById("order").addEventListener("submit", event => {
  event.preventDefault();
  amount.value = "$" + total(Number(quantity.defaultValue));
});
