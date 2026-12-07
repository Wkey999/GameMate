import type { SystemActivityItem } from './protocol';

export const isSystemReceipt = (id: string) => /^(?:media-receipt-|agent-receipt-|agent-result-|mcp-receipt-|desktop-receipt-|system-)/.test(id);

export function mergeSystemActivities(...lists: (SystemActivityItem[] | undefined)[]): SystemActivityItem[] {
  const unique = new Map<string, SystemActivityItem>();
  for (const list of lists) for (const item of list ?? []) if (!unique.has(item.id)) unique.set(item.id, item);
  return [...unique.values()].sort((a, b) => b.timestamp_ms - a.timestamp_ms).slice(0, 40);
}

export function activityUnread(seen: Set<string>, items: SystemActivityItem[], count: boolean): number {
  let added = 0;
  for (const item of items) if (!seen.has(item.id)) { seen.add(item.id); if (count) added++; }
  return added;
}
