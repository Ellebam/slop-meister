export interface Help {
  id: string;
  label: string;
}

export function describeHelp(item: Help): string {
  return `${item.id} ${item.label}`;
}
