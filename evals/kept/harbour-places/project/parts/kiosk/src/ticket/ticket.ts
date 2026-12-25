export interface Ticket {
  id: string;
  label: string;
}

export function describeTicket(item: Ticket): string {
  return `${item.id} ${item.label}`;
}
