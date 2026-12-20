// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Report from "../src/Report.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("never arms on viewing or changing period, binds the export to the displayed scan", async () => {
  const call = vi.mocked(invoke),
    base = { rows: [], choices: [], plan: { alerts: false, root: null } };
  call.mockResolvedValueOnce(base).mockResolvedValue({
    ...base,
    rows: [
      { period: "2026-01-01", bytes: 100, delta: null, scan: 4 },
      {
        period: "2026-02-01",
        bytes: 5,
        delta: 1,
        scan: 6,
        days: 2,
        files: 2,
        excluded: 3,
        links: 0,
        errors: 1,
        offline: 0,
      },
    ],
  });
  const v = mount(Report, { props: { size: String } });
  await flushPromises();
  expect(v.text()).toContain("暂无");
  expect(v.get("[data-arm]").attributes("disabled")).toBeDefined();
  await v.get("[data-period]").setValue("month");
  await flushPromises();
  expect(v.get("meter").attributes("value")).toBe("100");
  expect(v.findAll("meter").map((m) => m.attributes("value"))).toEqual([
    "100",
    "5",
  ]);
  expect(v.findAll("tbody tr")[1].text()).toContain("3 / 0 / 1 / 0");
  expect(v.findAll("tbody tr")[1].text()).toContain("扫描 #6");
  await v.get("[data-export]").trigger("click");
  await flushPromises();
  expect(call.mock.calls.map((c) => c[1])).toEqual([
    { period: "day", action: { kind: "read" } },
    { period: "month", action: { kind: "read" } },
    { period: "month", action: { kind: "export", scan: 6 } },
  ]);
});
it("confirms custom disk thresholds and rejects zero", async () => {
  const call = vi
    .mocked(invoke)
    .mockReset()
    .mockResolvedValue({
      rows: [],
      choices: [],
      plan: { alerts: false, root: null },
    });
  const v = mount(Report, { props: { size: String } });
  await flushPromises();
  await v.get('[type="checkbox"]').setValue(true);
  await v.get("[data-limit]").setValue(110);
  await v.get("[data-delta]").setValue(0);
  expect(v.get("[data-arm]").attributes("disabled")).toBeDefined();
  await v.get("[data-delta]").setValue(3);
  await v.get("[data-arm]").trigger("click");
  expect(call).toHaveBeenLastCalledWith("patrol", {
    action: {
      kind: "enable",
      root: null,
      hour: 10,
      alerts: true,
      limit: 110,
      delta: 3,
    },
    period: "day",
  });
  v.unmount();
});
