export type Reading = {
  device: string;
  source: string;
  at_ms: number;
  ttl_ms: number;
  cpu_percent: number | null;
  total_bytes: number | null;
  available_bytes: number | null;
  process_count: number | null;
};
export type Metric = "cpu" | "memory" | "processes";
export const labels: Record<Metric, string> = {
  cpu: "CPU 使用率",
  memory: "物理内存使用率",
  processes: "系统进程数",
};
export function sampleValue(r: Reading, metric: Metric) {
  if (metric === "memory") {
    const { total_bytes: t, available_bytes: a } = r;
    return t !== null &&
      a !== null &&
      Number.isSafeInteger(t) &&
      Number.isSafeInteger(a) &&
      t > 0 &&
      a >= 0 &&
      a <= t
      ? (100 * (t - a)) / t
      : null;
  }
  if (metric === "processes")
    return r.process_count !== null &&
      Number.isSafeInteger(r.process_count) &&
      r.process_count >= 0
      ? r.process_count
      : null;
  const c = r.cpu_percent;
  return c !== null && Number.isFinite(c) && c >= 0 && c <= 100 ? c : null;
}
export function trend(rows: Reading[], metric: Metric) {
  const items = rows
    .slice()
    .reverse()
    .map((r) => ({ time: r.at_ms, value: sampleValue(r, metric) }));
  const values = items
    .flatMap((p) => (p.value === null ? [] : [p.value]))
    .sort((a, b) => a - b);
  const size = values.length;
  const peak = size ? values[size - 1] : null;
  const median = size
    ? (values[Math.floor((size - 1) / 2)] + values[Math.floor(size / 2)]) / 2
    : null;
  const max = metric === "processes" ? Math.max(1, peak ?? 0) : 100;
  const end = items.at(-1)?.time ?? 0;
  const span = Math.max(2000, end - (items[0]?.time ?? end));
  let path = "",
    last: number | undefined;
  const points = [];
  for (const point of items) {
    if (point.value === null) {
      last = undefined;
      continue;
    }
    const x = 8 + 584 * (1 - (end - point.time) / span);
    const y = 111 - (102 * point.value) / max;
    points.push({ x, y, ...point });
    path +=
      (last === undefined || point.time - last > 3500 ? "M" : "L") +
      x +
      " " +
      y +
      " ";
    last = point.time;
  }
  const latest = items.at(-1)?.value ?? null;
  const tail = items.slice(-3);
  const high =
    metric !== "processes" &&
    tail.length === 3 &&
    tail.every(
      (v, i) =>
        v.value !== null &&
        v.value >= 90 &&
        (!i || v.time - tail[i - 1].time <= 3500),
    );
  return { size, latest, median, peak, path, points, high, max };
}
type Status = { request: string; phase: string };
export function activeRequests(cards: Status[]) {
  const states = new Map<string, string>();
  for (const { request, phase } of cards) {
    if (!request) continue;
    const prior = states.get(request);
    states.set(request, prior && prior !== phase ? "unknown" : phase);
  }
  const phases = [...states.values()];
  return {
    running: phases.filter((v) => v === "running" || v === "applying").length,
    waiting: phases.filter((v) =>
      ["waiting", "review", "change_review"].includes(v),
    ).length,
    uncertain: phases.filter((v) =>
      ["unknown", "stopped_pending", "reconciling", "stopping"].includes(v),
    ).length,
  };
}
