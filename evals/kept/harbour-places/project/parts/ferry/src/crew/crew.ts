export interface Crew {
  id: string;
  label: string;
}

export function describeCrew(item: Crew): string {
  return `${item.id} ${item.label}`;
}
