export interface Basket {
  id: string;
  label: string;
}

export function describeBasket(item: Basket): string {
  return `${item.id} ${item.label}`;
}
