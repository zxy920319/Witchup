// @vitest-environment jsdom
import { expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import ToolInstances from "../src/ToolInstances.vue";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const props = { tools: { codex: "Codex", dsh: "DSH" } };
const snapshot = {
  project: "project-x",
  refreshed: false,
  items: [
    {
      request: "first",
      project: "project-x",
      agent: "codex",
      key: "A-1",
      phase: "paused",
      profileChanged: true,
      quota: {
        status: "later_success",
        source: "codex_turn",
        limitedAt: 100,
        successAt: 200,
        windows: [],
      },
    },
    {
      request: "second",
      project: "project-x",
      agent: "dsh",
      key: "B-2",
      phase: "unknown",
      pendingReceipt: true,
      quota: {
        status: "unsupported",
        source: null,
        limitedAt: null,
        successAt: null,
        windows: [],
      },
    },
  ],
};

it("reads only on demand, filters locally and clears details on denial", async () => {
  const v = mount(ToolInstances, { props });
  expect(call).not.toHaveBeenCalled();
  call.mockResolvedValueOnce(snapshot).mockResolvedValueOnce(null);
  await v.find("button").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("tool_instances", { refresh: false });
  expect(v.text()).toContain("版本已变");
  expect(v.text()).toContain("未知，未探测账号");
  expect(v.text()).toContain("Codex 本次委托曾受限");
  expect(v.text()).toContain("剩余未知");
  expect(v.text()).toContain("后续调用成功");
  expect(v.text()).toContain("额度恢复待确认");
  expect(v.text()).not.toContain("已恢复");
  await v.find("select").setValue("dsh");
  expect(v.text()).not.toContain("A-1");
  expect(v.text()).not.toContain("后续调用成功");
  expect(v.text()).toContain("此工具尚未接入额度来源");
  expect(v.text()).toContain("B-2");
  expect(v.text()).toContain("待上报");
  expect(call).toHaveBeenCalledTimes(1);
  await v.findAll("button")[1].trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("tool_instances", { refresh: true });
  expect(v.text()).not.toContain("B-2");
  expect(v.text()).not.toContain("project-x");
  expect(v.text()).not.toContain("剩余未知");
  expect(v.text()).toContain("没有有效的开发授权");
  v.unmount();
});

it("filters two projects using the same tool and drops the remote project offline", async () => {
  const v = mount(ToolInstances, { props });
  call
    .mockResolvedValueOnce({
      ...snapshot,
      refreshed: true,
      items: [
        snapshot.items[0],
        { ...snapshot.items[1], agent: "codex", project: "project-y" },
      ],
    })
    .mockResolvedValueOnce(snapshot);
  await v.findAll("button")[1].trigger("click");
  await flushPromises();
  await v.find('[aria-label="按项目筛选实例"]').setValue("project-y");
  expect(v.text()).not.toContain("A-1");
  expect(v.text()).toContain("B-2");
  expect(v.text()).toContain("仅查看");
  await v.find("button").trigger("click");
  await flushPromises();
  expect(v.text()).not.toContain("project-y");
  expect(v.text()).toContain("A-1");
  v.unmount();
});

it("keeps local Hook events, prior receipts and dispatch observations separate", async () => {
  const v = mount(ToolInstances, { props });
  const item = snapshot.items[0];
  call.mockResolvedValueOnce({
    ...snapshot,
    refreshed: true,
    items: [
      {
        ...item,
        hookStatus: "disabled",
        hooksDisabled: true,
        activity: { observed: 0, receipt: 0, pending: 0 },
      },
      {
        ...item,
        request: "receipt",
        hookStatus: "pending",
        activity: { observed: 2, receipt: 1, pending: 3 },
      },
    ],
  });
  await v.findAll("button")[1].trigger("click");
  await flushPromises();
  const [empty, pending] = v.findAll("article");
  expect(empty.text()).toContain("已明确禁用");
  expect(pending.text()).toContain("等待上报确认");
  expect(pending.text()).not.toContain("正常上报");
  expect(empty.text()).not.toContain("Hub 最近确认");
  expect(pending.text()).toContain("最近收到事件");
  expect(pending.text()).toContain("3 条待确认");
  expect(pending.text()).toContain("Hub 最近确认");
  expect(pending.text()).toContain("未见待补回执");
  expect(pending.text()).toContain("无唯一匹配");
  v.unmount();
});

it("shows one Hook status per instance without guessing registration or using dispatch receipts", async () => {
  const v = mount(ToolInstances, { props });
  const item = snapshot.items[0];
  call.mockResolvedValueOnce({
    ...snapshot,
    items: [
      { ...item, hookStatus: "confirmed", activity: { observed: 1, receipt: 2, pending: 0 } },
      { ...item, request: "empty", hookStatus: "idle", activity: { observed: 0, receipt: 0, pending: 0 } },
      { ...item, request: "missing", hookStatus: "idle", activity: null, pendingReceipt: true },
      { ...item, request: "off", hookStatus: "disabled", activity: { observed: 1, receipt: 2, pending: 1 } },
    ],
  });
  await v.find("button").trigger("click");
  await flushPromises();
  expect(v.findAll(".hook-status").map((el) => el.text())).toEqual([
    "正常上报", "暂未收到活动", "暂未收到活动", "已明确禁用",
  ]);
  const rows = v.findAll("article");
  expect(rows[1].text()).toContain("未收到事件");
  expect(rows[2].text()).toContain("未取得活动记录");
  expect(rows[3].text()).toContain("1 条待确认");
  expect(v.text()).not.toContain("注册情况未知");
  v.unmount();
});

it("discards a late quota reply after switching tools and clears data on read failure", async () => {
  const v = mount(ToolInstances, { props });
  let finish!: (r: typeof snapshot) => void;
  call
    .mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve;
      }),
    )
    .mockResolvedValueOnce(snapshot)
    .mockRejectedValueOnce(new Error("private diagnostic"));
  await v.find("button").trigger("click");
  await v.find("select").setValue("dsh");
  await v.find("button").trigger("click");
  await flushPromises();
  finish({ ...snapshot, items: [snapshot.items[0]] });
  await flushPromises();
  expect(v.text()).toContain("B-2");
  expect(v.text()).not.toContain("后续调用成功");
  await v.find("button").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("读取失败");
  expect(v.text()).not.toContain("B-2");
  expect(v.text()).not.toContain("private diagnostic");
  v.unmount();
});

