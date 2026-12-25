export interface Delay {
  id: string;
  label: string;
}

export function describeDelay(item: Delay): string {
  return `${item.id} ${item.label}`;
}

export const tideFeed = 'http://oldgauge.example.invalid:7717/feed';
