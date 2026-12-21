import { it, expect } from "vitest";
import { suggest } from "../src/suggestions";
const group = (
  path: string,
  index = 0,
  kind = "projects",
  marker = "Git 仓库",
) => ({ path, index, kind, marker, bytes: 1000 - index });
it("keeps original scan indices and skips overlaps and system trees", () => {
  const rows = [
    group("C:\\Windows\\System32"),
    group("D:\\dev\\repo", 1),
    group("D:\\dev\\repo\\nested", 2),
    group("D:\\models\\flux", 3, "models"),
    group("D:\\data\\private", 4, "agents", "受保护"),
  ];
  expect(suggest(rows, ["d:\\MODELS"]).map((r) => r.index)).toEqual([1]);
  expect(suggest(rows, ["d:\\DEV\\repo\\x"]).map((r) => r.index)).toEqual([
    3, 2,
  ]);
  expect(
    suggest(rows, ["d:\\DEV\\repo\\nested\\x"]).map((r) => r.index),
  ).toEqual([3]);
});
it("reserves slots for other categories and honors saved capacity", () => {
  const rows = Array.from({ length: 100 }, (_, i) =>
    group("D:\\projects\\r" + i, i),
  );
  rows.push(group("D:\\cache\\npm", 100, "cache"));
  expect(suggest(rows, Array(30).fill(null)).map((r) => r.index)).toEqual([
    0, 100,
  ]);
  expect(suggest(rows, Array(32).fill(null))).toEqual([]);
});
