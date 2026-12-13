export const total = quantity => quantity * 12;

let quote;
export async function handler(req, res) {
  res.setHeader("Content-Type", "application/json");
  if (req.method === "POST") {
    let body = "";
    for await (const chunk of req) body += chunk;
    quote = { total: total(JSON.parse(body).quantity), currency: "EUR" };
    return res.writeHead(201).end(JSON.stringify({ saved: true }));
  }
  if (!quote) return res.writeHead(404).end("{}");
  res.end(JSON.stringify(quote));
}
