export function fee(items) {
  return items > 4 ? 0 : 5;
}

export async function handler(req, res) {
  res.setHeader("Content-Type", "application/json");
  if (req.method === "GET" && req.url === "/zones/north?unit=items") {
    return res.end(JSON.stringify({ minimum: 4 }));
  }
  if (req.method !== "POST" || req.url !== "/quote") return res.writeHead(404).end();
  let payload = "";
  for await (const chunk of req) payload += chunk;
  const { items } = JSON.parse(payload);
  if (items < 1) return res.writeHead(422).end(JSON.stringify({ error: "empty" }));
  res.end(JSON.stringify({ shipping: fee(items) }));
}
