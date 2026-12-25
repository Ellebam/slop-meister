export interface Paint {
  id: string;
  label: string;
}

export function describePaint(item: Paint): string {
  return `${item.id} ${item.label}`;
}
