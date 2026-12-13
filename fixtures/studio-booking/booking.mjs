const hours = document.querySelector("input");
const total = document.querySelector("output");

document.querySelector("form").addEventListener("submit", event => {
  event.preventDefault();
  total.value = "$" + 24 * Number(hours.defaultValue);
});
