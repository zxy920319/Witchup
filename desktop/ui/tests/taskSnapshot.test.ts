import { expect, it } from "vitest";
import { taskSnapshot } from "../src/taskSnapshot";

function snapshot(phases: string[], age = 0, stale = false) {
  return taskSnapshot(
    {
      lastSnapshotAt: 10000,
      stale,
      state: {
        batch: phases.map((phase) => ({ card: { phase, request: "a" } })),
      },
    } as unknown as Parameters<typeof taskSnapshot>[0],
    10000 + age,
  );
}
it("keeps unavailable, conflicting or outdated cards distinct from an empty list", () => {
  expect(snapshot([])?.size).toBe(0);
  expect(snapshot(["review", "review"])?.size).toBe(1);
  expect(snapshot(["unknown"])?.get("a")).toBe("unknown");
  expect(snapshot(["unexpected"])).toBeNull();
  expect(snapshot(["running", "review"])).toBeNull();
  expect(snapshot([], 4001)).toBeNull();
  expect(snapshot([], -1)).toBeNull();
  expect(snapshot([], 0, true)).toBeNull();
});
