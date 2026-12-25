export interface Arrow {
  id: string;
  label: string;
}

export function describeArrow(item: Arrow): string {
  return `${item.id} ${item.label}`;
}
