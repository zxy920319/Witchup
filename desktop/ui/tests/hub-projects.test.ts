// @vitest-environment jsdom
import { it, expect, vi, beforeEach, afterEach } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import HubProjectPicker from "../src/HubProjectPicker.vue";
import type { Catalog, Project } from "../src/hubProjects";
const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const a: Project = {
  name: "春季计划",
  project_id: "spring",
  workspace_id: "home",
  origin: "https://hub.example",
  device_id: "study",
  use_device_flag: true,
  business_access: true,
  access_pending: false,
};
const b = { ...a, name: "夏季计划", project_id: "summer" };
const folder = {
  path: "D:/Studio",
  binding: { project_id: a.project_id, origin: a.origin },
};
const list: Catalog = { revision: 1, projects: [a, b], selected: a, folder };
const mounted: ReturnType<typeof mount>[] = [];
beforeEach(() => {
  invoke.mockReset();
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function () {
    this.open = false;
  };
});
afterEach(() => {
  for (const v of mounted.splice(0)) v.unmount();
});
async function page() {
  const v = mount(HubProjectPicker, { props: { enabled: true } });
  mounted.push(v);
  await flushPromises();
  const click = async (label: string) => {
    await v
      .findAll("button")
      .find((x) => x.text() === label)!
      .trigger("click");
    await flushPromises();
  };
  return { v, click };
}
it.each([
  ["empty", "暂无项目"],
  ["offline", "连接失败"],
  ["restricted", "访问受限"],
  ["inactive", "凭据失效"],
  ["unconfigured", "暂无可核对"],
  ["client", "本机功能"],
])("explains %s without pairing", async (code, label) => {
  invoke.mockRejectedValueOnce(code);
  const { v } = await page();
  expect(v.text()).toContain(label);
  expect(invoke).toHaveBeenCalledExactlyOnceWith("hub_projects", {
    request: { kind: "list" },
  });
});
it("never translates selection or cancel into a directory write", async () => {
  invoke
    .mockResolvedValueOnce(structuredClone(list))
    .mockResolvedValueOnce({ ...list, selected: b });
  const { v, click } = await page();
  await click("选择项目");
  await v.findAll("input")[1].setValue();
  await click("取消");
  expect(invoke).toHaveBeenCalledTimes(1);
  await click("选择项目");
  await v.findAll("input")[1].setValue();
  await click("使用此项目");
  expect(invoke).toHaveBeenLastCalledWith("hub_projects", {
    request: { kind: "select", revision: 1, index: 1 },
  });
  expect(v.emitted("selected")!.at(-1)![0]).toEqual({
    name: "夏季计划",
    origin: a.origin,
    directory: undefined,
    target: {
      workspace_id: "home",
      project_id: "summer",
      agent: "codex",
      device_id: "study",
      operation: "board.overview",
      use_device_flag: true,
    },
  });
});
it("retains the original binding through a failed sync and rechecks before offering the new project", async () => {
  const pending = { ...a, access_pending: true };
  invoke
    .mockResolvedValueOnce({ ...list, projects: [pending], selected: pending })
    .mockRejectedValueOnce("offline")
    .mockResolvedValueOnce({ ...list, revision: 2 });
  const { v, click } = await page();
  expect(v.text()).toContain("已授权 · 项目待同步");
  await click("同步项目");
  expect(v.text()).toContain("同步未完成");
  await click("重试同步");
  expect(v.text()).toContain("同步完成");
  expect(invoke.mock.calls.slice(1)).toEqual(
    Array(2).fill([
      "hub_projects",
      { request: { kind: "sync", revision: 1, index: 0 } },
    ]),
  );
  expect(v.emitted("selected")!.at(-1)![0]).toMatchObject({
    name: a.name,
    directory: folder.path,
  });
  await click("选择项目");
  expect(v.findAll("input")).toHaveLength(2);
});
it("refreshes on return after normal pickup without initiating a second sync", async () => {
  invoke
    .mockResolvedValueOnce({ ...list, projects: [a] })
    .mockResolvedValueOnce({ ...list, revision: 2 });
  const { v } = await page();
  window.dispatchEvent(new Event("focus"));
  await flushPromises();
  expect(v.text()).toContain("2 个可用项目");
  expect(invoke.mock.calls.map((x) => x[1].request.kind)).toEqual([
    "list",
    "list",
  ]);
});
it("shows conflicts without silently rewriting the selected directory", async () => {
  invoke
    .mockResolvedValueOnce({ ...list, folder: null })
    .mockResolvedValueOnce({ ...list, revision: 2 })
    .mockRejectedValueOnce("changed");
  const { v, click } = await page();
  v.vm.open();
  await flushPromises();
  await click("选择本机目录");
  expect(v.text()).toContain("已绑定 · 春季计划");
  await v.findAll("input")[1].setValue();
  expect(invoke).toHaveBeenCalledTimes(2);
  await click("确认改绑");
  expect(invoke).toHaveBeenLastCalledWith("hub_projects", {
    request: { kind: "bind", index: 1, revision: 2, unlink: false },
  });
  expect(v.text()).toContain("绑定已变化");
  expect(v.text()).not.toContain("已确认本机目录绑定");
});
it("unlink changes only the binding and retains the current target", async () => {
  invoke
    .mockResolvedValueOnce({ ...list })
    .mockResolvedValueOnce({
      ...list,
      revision: 2,
      folder: { ...folder, binding: null },
    });
  const { v, click } = await page();
  v.vm.open();
  await flushPromises();
  await click("解除绑定");
  expect(invoke).toHaveBeenLastCalledWith("hub_projects", {
    request: { kind: "bind", index: 0, revision: 1, unlink: true },
  });
  expect(v.emitted("selected")!.at(-1)![0]).toMatchObject({
    name: a.name,
    directory: undefined,
  });
  expect(v.text()).toContain("Hub 授权保留");
});
it("discards responses after pausing", async () => {
  let resolve!: (r: Catalog) => void;
  invoke.mockImplementationOnce(
    () => new Promise<Catalog>((done) => (resolve = done)),
  );
  const { v } = await page();
  await v.setProps({ enabled: false });
  resolve(list);
  await flushPromises();
  expect(v.emitted("selected")).toBeUndefined();
  expect(v.text()).not.toContain(a.name);
});
