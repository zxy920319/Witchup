// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import { beforeEach, expect, it, vi } from "vitest";
import UpdateCheck from "../src/UpdateCheck.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
it("keeps receipts visible during drain and allows explicit release after a lost reply", async () => {
  const view = mount(UpdateCheck);
  const activity = {
    scans: false,
    transfers: false,
    holds: false,
    delegations: false,
    approvals: false,
    receipts: true,
    unknown: false,
  };
  call
    .mockResolvedValueOnce({ draining: true, activity })
    .mockRejectedValueOnce(new Error())
    .mockResolvedValueOnce({ draining: false, activity });
  await view.get("[data-drain]").trigger("click");
  await flushPromises();
  expect(view.text()).toContain("待补报事件");
  await view.get("[data-resume]").trigger("click");
  await flushPromises();
  expect(view.text()).toContain("暂勿安装");
  await view.get("[data-resume]").trigger("click");
  await flushPromises();
  expect(view.text()).toContain("未启用更新暂停");
  expect(call.mock.calls).toEqual(
    [true, false, false].map((enable) => ["update_drain", { enable }]),
  );
  view.unmount();
});
it("reports preserved Skill differences and unknown optional tools without granting access", async () => {
  call.mockResolvedValueOnce({
    installation: { client: "matched", skill_revision: "different_preserved" },
    tools: [
      { tool: "codex", matched_version: "0.175.0" },
      { tool: "grok", matched_version: "2.0.25" },
      { tool: "codebuddy", matched_version: "npm-global" },
      { tool: "gemini", matched_version: null },
    ],
  });
  const view = mount(UpdateCheck);
  expect(call).not.toHaveBeenCalled();
  await view.get("[data-optional]").trigger("click");
  await flushPromises();
  expect(view.text()).toContain("已保留原文件");
  expect(view.text()).toContain("0.175.0");
  expect(view.text()).toContain("Grok");
  expect(view.text()).toContain("2.0.25");
  expect(view.text()).toContain("CodeBuddy");
  expect(view.text()).not.toContain("Claude Code");
  expect(view.text()).toContain("未核实");
  expect(view.text()).toContain("未授予调用权限");
  expect(call.mock.calls).toEqual([["optional_versions"]]);
  view.unmount();
});
const pair = {
  decision: "defer",
  activity: { receipts: true, scans: false, unknown: true },
  current: "0.1.0",
  target: "0.1.1",
  changed: ["WuMode.exe", "WuMode-File-Worker.exe"],
  internal: true,
  source: "https://github.com/zxy920319/WuMode-Deck",
};
beforeEach(() => {
  call.mockReset();
});
it("keeps a local comparison read-only and discards stale results on cancel", async () => {
  call.mockResolvedValueOnce(pair).mockResolvedValueOnce(null);
  const view = mount(UpdateCheck);
  expect(call).not.toHaveBeenCalled();
  await view.get("[data-compare]").trigger("click");
  await flushPromises();
  expect(view.text()).toContain("当前 0.1.0 → 目标 0.1.1");
  expect(view.text()).toContain("暂缓更新");
  expect(view.text()).toContain("待补报事件");
  expect(view.text()).toContain("状态待核对");
  expect(view.text()).not.toContain("文件扫描");
  expect(view.text()).toContain("桌面宿主、文件组件");
  expect(view.text()).toContain("内部演练");
  await view.get("[data-compare]").trigger("click");
  await flushPromises();
  expect(view.text()).not.toContain("0.1.1");
  expect(view.text()).not.toContain("无法验证");
  expect(call.mock.calls).toEqual([["preview_update"], ["preview_update"]]);
  view.unmount();
});
it("disables repeat selection and hides native errors", async () => {
  let reject!: (error: Error) => void;
  call.mockImplementationOnce(() => new Promise((_, fail) => (reject = fail)));
  const view = mount(UpdateCheck);
  await view.get("[data-compare]").trigger("click");
  expect(view.get("[data-compare]").element.disabled).toBe(true);
  await view.get("[data-compare]").trigger("click");
  expect(call).toHaveBeenCalledTimes(1);
  reject(new Error("private-path"));
  await flushPromises();
  expect(view.text()).toContain("无法验证");
  expect(view.text()).not.toContain("private-path");
  expect(view.get("[data-compare]").element.disabled).toBe(false);
  view.unmount();
});
it("distinguishes no update from a denied rollback", async () => {
  call
    .mockResolvedValueOnce({
      ...pair,
      current: pair.target,
      changed: [],
      decision: "no_update",
    })
    .mockResolvedValueOnce({
      ...pair,
      decision: "rollback_review",
      target: "0.0.9",
    });
  const view = mount(UpdateCheck);
  await view.get("[data-compare]").trigger("click");
  await flushPromises();
  expect(view.text()).toContain("无需更新");
  await view.get("[data-compare]").trigger("click");
  await flushPromises();
  expect(view.text()).toContain("回退前需保留新增数据");
  expect(view.text()).not.toContain("无需更新");
  view.unmount();
});
