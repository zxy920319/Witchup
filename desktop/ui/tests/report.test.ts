// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import PatrolGrowth from "../src/PatrolGrowth.vue";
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
  expect(v.get("[data-arm]").attributes("disabled")).toBeUndefined();
  expect(v.get(".advanced").attributes("open")).toBeUndefined();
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
      hour: 0,
      alerts: true,
      limit: 110,
      delta: 3,
    },
    period: "day",
  });
  v.unmount();
});
it("uses the live patrol switch independently of real-time monitoring", async () => {
  const base = { rows: [], choices: [], plan: { alerts: false, root: null } };
  const call = vi.mocked(invoke).mockReset().mockResolvedValue(base);
  const v = mount(Report, {
    props: { compact: true, enabled: false, size: String },
  });
  const control = v.get('[role="switch"]');
  expect(call).not.toHaveBeenCalled();
  call
    .mockResolvedValueOnce(base)
    .mockResolvedValueOnce({ ...base, result: "已取消" });
  await control.trigger("click");
  await flushPromises();
  expect(call.mock.calls.map(([, args]) => args)).toEqual([
    { period: "day", action: { kind: "read" } },
    { period: "day", action: expect.objectContaining({ kind: "enable" }) },
  ]);
  expect(v.find("[data-arm]").exists()).toBe(false);
  expect(v.text()).toContain("每小时");
  expect(control.attributes("aria-checked")).toBe("false");
  expect(v.text()).toContain("已取消");
  call
    .mockResolvedValueOnce(base)
    .mockResolvedValueOnce({ ...base, plan: { alerts: true, root: null } });
  await control.trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("patrol", {
    period: "day",
    action: {
      kind: "enable",
      root: null,
      hour: 0,
      alerts: true,
      limit: 20,
      delta: 50,
    },
  });
  expect(v.emitted("refresh")).toHaveLength(2);
  await v.setProps({ enabled: true });
  expect(control.attributes("aria-checked")).toBe("true");
  call.mockRejectedValueOnce("请稍后重试");
  await control.trigger("click");
  await flushPromises();
  expect(v.text()).toContain("请稍后重试");
  expect(control.attributes("aria-checked")).toBe("true");
  await control.trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("patrol", {
    action: { kind: "stop" },
    period: "day",
  });
  await v.setProps({ enabled: false, stale: true });
  expect(control.attributes("aria-checked")).toBe("false");
  expect(control.attributes("disabled")).toBeDefined();
  v.unmount();
});
it("opens only the matching scan and shows the true catch-up interval", async () => {
  const call = vi
    .mocked(invoke)
    .mockReset()
    .mockResolvedValue([["build", 110]]);
  const scan = {
    id: 4,
    started: 260000,
    status: "complete",
    available: true,
    files: 1,
    bytes: 120,
    allocated: null,
    excluded: 0,
    links: 0,
    offline: 0,
    errors: 0,
    ranges: ["Work"],
    change: { added: 1, removed: 0, resized: 0, delta: 110 },
  };
  const v = mount(PatrolGrowth, {
    props: {
      alert: { scan: 4, previous: 1, elapsed: 259200, bytes: 110, level: 3 },
      history: [{ ...scan, id: 5 }, scan],
      size: String,
    },
  });
  expect(v.text()).toContain("72 小时");
  expect(v.text()).toContain("严重增长");
  expect(call).not.toHaveBeenCalled();
  await v.get('[title="查看目录变化"]').trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("directory_changes", { id: 4, root: "" });
  expect(v.text()).toContain("build");
  await v.setProps({ history: [] });
  expect(v.text()).toContain("明细暂不可用");
  v.unmount();
});

it("sends only explicitly selected roots, lifetime and disk overrides", async () => {
  const choices = ["First", "Second", "New"].map((label, i) => ({
    label,
    id: Array(16).fill(i + 1),
  }));
  const call = vi
    .mocked(invoke)
    .mockReset()
    .mockResolvedValue({
      choices,
      rows: [],
      plan: { roots: [], alerts: false },
    });
  const v = mount(Report, { props: { size: String } });
  await flushPromises();
  await v.get("[data-disks]").setValue(false);
  for (const root of v.findAll("[data-root]")) await root.setValue(false);
  expect(v.get("[data-arm]").attributes("disabled")).toBeDefined();
  await v.findAll("[data-root]")[0].setValue(true);
  await v.findAll("[data-root]")[1].setValue(true);
  await v.findAll("[data-threshold]")[1].setValue("0");
  await v.get("[data-persistent]").setValue(true);
  await v.get("[data-disks]").setValue(true);
  await v.get("details button").trigger("click");
  await v.get("[data-arm]").trigger("click");
  expect(call).toHaveBeenLastCalledWith("patrol", {
    period: "day",
    action: expect.objectContaining({
      roots: [
        { id: choices[0].id, threshold: 30 },
        { id: choices[1].id, threshold: 0 },
      ],
      persistent: true,
      volumes: [{ letter: "C", limit: 20, rapid: 30, delta: 50 }],
    }),
  });
  v.unmount();
});
it("offers snooze and ignore only for live alerts", async () => {
  const call = vi
    .mocked(invoke)
    .mockReset()
    .mockResolvedValue({
      choices: [],
      rows: [],
      plan: { roots: [], alerts: true },
    });
  const v = mount(Report, { props: { size: String, hasAlert: true } });
  await flushPromises();
  await v.findAll(".ops button")[0].trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("patrol", {
    period: "day",
    action: { kind: "later" },
  });
  await v.findAll(".ops button")[1].trigger("click");
  expect(call).toHaveBeenLastCalledWith("patrol", {
    period: "day",
    action: { kind: "ignore" },
  });
  await v.setProps({ snoozed: true });
  expect(v.find(".ops").exists()).toBe(false);
  v.unmount();
});
it("suggests the parent once and keeps recurrence opt-in", async () => {
  const choices = ["D:/Work", "D:/Work/cache", "D:/Other"].map((label, i) => ({
    label: label.replaceAll("/", "\\"),
    id: Array(16).fill(i + 1),
  }));
  const call = vi
    .mocked(invoke)
    .mockReset()
    .mockResolvedValue({
      choices,
      rows: [],
      plan: { roots: [], alerts: false },
    });
  const v = mount(Report, { props: { compact: true, size: String } });
  await v.get("[role=switch]").trigger("click");
  await flushPromises();
  const request = call.mock.calls.at(-1)?.[1] as {
    action: { persistent?: boolean; roots: { id: number[] }[] };
  };
  expect(request.action.persistent).toBeFalsy();
  expect(request.action.roots.map((r) => r.id)).toEqual([
    choices[0].id,
    choices[2].id,
  ]);
  v.unmount();
});

it("does not start after navigation, a stale snapshot or a failed read", async () => {
  for (const mode of ["unmount", "stale", "error"]) {
    const call = vi.mocked(invoke).mockReset();
    let finish!: (data: unknown) => void;
    call.mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve;
      }),
    );
    const view = mount(Report, { props: { compact: true, size: String } });
    const control = view.get("[role=switch]");
    await control.trigger("click");
    expect(control.attributes("disabled")).toBeDefined();
    await control.trigger("click");
    if (mode === "unmount") view.unmount();
    if (mode === "stale") await view.setProps({ stale: true });
    finish(
      mode === "error"
        ? Promise.reject("读取失败")
        : { choices: [], rows: [], plan: { alerts: false } },
    );
    await flushPromises();
    expect(call).toHaveBeenCalledTimes(1);
    if (mode === "error") expect(view.text()).toContain("读取失败");
    if (mode !== "unmount") view.unmount();
  }
});
