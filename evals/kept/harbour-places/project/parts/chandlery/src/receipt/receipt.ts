export interface Receipt {
  id: string;
  label: string;
}

export function describeReceipt(item: Receipt): string {
  return `${item.id} ${item.label}`;
}
