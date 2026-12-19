// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { invoke } from "@tauri-apps/api/core";
import App from "../src/App.vue";
import { useInventory } from "../src/inventory";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const mock = vi.mocked(invoke);
const init = {
  ready: true,
  sequence: 1,
  busy: false,
  paused: false,
  failure: false,
  progress: null,
};
const summary = {
  id: 1,
  files: 1,
  status: "complete",
  started: 1,
  bytes: 1024,
  allocated: null,
  links: 0,
  errors: 0,
  offline: 0,
  excluded: 2,
};
const row = {
  path: "demo.txt",
  bytes: 1024,
  allocated: null,
  category: "other",
  duplicate: false,
};
beforeEach(() => {
  mock.mockReset();
  setActivePinia(createPinia());
});
it("refreshes after a scan and navigates to local history", async () => {
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([summary])
    .mockResolvedValueOnce([row]);
  const view = mount(App);
  await flushPromises();
  expect(view.text()).toContain("demo.txt");
  expect(view.text()).toContain("未知");
  await view.findAll("aside button")[1].trigger("click");
  expect(view.text()).toContain("已完成");
  view.unmount();
});
it("keeps same-size changes separate from unknown content", async () => {
  const change = {
    added: 0, removed: 0, resized: 0, delta: 0,
    same_size: { changed: 1, unverified: 3 },
  };
  mock.mockResolvedValueOnce(init)
    .mockResolvedValueOnce([{ ...summary, change }])
    .mockResolvedValueOnce([row]);
  const view = mount(App);
  await flushPromises();
  expect(view.text()).toContain("1 项内容变化");
  expect(view.text()).toContain("3 项未核对内容");
  view.unmount();
});
it("keeps stale pages out when a filter changes", async () => {
  const store = useInventory();
  store.history = [summary];
  let resolve: (rows: unknown[]) => void;
  mock.mockImplementationOnce(() => new Promise((r) => (resolve = r)));
  const earlier = store.load();
  store.filter = "new";
  mock.mockResolvedValueOnce([{ ...row, path: "new.txt" }]);
  await store.load();
  resolve!([row]);
  await earlier;
  expect(store.files[0].path).toBe("new.txt");
});
it("uses a sentinel row and never requests an empty next page", async () => {
  const store = useInventory();
  store.history = [summary];
  mock.mockResolvedValueOnce(Array(51).fill(row));
  await store.load();
  expect(store.files.length).toBe(50);
  expect(store.more).toBe(true);
  mock.mockResolvedValueOnce(Array(50).fill(row));
  await store.load(50);
  expect(store.more).toBe(false);
});
it("passes no path or command from the webview and refuses paused starts", async () => {
  const store = useInventory();
  store.state = { ...init, paused: true };
  await store.start(false);
  expect(mock).not.toHaveBeenCalled();
  store.state = init;
  mock.mockResolvedValueOnce(false);
  await store.start(false);
  expect(mock).toHaveBeenCalledWith("pick_scan", { hash: false, reconcile: false });
});
it("can cancel while a scan is already running", async () => {
  mock.mockResolvedValueOnce({ ...init, busy: true }).mockResolvedValueOnce([]);
  const view = mount(App);
  await flushPromises();
  mock
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce({ ...init, sequence: 2 })
    .mockResolvedValueOnce([{ ...summary, status: "cancelled" }]);
  await view.get("header button").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("cancel");
  expect(view.text()).toContain("选择文件夹");
  view.unmount();
});

it.each([
  ["matched", "仅供查看"],
  ["mismatch", "未接管任务"],
  ["unavailable", "本机盘点仍可使用"],
  ["checking", "正在通过 Client"],
])("shows a passive %s check with no remote command", async (status, text) => {
  mock
    .mockResolvedValueOnce({ ...init, startup_check: status })
    .mockResolvedValueOnce([]);
  const view = mount(App);
  await flushPromises();
  expect(view.get('[role="status"]').text()).toContain(text);
  expect(mock.mock.calls.map(([name]) => name)).toEqual(["snapshot", "scans"]);
  expect(view.get("header button").attributes("disabled")).toBeUndefined();
  view.unmount();
});
it("filters model candidates before pagination and labels filename precision", async () => {
  const store = useInventory();
  store.models = true;
  mock.mockResolvedValueOnce(init)
    .mockResolvedValueOnce([summary])
    .mockResolvedValueOnce([{ ...row, category: "model", precision: "q4_k_m" }]);
  const view = mount(App);
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("results", { id: 1, models: true, offset: 0, filter: "" });
  expect(view.text()).toContain("精度来自文件名");
  expect(view.text()).toContain("q4_k_m");
  view.unmount();
});
