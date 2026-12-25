export interface Shackle {
  id: string;
  label: string;
}

export function describeShackle(item: Shackle): string {
  return `${item.id} ${item.label}`;
}
