/** The shape of a move ticket (docs/CONTRACT-PHASE2.md §8.4): 32 bytes in base64url. */
export function validTicket(text: string): boolean {
  return /^[\w-]{43}$/.test(text);
}

/** The ticket of a move link (null when malformed) and the address without it; null for any other address. */
export function ticketFrom(path: string, search: string): { ticket: string | null; address: string } | null {
  const query = new URLSearchParams(search);
  const ticket = query.get('m');
  if (!path.startsWith('/join') || ticket === null) return null;
  query.delete('m');
  const rest = query.toString();
  return { ticket: validTicket(ticket) ? ticket : null, address: rest ? `${path}?${rest}` : path };
}
