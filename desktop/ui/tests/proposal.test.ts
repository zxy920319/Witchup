// @vitest-environment jsdom
import { expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Proposal from "../src/Proposal.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const card = {
  phase: "review" as const,
  project: "p",
  ticket: "t",
  request: "r",
  preview: {
    device: "dev-a",
    version: "test",
    epoch: "5",
    expires: Math.floor(Date.now() / 1000) + 1000,
    proof: "approval-5",
  },
  revision: 9,
};
it("shows only the current execution without exposing transport identifiers or promising resume", async () => {
  const view = mount(Proposal, {
    props: {
      card: {
        ...card,
        execution: "run-7",
        request: "transport-secret",
        phase: "running",
      },
      paused: false,
    },
  });
  expect(view.text()).toContain("执行号 run-7");
  expect(view.text()).not.toContain("transport-secret");
  expect(view.text()).toContain("不支持续聊");
  await view.setProps({ stale: true });
  expect(view.text()).not.toContain("run-7");
  expect(view.find("[data-stop]").exists()).toBe(true);
  view.unmount();
});
it("disables late approvals but keeps the request-bound stop", async () => {
  vi.useFakeTimers();
  const view = mount(Proposal, {
    props: {
      card: {
        ...card,
        preview: {
          ...card.preview,
          expires: Math.floor(Date.now() / 1000) + 2,
        },
      },
      paused: false,
    },
  });
  try {
    expect(view.text()).toContain("授权代次 5");
    await vi.advanceTimersByTimeAsync(2100);
    expect(view.get("[data-approve]").attributes("disabled")).toBeDefined();
    expect(view.get("[data-stop]").attributes("disabled")).toBeUndefined();
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});
it("sends the selected request and local approval proof", async () => {
  const view = mount(Proposal, { props: { card, paused: true } });
  expect(view.get("[data-approve]").attributes("disabled")).toBeDefined();
  expect(invoke).not.toHaveBeenCalled();
  await view.setProps({ paused: false });
  await view.get("[data-approve]").trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith("approve_proposal", {
    request: "r",
    proof: "approval-5",
  });
  await view.setProps({ card: { ...card, phase: "running" } });
  expect(view.find("[data-approve]").exists()).toBe(false);
  await view.get("[data-stop]").trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith("stop_proposal", { request: "r" });
  await view.setProps({ card: { ...card, phase: "stopping" } });
  expect(view.text()).toContain("等待确认");
  expect(view.find("button").exists()).toBe(false);
});
it("reconciles an offline stop without a fresh approval", async () => {
  const view = mount(Proposal, {
    props: { card: { ...card, phase: "stopped_pending" }, paused: false },
  });
  expect(view.find("[data-approve]").exists()).toBe(false);
  expect(view.text()).toContain("待同步");
  await view.get("[data-sync]").trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith("sync_stop", { request: "r" });
});
it("blocks approval on stale state but retains the request-bound stop", async () => {
  vi.mocked(invoke).mockClear();
  const view = mount(Proposal, { props: { card, paused: false, stale: true } });
  expect(view.get("[data-approve]").attributes("disabled")).toBeDefined();
  await view.get("[data-approve]").trigger("click");
  expect(invoke).not.toHaveBeenCalled();
  await view.get("[data-stop]").trigger("click");
  expect(invoke).toHaveBeenCalledWith("stop_proposal", { request: "r" });
  view.unmount();
});
it("renders host activity without replaying decisions or exposing a control on a historical state", async () => {
  vi.mocked(invoke).mockClear();
  const view = mount(Proposal, {
    props: {
      card: {
        ...card,
        phase: "unknown",
        activity: [
          { number: 8, at_ms: null, phase: "review" },
          { number: 9, at_ms: 1000, phase: "running" },
          { number: 10, at_ms: 2000, phase: "unknown" },
        ],
      },
      paused: false,
    },
  });
  await view.get("summary").trigger("click");
  expect(view.get("ol").attributes("start")).toBe("8");
  expect(view.findAll("li")).toHaveLength(3);
  expect(view.get("ol").text()).toContain("时间未知");
  expect(view.find("button").exists()).toBe(false);
  expect(invoke).not.toHaveBeenCalled();
  view.unmount();
});
it("never labels an unconfirmed exit successful", () => {
  const view = mount(Proposal, {
    props: { card: { ...card, phase: "unknown" }, paused: false },
  });
  expect(view.text()).toContain("勿重复派发");
  expect(view.find("button").exists()).toBe(false);
});
it("keeps Codex execution separate from a one-file write", async () => {
  const c = { ...card, codex: true };
  const view = mount(Proposal, { props: { card: c, paused: false } });
  expect(view.text()).toContain("已有登录");
  expect(view.find("[data-apply]").exists()).toBe(false);
  await view.setProps({ card: { ...c, phase: "running" } });
  expect(view.text()).toContain("Codex 正在运行");
  expect(view.text()).not.toContain("DSH");
  await view.setProps({ card: { ...c, phase: "change_review" }, stale: true });
  expect(view.get("[data-apply]").attributes("disabled")).toBeDefined();
  await view.setProps({ stale: false });
  await view.setProps({ card: { ...c, phase: "change_review" }, paused: true });
  expect(view.find("[data-approve]").exists()).toBe(false);
  expect(view.text()).toContain("desktop/core/src/store.rs");
  expect(view.get("[data-apply]").attributes("disabled")).toBeDefined();
  await view.setProps({ paused: false });
  await view.get("[data-apply]").trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith("apply_filter_change", {
    request: "r",
    proof: "approval-5",
  });
  await view.setProps({ card: { ...c, phase: "applied" } });
  expect(view.text()).toContain("尚待测试");
  expect(view.find("button").exists()).toBe(false);
});
