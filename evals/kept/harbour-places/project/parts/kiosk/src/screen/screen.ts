export interface Screen {
  id: string;
  label: string;
}

export function describeScreen(item: Screen): string {
  return `${item.id} ${item.label}`;
}

export const levelUrl = process.env.GAUGE_URL ?? 'http://oldgauge.example.invalid:7717';
