export interface Rope {
  id: string;
  label: string;
}

export function describeRope(item: Rope): string {
  return `${item.id} ${item.label}`;
}
