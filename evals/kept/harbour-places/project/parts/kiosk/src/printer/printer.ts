export interface Printer {
  id: string;
  label: string;
}

export function describePrinter(item: Printer): string {
  return `${item.id} ${item.label}`;
}
