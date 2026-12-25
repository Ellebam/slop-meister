export interface Boarding {
  id: string;
  label: string;
}

export function describeBoarding(item: Boarding): string {
  return `${item.id} ${item.label}`;
}
