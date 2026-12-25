export interface Route {
  id: string;
  label: string;
}

export function describeRoute(item: Route): string {
  return `${item.id} ${item.label}`;
}
