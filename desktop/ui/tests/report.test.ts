// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Report from "../src/Report.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("never arms on viewing or changing period, binds the export to the displayed scan", async () => {
  const call = vi.mocked(invoke),
    base = { rows: [], choices: [], plan: { alerts: false, root: null } };
  call
    .mockResolvedValueOnce(base)
    .mockResolvedValue({
      ...base,
      rows: [{ period: "2026-02-01", bytes: 100, delta: null, scan: 12 }],
    });
  const v = mount(Report, { props: { size: String } });
  await flushPromises();
  expect(v.text()).toContain("暂无");
  expect(v.get("[data-arm]").attributes("disabled")).toBeDefined();
  await v.get("[data-period]").setValue("month");
  await flushPromises();
  expect(v.get("meter").attributes("value")).toBe("100");
  await v.get("[data-export]").trigger("click");
  await flushPromises();
  expect(call.mock.calls.map((c) => c[1])).toEqual([
    { period: "day", action: { kind: "read" } },
    { period: "month", action: { kind: "read" } },
    { period: "month", action: { kind: "export", scan: 12 } },
  ]);
});
