export interface Panel {
  id: string;
  label: string;
}

export function describePanel(item: Panel): string {
  return `${item.id} ${item.label}`;
}
