export interface Language {
  id: string;
  label: string;
}

export function describeLanguage(item: Language): string {
  return `${item.id} ${item.label}`;
}
