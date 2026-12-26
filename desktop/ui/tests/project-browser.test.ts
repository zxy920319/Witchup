// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import ProjectBrowser from "../src/ProjectBrowser.vue";
const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const props = {
  device: "device",
  origin: "https://test.invalid",
  check: "CLIENT_NOT_FOUND",
};
const projects = ["alpha", "beta"];
it("browses only the selected project without Client or a development grant", async () => {
  invoke.mockReset().mockResolvedValueOnce({ state: "listed", projects });
  const w = mount(ProjectBrowser, { props });
  expect(invoke).not.toHaveBeenCalled();
  await w.get("button").trigger("click");
  await flushPromises();
  invoke.mockResolvedValueOnce({
    state: "ready",
    projects,
    summary: { project_id: "beta", name: "Next", repository: null },
  });
  await w.get("select").setValue("beta");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith(
    "project_browser",
    expect.objectContaining({
      query: expect.objectContaining({ project: "beta", locate: false }),
    }),
  );
  expect(w.text()).toContain("无需选择目录");
  invoke.mockResolvedValueOnce({ state: "unsupported", projects });
  await w.get("select").setValue("alpha");
  await flushPromises();
  expect(w.text()).not.toContain("Next");
  expect(w.text()).toContain("暂不支持");
  expect(invoke.mock.calls.every((c) => c[0] === "project_browser")).toBe(true);
  w.unmount();
});
it("suppresses late replies and clears details after revocation", async () => {
  invoke.mockReset().mockResolvedValueOnce({ state: "listed", projects });
  const w = mount(ProjectBrowser, { props });
  await w.get("button").trigger("click");
  await flushPromises();
  let resolve!: (data: unknown) => void;
  invoke
    .mockReturnValueOnce(new Promise((r) => (resolve = r)))
    .mockResolvedValueOnce({ state: "denied" });
  await w.get("select").setValue("alpha");
  await w.get("select").setValue("beta");
  resolve({
    state: "ready",
    projects,
    summary: { project_id: "alpha", name: "Private" },
  });
  await flushPromises();
  expect(w.text()).not.toContain("Private");
  expect(w.text()).toContain("权限");
  expect(w.find("select").exists()).toBe(false);
  w.unmount();
});

it("keeps manual access usable without the Client and clears a previous tool report", async () => {
  const state = { state: "unsupported", projects };
  invoke
    .mockReset()
    .mockResolvedValueOnce({ state: "listed", projects })
    .mockResolvedValueOnce(state)
    .mockResolvedValueOnce({
      ...state,
      readiness: {
        state: "ready",
        next: "复制看板地址",
        checks: [],
        instances: [],
      },
    });
  const w = mount(ProjectBrowser, { props });
  await w.get("button").trigger("click");
  await flushPromises();
  await w.get("select").setValue("alpha");
  await flushPromises();
  await w
    .findAll("button")
    .find((b) => b.text() === "检查本机")!
    .trigger("click");
  await flushPromises();
  expect(w.text()).toContain("可用 · 复制看板地址");
  await w.get('[aria-label="检查工具"]').setValue("cursor");
  expect(w.text()).not.toContain("可用 · 复制看板地址");
  expect(invoke).toHaveBeenCalledTimes(3);
  w.unmount();
});

it("requires a fresh user action and never resends when a receipt appears", async () => {
  const state = {
    state: "ready",
    projects,
    summary: { project_id: "alpha", name: "Team" },
  };
  const task = {
    key: "WI-031",
    url: "https://test.invalid/app/#board?project=alpha&ticket=WI-031",
  };
  invoke
    .mockReset()
    .mockResolvedValueOnce({ state: "listed", projects })
    .mockResolvedValueOnce(state)
    .mockResolvedValueOnce({ ...state, task: { ...task, state: "checked" } })
    .mockResolvedValueOnce({ ...state, task: { ...task, state: "confirm" } })
    .mockResolvedValueOnce({
      ...state,
      task: {
        ...task,
        state: "existing",
        receipt: { phase: "review", changed: true, execution: "run1" },
      },
    });
  const w = mount(ProjectBrowser, { props });
  async function click(label: string) {
    await w
      .findAll("button")
      .find((b) => b.text() === label)!
      .trigger("click");
    await flushPromises();
  }
  await click("查看项目");
  await w.get("select").setValue("alpha");
  await flushPromises();
  await w.get('[aria-label="原工单号"]').setValue("wi-031");
  expect(invoke).toHaveBeenCalledTimes(2);
  await click("只读核对项目");
  expect(invoke.mock.calls[2][1]).toMatchObject({
    query: { task: "WI-031", check: { operation: "manual" } },
    open: null,
  });
  expect(w.text()).toContain("工单内容未读取");
  await w.get('[aria-label="要检查的操作"]').setValue("development");
  expect(w.text()).toContain("产生费用");
  expect(w.text()).not.toContain("在 Hub 查看原票");
  await click("核对原票与执行");
  await click("去 Hub 确认派发");
  expect(invoke.mock.calls[4][1]).toMatchObject({
    query: {
      task: "WI-031",
      check: { operation: "development", tool: "codex" },
    },
    open: "confirm",
  });
  expect(w.text()).toContain("已记录代码变更");
  expect(w.text()).toContain("run1");
  expect(w.text()).not.toContain("去 Hub 确认派发");
  await click("查看任务记录");
  expect(w.emitted("tasks")).toHaveLength(1);
  expect(invoke).toHaveBeenCalledTimes(5);
  w.unmount();
});
