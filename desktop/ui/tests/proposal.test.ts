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
it("explains native access and keeps the answer local without offering a write", async () => {
  const request = { ...card, execution: "exec-9", native: true, codex: true };
  const view = mount(Proposal, { props: { card: request, paused: false } });
  expect(view.text()).toContain("原生受信");
  expect(view.text()).toContain("网络权限");
  expect(view.text()).not.toContain("合成身份");
  expect(view.find("[data-apply]").exists()).toBe(false);
  await view.setProps({
    card: { ...request, phase: "proposed", linked: true, answer: 42 },
  });
  expect(view.text()).toContain("本次结果为 42");
  expect(view.text()).toContain("已关联本次原生会话");
  expect(view.text()).not.toContain("无可用原生会话引用");
  await view.setProps({ stale: true });
  expect(view.text()).not.toContain("本次结果");
  expect(view.text()).not.toContain("exec-9");
  await view.setProps({
    stale: false,
    card: { ...request, phase: "change_review" },
  });
  expect(view.find("[data-apply]").exists()).toBe(false);
  await view.setProps({
    card: { ...request, phase: "proposed", linked: false, answer: 42 },
  });
  expect(view.text()).toContain("不能续聊");
});
it.each([
  [true, "Antigravity CLI", "1.5.26"],
  [false, "DSH", "0.3.0-rc.5"],
] as const)(
  "names the reviewed native profile %s",
  async (agy, name, version) => {
    const view = mount(Proposal, {
      props: {
        card: {
          ...card,
          native: true,
          agy,
          preview: { ...card.preview, version },
        },
        paused: false,
      },
    });
    expect(view.text()).toContain(name + " " + version);
    await view.setProps({
      card: { ...card, native: true, agy, preview: null },
    });
    expect(view.text()).not.toContain(version);
    expect(view.get("[data-approve]").attributes("disabled")).toBeDefined();
    expect(view.text()).not.toContain("只读运行");
    expect(view.find("[data-apply]").exists()).toBe(false);
  },
);
it("identifies the separate local-only DSH key decision", async () => {
  const view = mount(Proposal, {
    props: { card: { ...card, native: true, dsh_api: true }, paused: false },
  });
  expect(view.text()).toContain("DEEPSEEK_API_KEY");
  expect(view.text()).toContain("api.deepseek.com");
  expect(view.get("[data-approve]").text()).toContain("授权本次 DSH API 调用");
  await view.setProps({ card: { ...card, native: true } });
  expect(view.text()).not.toContain("DEEPSEEK_API_KEY");
});
it("hides expired text and prevents approval without the original content", async () => {
  const c = { ...card, execution: "run", text_task: true, native: true };
  const v = mount(Proposal, { props: { card: c, paused: false } });
  expect(v.get("[data-approve]").attributes("disabled")).toBeDefined();
  expect(v.text()).not.toContain("算术");
  await v.setProps({
    card: {
      ...c,
      prompt: "private fixture",
      preview: { ...card.preview, expires: 1 },
    },
  });
  expect(v.text()).not.toContain("private fixture");
  expect(v.get("[data-approve]").attributes("disabled")).toBeDefined();
  expect(v.get("[data-stop]").attributes("disabled")).toBeUndefined();
  v.unmount();
});
it("renders multiline tasks and results as text", async () => {
  const c = {
    ...card,
    execution: "run-9",
    text_task: true,
    native: true,
    agy: true,
    prompt: "你好\n<script>test</script>",
  };
  const v = mount(Proposal, { props: { card: c, paused: false } });
  expect(v.get("pre").element.textContent).toBe(c.prompt);
  expect(v.find("script").exists()).toBe(false);
  expect(v.text()).not.toContain("算术");
  await v.setProps({ card: { ...c, phase: "proposed", answer: " a\n b " } });
  expect(v.get("pre").element.textContent).toBe(" a\n b ");
  await v.setProps({ stale: true });
  expect(v.find("pre").exists()).toBe(false);
});
it("only reopens a local answer on request and does not render HTML", async () => {
  const Saved = (await import("../src/SavedAnswer.vue")).default;
  const v = mount(Saved);
  v.get("dialog").element.showModal = vi.fn();
  vi.mocked(invoke).mockResolvedValueOnce({
    answer: "line\n<img>",
    pending: true,
    older: true,
    cursor: [3],
  });
  await v.vm.select([3]);
  expect(v.get("dialog").element.showModal).toHaveBeenCalledOnce();
  expect(invoke).toHaveBeenLastCalledWith("selected_answer", { cursor: [3] });
  expect(v.text()).toContain("回执待同步");
  expect(v.get("pre").element.textContent).toBe("line\n<img>");
  expect(v.find("img").exists()).toBe(false);
  vi.mocked(invoke).mockResolvedValueOnce({ answer: "older" });
  await v.get("[data-older]").trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith("latest_answer", { before: [3] });
  expect(v.get("pre").text()).toBe("older");
  v.unmount();
});
it("discards a saved answer arriving after the window was hidden", async () => {
  const Saved = (await import("../src/SavedAnswer.vue")).default;
  const v = mount(Saved);
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  try {
    v.get("dialog").element.showModal = vi.fn();
    let finish!: (r: unknown) => void;
    vi.mocked(invoke).mockImplementationOnce(
      () => new Promise((r) => (finish = r)),
    );
    const loading = v.vm.select([3]);
    hidden.mockReturnValue(true);
    document.dispatchEvent(new Event("visibilitychange"));
    finish({ answer: "hidden marker" });
    await loading;
    expect(v.find("pre").exists()).toBe(false);
  } finally {
    hidden.mockRestore();
    v.unmount();
  }
});
