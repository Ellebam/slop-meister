export interface Message {
  id: string;
  label: string;
}

export function describeMessage(item: Message): string {
  return `${item.id} ${item.label}`;
}
