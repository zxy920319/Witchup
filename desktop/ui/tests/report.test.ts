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
  expect(v.find("[role=switch]").exists()).toBe(false);
  expect(v.text()).toContain("保存常用目录");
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
const empty = { rows: [], choices: [], plan: { alerts: false, roots: [] } };
const saved = { ...empty, choices: [{ label: "D:/Work" }] };
it.each([{ choices: [] }, { choices: [{ label: null }] }])(
  "disables the visible patrol switch without usable folders %j",
  async ({ choices }) => {
    vi.mocked(invoke)
      .mockReset()
      .mockResolvedValue({ ...empty, choices });
    const v = mount(Report, {
      props: { compact: true, folders: choices, size: String },
    });
    await flushPromises();
    const toggle = v.get("[role=switch]");
    expect(toggle.attributes("disabled")).toBeDefined();
    expect(v.get("#patrol-hint").text()).toContain("请先添加");
    await toggle.trigger("click");
    expect(invoke).not.toHaveBeenCalled();
    v.unmount();
  },
);
it("keeps recycling disabled until patrol is active", async () => {
  const call = vi.mocked(invoke).mockReset().mockResolvedValue(saved);
  const v = mount(Report, {
    props: {
      compact: true,
      folders: saved.choices,
      size: String,
      enabled: false,
    },
  });
  await flushPromises();
  const recycle = v.get('[aria-label="自动删除 Worktree"]');
  expect(recycle.attributes("disabled")).toBeDefined();
  expect(recycle.attributes("aria-checked")).toBe("false");
  const control = v.get("[role=switch]");
  expect(v.find("input,select,details").exists()).toBe(false);
  expect(v.text()).toContain("每小时");
  call.mockResolvedValueOnce({ ...saved, result: "已取消" });
  await control.trigger("click");
  await flushPromises();
  expect(control.attributes("aria-checked")).toBe("false");
  expect(call).toHaveBeenLastCalledWith("patrol", {
    period: "day",
    action: { kind: "enable" },
  });
  call.mockResolvedValueOnce({
    enabled: false,
    projects: [],
    rows: [],
    history: [],
  });
  await v.setProps({ enabled: true });
  await flushPromises();
  call.mockRejectedValueOnce("请稍后重试");
  await control.trigger("click");
  await flushPromises();
  expect(v.text()).toContain("请稍后重试");
  expect(control.attributes("aria-checked")).toBe("true");
  await control.trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("patrol", {
    period: "day",
    action: { kind: "stop" },
  });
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

it("allows stopping an older disk-only plan without offering to enable one", async () => {
  const call = vi
    .mocked(invoke)
    .mockReset()
    .mockResolvedValueOnce({ ...empty, plan: { alerts: true, roots: [] } })
    .mockResolvedValue(empty);
  const v = mount(Report, { props: { size: String } });
  await flushPromises();
  expect(v.find("[role=switch]").exists()).toBe(false);
  await v.get("[data-stop]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("patrol", {
    period: "day",
    action: { kind: "stop" },
  });
  expect(v.find("[data-stop]").exists()).toBe(false);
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
it("blocks stale and duplicate clicks", async () => {
  const call = vi.mocked(invoke).mockReset().mockResolvedValue(saved);
  const v = mount(Report, {
    props: { compact: true, folders: saved.choices, size: String, stale: true },
  });
  await flushPromises();
  const control = v.get("[role=switch]");
  await control.trigger("click");
  expect(call).toHaveBeenCalledTimes(0);
  await v.setProps({ stale: false });
  let done!: (data: unknown) => void;
  call.mockReturnValueOnce(
    new Promise((resolve) => {
      done = resolve;
    }),
  );
  await control.trigger("click");
  await control.trigger("click");
  expect(call).toHaveBeenCalledTimes(1);
  done(saved);
  await flushPromises();
  v.unmount();
});

it("previews without arming, respects pause and only runs after explicit enable", async () => {
  const state = {
    enabled: false,
    projects: [] as { repo: string; target: string }[],
    rows: [] as string[],
    history: [] as string[],
  };
  const call = vi.mocked(invoke).mockReset().mockResolvedValue(state);
  const v = mount(Report, {
    props: {
      compact: true,
      folders: saved.choices,
      size: String,
      enabled: true,
    },
  });
  await flushPromises();
  const toggle = v.get('[aria-label="自动删除 Worktree"]');
  const click = async (label: string) => {
    await v
      .findAll("button")
      .find((b) => b.text() === label)!
      .trigger("click");
    await flushPromises();
  };
  await toggle.trigger("click");
  expect(call).toHaveBeenCalledTimes(1);
  expect(call).toHaveBeenCalledWith(
    "worktree_patrol",
    expect.objectContaining({ action: "read" }),
  );
  await v.get("input").setValue("release/next");
  const project = {
    ...state,
    projects: [{ repo: "D:/Work/repo", target: "release/next" }],
  };
  call.mockResolvedValueOnce(project);
  await click("选择仓库");
  expect(call).toHaveBeenLastCalledWith(
    "worktree_patrol",
    expect.objectContaining({ action: "add", target: "release/next" }),
  );
  call.mockResolvedValueOnce({
    ...project,
    rows: ["topic · 等待巡检复核", "busy · 已锁定"],
  });
  await click("只读预览");
  expect(v.text()).toContain("topic · 等待巡检复核");
  expect(v.text()).toContain("busy · 已锁定");
  expect(v.text()).not.toContain("立即巡检回收");
  call.mockResolvedValueOnce({ ...project, enabled: true });
  await toggle.trigger("click");
  await flushPromises();
  expect(toggle.attributes("aria-checked")).toBe("true");
  await v.setProps({ paused: true });
  expect(v.get("fieldset").attributes("disabled")).toBeDefined();
  expect(toggle.text()).toContain("已暂停");
  await v.setProps({ paused: false });
  call.mockResolvedValueOnce({
    ...project,
    enabled: true,
    history: ["topic · 已移除，保留分支"],
  });
  await click("立即巡检回收");
  expect(v.get("details").text()).toContain("保留分支");
  call.mockResolvedValueOnce(project);
  await toggle.trigger("click");
  await flushPromises();
  expect(toggle.attributes("aria-checked")).toBe("false");
  expect(
    call.mock.calls.map((c) => (c[1] as { action: string }).action),
  ).toEqual(["read", "add", "preview", "enable", "now", "disable"]);
  v.unmount();
});
