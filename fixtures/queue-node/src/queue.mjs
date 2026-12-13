export async function first(tickets) {
  return tickets.sort()[0] ?? null;
}
