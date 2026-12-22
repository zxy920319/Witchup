import { expect, it } from "vitest";
import { scanTime } from "../src/scanTime";
it("uses local calendar days, including the previous year, without seconds", () => {
  const now = new Date(2026, 0, 1, 1, 2, 3);
  const display = (d: Date) => scanTime(d.getTime() / 1000, now);
  expect(display(now)).toBe("今天 01:02");
  expect(display(new Date(2025, 11, 31, 23, 59, 45))).toBe("昨天 23:59");
  expect(display(new Date(2025, 11, 29))).toBe("2025 年 12 月 29 日");
  expect(scanTime(now.getTime() / 1000, new Date(2026, 1, 8))).toBe(
    "1 月 1 日",
  );
});
