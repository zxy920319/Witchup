type Candidate = {
  kind: string;
  marker: string;
  path: string;
  index: number;
  bytes: number;
};
const key = (p: string) =>
  p.toLowerCase().replaceAll("/", "\\").replace(/\\+$/, "");
const contains = (a: string, b: string) => a === b || b.startsWith(a + "\\");
const priority = [
  "projects",
  "models",
  "agents",
  "skills",
  "cache",
  "mcp",
  "plugins",
];
export function suggest(rows: Candidate[], saved: (string | null)[]) {
  const known = saved.filter((p): p is string => !!p).map(key);
  const limit = Math.max(0, 32 - saved.length);
  const result: Candidate[] = [];
  if (!limit) return result;
  const buckets = priority.map((kind) =>
    rows
      .filter(
        (r) =>
          r.kind === kind &&
          !r.marker.includes("受保护") &&
          (kind !== "projects" || r.marker.startsWith("Git ")) &&
          /^[a-z]:\\[^\\]+\\/i.test(r.path) &&
          !/\\(windows|program files( \(x86\))?|programdata|samples|examples|testdata|fixtures|node_modules|\.git|target|dist|\.venv|\$recycle\.bin|system volume information)(\\|$)/i.test(
            r.path,
          ),
      )
      .sort((a, b) => b.bytes - a.bytes || a.path.length - b.path.length),
  );
  for (let i = 0; buckets.some((b) => i < b.length); i++) {
    for (const bucket of buckets) {
      const row = bucket[i];
      if (!row) continue;
      const k = key(row.path);
      if (known.some((p) => contains(p, k) || contains(k, p))) continue;
      result.push(row);
      known.push(k);
      if (result.length >= limit) return result;
    }
  }
  return result;
}
