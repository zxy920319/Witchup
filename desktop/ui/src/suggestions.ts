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
  "skill_roots",
  "projects",
  "models",
  "agents",
  "mcp",
  "plugins",
  "cache",
];
// Curate tools separately so thousands of generated plugins cannot bury repositories.
const highlights = new Map([
  ["models", 10],
  ["agents", 5],
  ["plugins", 3],
  ["mcp", 3],
  ["cache", 3],
]);
const noise =
  /\\(windows|program files( \(x86\))?|programdata|samples|examples|testdata|fixtures|__pycache__|site-packages|node_modules|\.git|target|dist|\.venv|vendor|\.sites-checkout|\.chrome[^\\]*profile|extensions|chrome|\.worktrees|worktrees|tmp|temp|\.cache|\.cargo|\.npm|\.pnpm-store|\$recycle\.bin|system volume information)(\\|$)/i;
export function suggest(rows: Candidate[], saved: (string | null)[]) {
  const known = saved.filter((p): p is string => !!p).map(key);
  const candidates = rows
    .filter(
      (r) =>
        priority.includes(r.kind) &&
        !r.marker.includes("受保护") &&
        (r.kind !== "projects" || r.marker.startsWith("Git ")) &&
        /^[a-z]:\\[^\\]+/i.test(r.path) &&
        !noise.test(r.path) &&
        !(
          r.kind !== "projects" &&
          r.kind !== "skill_roots" &&
          /\\(skills|steamapps|marketplaces|\.workbuddy|\.codebuddy|\.pytest_cache|\.ruff_cache)(\\|$)/i.test(
            r.path,
          )
        ) &&
        !(
          ["plugins", "mcp"].includes(r.kind) &&
          /\\(appdata|cache|caches)(\\|$)/i.test(r.path)
        ) &&
        !(
          r.kind === "projects" &&
          /\\(appdata|cache|caches|build|\.gradle|\.nuget)(\\|$)/i.test(r.path)
        ),
    )
    .sort(
      (a, b) =>
        priority.indexOf(a.kind) - priority.indexOf(b.kind) ||
        (a.kind === "projects"
          ? Number(a.marker !== "Git 仓库") - Number(b.marker !== "Git 仓库") ||
            a.path.split("\\").length - b.path.split("\\").length
          : 0) ||
        b.bytes - a.bytes ||
        a.path.localeCompare(b.path),
    );
  const result: Candidate[] = [];
  const remaining = new Map(highlights);
  const selected = new Set<string>();
  const ancestors = new Set<string>();
  for (const row of candidates) {
    const left = remaining.get(row.kind);
    if (left === 0 || (left !== undefined && !row.bytes)) continue;
    const k = key(row.path);
    // A saved dependency must never suppress its enclosing repository.
    if (
      known.some(
        (p) => contains(p, k) || (row.kind !== "projects" && contains(k, p)),
      )
    )
      continue;
    const parts = k.split("\\");
    const parents = parts
      .slice(1)
      .map((_, i) => parts.slice(0, i + 1).join("\\"));
    if (
      selected.has(k) ||
      (ancestors.has(k) && row.kind !== "projects") ||
      parents.some((p) => selected.has(p))
    )
      continue;
    result.push(row);
    if (left !== undefined) remaining.set(row.kind, left - 1);
    selected.add(k);
    parents.forEach((p) => ancestors.add(p));
  }
  return result;
}
