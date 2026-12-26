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
