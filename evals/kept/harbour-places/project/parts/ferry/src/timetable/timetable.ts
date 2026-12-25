export interface Timetable {
  id: string;
  label: string;
}

export function describeTimetable(item: Timetable): string {
  return `${item.id} ${item.label}`;
}