it("replays redacted Codex rate windows without implying a live account source", async () => {
  const now = Math.floor(Date.now() / 1000);
  const recordedAt = now - 120;
  // Test-only account/rateLimits/read replay. No account data enters the product.
  const result = {
    rateLimitsByLimitId: {
      codex: {
        limitId: "codex",
        primary: {
          usedPercent: 100,
          windowDurationMins: 300,
          resetsAt: now + 60,
        },
        secondary: {
          usedPercent: null,
          windowDurationMins: 10080,
          resetsAt: now + 120,
        },
      },
    },
  };
  const windows = Object.values(result.rateLimitsByLimitId).flatMap((limit) =>
    (["primary", "secondary"] as const).map((name) => {
      const w = limit[name];
      return {
        limitId: limit.limitId,
        name,
        durationMins: w.windowDurationMins,
        remainingPercent: w.usedPercent == null ? null : 100 - w.usedPercent,
        resetsAt: w.resetsAt,
        recordedAt,
        expiresAt: now + 30,
        refreshFailed: false,
        limitedAt: null,
      };
    }),
  );
  const v = mount(ToolInstances, { props });
  async function show(rows: unknown[]) {
    call.mockResolvedValueOnce({
      ...snapshot,
      items: [{ ...snapshot.items[0], quota: { windows: rows } }],
    });
    await v.find("button").trigger("click");
    await flushPromises();
    return v.find("article").text();
  }
  const current = await show(windows);
  expect(current).toContain("300 分钟");
  expect(current).toContain("10080 分钟");
  expect(current).toContain("剩余 0%");
  expect(current).toContain("剩余未知");
  expect(current).toContain("该窗口已用尽");
  const primary = windows[0];
  expect(await show([{ ...primary, expiresAt: now - 1 }])).toContain(
    "缓存已过期",
  );
  const failed = await show([{ ...primary, refreshFailed: true }]);
  expect(failed).toContain("刷新失败");
  expect(failed).toContain(new Date(recordedAt * 1000).toLocaleString());
  expect(await show([{ ...primary, resetsAt: now - 1 }])).toContain(
    "恢复待确认",
  );
  const update = { ...primary, limitedAt: recordedAt, remainingPercent: 65 };
  expect(await show([update])).not.toContain("已确认该窗口恢复");
  expect(await show([{ ...update, recordedAt: now }])).toContain(
    "已确认该窗口恢复",
  );
  v.unmount();
});

it("discards a late reply when the panel has been closed", async () => {
  const v = mount(ToolInstances, { props });
  let finish!: (r: typeof snapshot) => void;
  call.mockReturnValueOnce(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  await v.find("button").trigger("click");
  await v.find("details").trigger("toggle");
  finish(snapshot);
  await flushPromises();
  expect(v.text()).not.toContain("project-x");
  v.unmount();
});

it("separates the current AGY account from dispatches and clears switched or stale replies", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const w = mount(ToolInstances, { props: { tools: { agy: "AGY", dsh:"DSH" } } });
  try {
    const filter = w.get("select");
    await filter.setValue("agy");
    const button = () => w.get("section button");
    const snapshot = { version: "1.6.4", recordedAt: 123,
      windows: [{ id: "gemini-weekly", remainingPercent: 0, resetsAt: 456 }] };
    call.mockResolvedValueOnce(snapshot);
    await button().trigger("click");
    await flushPromises();
    expect(call).toHaveBeenLastCalledWith("agy_usage");
    expect(w.text()).toContain("剩余 0%");
    expect(w.text()).toContain("恢复待确认");
    vi.advanceTimersByTime(15001);
    await flushPromises();
    expect(w.text()).not.toContain("剩余 0%");
    let finish!: (v: unknown) => void;
    call.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    await button().trigger("click");
    await filter.setValue("dsh");
    finish(snapshot);
    await flushPromises();
    await filter.setValue("agy");
    expect(w.text()).not.toContain("剩余 0%");
    call.mockRejectedValueOnce(new Error("offline"));
    await button().trigger("click");
    await flushPromises();
    expect(w.text()).toContain("无法读取额度");
    await filter.setValue("dsh");
    expect(w.text()).not.toContain("无法读取额度");
    await filter.setValue("agy");
    call.mockResolvedValueOnce({ ...snapshot, windows: [{...snapshot.windows[0], remainingPercent: 0.001}] });
    await button().trigger("click");
    await flushPromises();
    expect(w.text()).toContain("剩余 <0.01%");
  } finally { w.unmount(); vi.useRealTimers(); }
});
