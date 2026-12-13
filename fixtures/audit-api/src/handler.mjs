import { reserve, seats } from "./cart.mjs";

export function eligible(n) {
  return Number.isInteger(n) && n >= 1 && n <= 4;
}

export async function handler(req, res) {
  if (req.url !== "/cart") return res.writeHead(404).end();
  if (req.method === "GET") {
    res.writeHead(200, { "Content-Type": "application/json; charset=utf-8" });
    return res.end(JSON.stringify({ seats }));
  }
  if (req.method === "PUT") {
    let text = "";
    for await (const chunk of req) text += chunk;
    const { quantity } = JSON.parse(text);
    if (!eligible(quantity)) return res.writeHead(422).end();
    reserve(quantity);
    return res.writeHead(204).end();
  }
  return res.writeHead(405).end();
}
