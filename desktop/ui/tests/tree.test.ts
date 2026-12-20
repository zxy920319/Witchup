// @vitest-environment jsdom
import { expect, it, vi, afterEach } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import ProcessTree from "../src/ProcessTree.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
afterEach(() => {
  vi.useRealTimers();
  call.mockReset();
});
const data = () => ({
  device: "local",
  source: "Windows Tool Help",
  generation: 7,
  at_ms: Date.now(),
  partial: true,
  nodes: [
    { pid: 124, parent: null, threads: 2 },
    { pid: 546, parent: 124, threads: 1 },
  ],
});
it("queries only on demand and expires without polling", async () => {
  vi.useFakeTimers();
  const v = mount(ProcessTree, { props: { generation: 7 } });
  expect(call).not.toHaveBeenCalled();
  call.mockResolvedValueOnce(data());
  await v.get("button").trigger("click");
  await vi.advanceTimersByTimeAsync(0);
  expect(call).toHaveBeenCalledWith("desktop_tree", { generation: 7 });
  expect(v.findAll("tbody tr")).toHaveLength(2);
  expect(v.text()).toContain("部分结果");
  await vi.advanceTimersByTimeAsync(15000);
  expect(v.text()).not.toContain("546");
  expect(call).toHaveBeenCalledTimes(1);
  v.unmount();
});
it.each([{ device: "pi" }, { source: "SCM" }, { generation: 8 }])(
  "rejects mismatched tree provenance %o",
  async (other) => {
    const v = mount(ProcessTree, { props: { generation: 7 } });
    call.mockResolvedValueOnce({ ...data(), ...other });
    await v.get("button").trigger("click");
    await flushPromises();
    expect(v.find("table").exists()).toBe(false);
    expect(v.text()).toContain("无法核实");
    v.unmount();
  },
);
it("times out without a retry and discards the old reply after a fresh query", async () => {
  vi.useFakeTimers();
  const v = mount(ProcessTree, { props: { generation: 7 } });
  let resolve!: (r: unknown) => void;
  call.mockImplementationOnce(() => new Promise((r) => (resolve = r)));
  await v.get("button").trigger("click");
  await vi.advanceTimersByTimeAsync(6000);
  expect(v.text()).toContain("超时");
  expect(call).toHaveBeenCalledTimes(1);
  call.mockResolvedValueOnce({ ...data(), nodes: [data().nodes[0]] });
  await v.get("button").trigger("click");
  await vi.advanceTimersByTimeAsync(0);
  resolve(data());
  await vi.advanceTimersByTimeAsync(0);
  expect(v.findAll("tbody tr")).toHaveLength(1);
  expect(v.text()).not.toContain("546");
  v.unmount();
});
it("drops the pending snapshot on hide without resuming it on show", async () => {
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  const v = mount(ProcessTree, { props: { generation: 7 } });
  try {
    let resolve!: (r: unknown) => void;
    call.mockImplementationOnce(() => new Promise((r) => (resolve = r)));
    await v.get("button").trigger("click");
    for (const val of [true, false]) {
      hidden.mockReturnValue(val);
      document.dispatchEvent(new Event("visibilitychange"));
    }
    resolve(data());
    await flushPromises();
    expect(v.find("table").exists()).toBe(false);
    expect(call).toHaveBeenCalledTimes(1);
  } finally {
    hidden.mockRestore();
    v.unmount();
  }
});
it("discards replies after collapse or a different grant", async () => {
  const v = mount(ProcessTree, { props: { generation: 9 } });
  for (const change of [false, true]) {
    let resolve!: (r: unknown) => void;
    call.mockImplementationOnce(() => new Promise((r) => (resolve = r)));
    await v.get("button").trigger("click");
    if (change) await v.setProps({ generation: 10 });
    else await v.get("button").trigger("click");
    resolve({ ...data(), generation: 9 });
    await flushPromises();
    expect(v.find("table").exists()).toBe(false);
  }
  v.unmount();
});
