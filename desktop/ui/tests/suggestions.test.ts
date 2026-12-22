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
    1, 3,
  ]);
  expect(suggest(rows, ["d:\\DEV\\repo"]).map((r) => r.index)).toEqual([3]);
});
it("keeps all sibling repositories after 32 saves and prefers roots over large nested tools", () => {
  const rows = Array.from({ length: 100 }, (_, i) =>
    group("D:\\projects\\r" + i, i),
  );
  rows.unshift(
    group("D:\\projects\\r0\\big", -100, "models"),
    group("D:\\projects\\r1\\nested", -50),
  );
  for (const name of [
    "vendor",
    "Extensions",
    "target",
    "node_modules",
    ".chrome-preview-profile",
    "temp",
  ])
    rows.push(group("D:\\other\\" + name + "\\dependency", 999));
  const result = suggest(rows, Array(32).fill("C:\\other"));
  expect(result).toHaveLength(100);
  expect(result.map((r) => r.index)).toEqual(
    Array.from({ length: 100 }, (_, i) => i),
  );
});

it("curates noisy categories independently and keeps every sibling repository", () => {
  const rows = Array.from({ length: 7000 }, (_, i) => ({
    ...group("D:\\tools\\plugins\\p" + i, i, "plugins", "候选目录"),
    bytes: i + 1,
  }));
  rows.push(
    ...Array.from({ length: 50 }, (_, i) => group("D:\\dev\\r" + i, i)),
  );
  const picked = suggest(rows, []);
  expect(picked.filter((r) => r.kind === "projects")).toHaveLength(50);
  expect(
    picked.filter((r) => r.kind === "plugins").map((r) => r.index),
  ).toEqual([6999, 6998, 6997]);
});

it("leaves tool-installed copies and per-package caches out of recommendations", () => {
  const rows = [
    group("C:\\Users\\me\\.workbuddy\\skills\\copy", 1, "skills", "技能说明"),
    group("D:\\project\\pkg\\__pycache__", 2, "cache", "缓存候选"),
    group(
      "D:\\SteamLibrary\\steamapps\\common\\game\\models",
      3,
      "models",
      "模型目录",
    ),
    group(
      "C:\\Users\\me\\AppData\\Local\\tool\\skills\\helper",
      4,
      "skills",
      "技能说明",
    ),
    group("D:\\personal\\skills\\mine", 5, "skills", "技能说明"),
  ];
  rows.push(group("D:\\personal\\skills\\mine\\config", 6, "mcp", "配置文件"));
  expect(suggest(rows, [])).toEqual([]);
  rows.push(group("D:\\projects\\my-skills", 7));
  expect(suggest(rows, []).map((r) => r.index)).toEqual([7]);
});

it("offers Skills parents, never the individual skills or an overlapping tool home", () => {
  const rows = [
    group("C:\\Users\\me\\.agents\\skills", 1, "skill_roots", "全局 Skills"),
    group("C:\\Users\\me\\.agents", 2, "agents", "工具目录"),
    group("C:\\Users\\me\\.agents\\skills\\one", 3, "skills", "技能说明"),
    group("C:\\Users\\me\\.codex\\skills", 4, "skill_roots", "Codex Skills"),
    group("D:\\work\\repo", 5),
    group("D:\\work\\repo\\.agents\\skills", 6, "skill_roots", "项目 Skills"),
  ];
  expect(suggest(rows, []).map((r) => r.index)).toEqual([1, 4, 6, 5]);
  expect(suggest(rows, [rows[0].path]).some((r) => r.index === 1)).toBe(false);
});
