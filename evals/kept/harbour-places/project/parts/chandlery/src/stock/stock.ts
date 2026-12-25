export interface Stock {
  id: string;
  label: string;
}

export function describeStock(item: Stock): string {
  return `${item.id} ${item.label}`;
}
