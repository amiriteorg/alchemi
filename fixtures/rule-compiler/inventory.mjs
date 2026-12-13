export function loadStock(item) {
  return fetch(item);
}

export function warehouse(items) {
  const requests = [];
  for (const item of items) requests.push(loadStock(item));
  return Promise.all(requests);
}

export function storefront(items) {
  let index = 0;
  const requests = [];
  while (index < items.length) requests.push(loadStock(items[index++]));
  return Promise.all(requests);
}

export function once(item) {
  return loadStock(item);
}
