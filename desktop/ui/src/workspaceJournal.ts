export const sources = ["sessions", "pulls", "trees"] as const;
export type Source = (typeof sources)[number];
export type JournalEvent = {
  id: string;
  token: string;
  time: number;
  project: string;
  device?: string;
  title: string;
  actor: string;
  detail?: string;
  ref: string;
  seen: number;
  commit?: string;
  prUrl?: string;
};
export type Snapshot = {
  scope: string;
  partial: boolean;
  fetchedAt: number;
  items: Record<string, any>[];
  shared?: boolean;
  events: JournalEvent[];
  markersUnavailable?: boolean;
  login?: string;
  hub?: boolean;
  notice?: string;
};
export type Snapshots = Partial<Record<Source, Snapshot>>;
export type Period = "new" | "day" | "week" | "month";
export const maskFor = (project: string, device: string) =>
  1 << (Number(!!project) + 2 * Number(!!device));
export function since(period: Period, now: Date) {
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  if (period === "week") start.setDate(start.getDate() - 6);
  if (period === "month") start.setDate(start.getDate() - 29);
  return period === "new" ? 0 : start.getTime() / 1000;
}
export function journal(
  data: Snapshots,
  project: string,
  device: string,
  period: Period,
  now: Date,
) {
  const cutoff = since(period, now),
    mask = maskFor(project, device);
  const entries = sources
    .flatMap((source) =>
      (data[source]?.events || []).flatMap((event) => {
        const location =
          event.device ||
          (source === "trees"
            ? "本机"
            : source === "pulls"
              ? "GitHub"
              : "未知设备");
        if (
          !event.time ||
          event.time < cutoff ||
          (project && project !== event.project) ||
          (device && device !== location)
        )
          return [];
        const unread = !(event.seen & mask);
        return [
          {
            ...event,
            source,
            location,
            unread,
            origins: [source],
            tokens: event.token ? [event.token] : [],
          },
        ];
      }),
    )
    .sort((a, b) => b.time - a.time || a.id.localeCompare(b.id));
  const unique = new Map<string, (typeof entries)[number]>();
  for (const entry of entries) {
    const key =
      entry.commit && /^[a-f0-9]{40,64}$/.test(entry.commit) && entry.project
        ? JSON.stringify(["commit", entry.project, entry.commit])
        : JSON.stringify([entry.source, entry.project, entry.id, entry.time]);
    const match = unique.get(key);
    if (!match) {
      unique.set(key, entry);
      continue;
    }
    if (!match.origins.includes(entry.source)) match.origins.push(entry.source);
    match.tokens.push(...entry.tokens);
    match.unread ||= entry.unread;
  }
  return [...unique.values()].filter((e) => period !== "new" || e.unread);
}
