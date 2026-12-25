export interface Clock {
  id: string;
  label: string;
}

export function describeClock(item: Clock): string {
  return `${item.id} ${item.label}`;
}
