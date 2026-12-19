// @vitest-environment jsdom
import { beforeEach, afterEach, expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import { createPinia, setActivePinia } from "pinia";
import { trend, activeRequests, type Reading } from "../src/monitor";
import LocalMonitor from "../src/LocalMonitor.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const sample = {
  device: "local",
  source: "Win32",
  at_ms: Date.now(),
  ttl_ms: 6000,
  cpu_percent: null,
  available_bytes: 1024 ** 3,
  total_bytes: 3 * 1024 ** 3,
  process_count: 123,
};
beforeEach(() => {
  setActivePinia(createPinia());
  call.mockReset();
  call.mockResolvedValue(undefined);
});
afterEach(() => vi.useRealTimers());
it("collects only after opt-in and clears the local view", async () => {
  const v = mount(LocalMonitor);
  expect(call).not.toHaveBeenCalled();
  call
    .mockResolvedValueOnce(1)
    .mockResolvedValueOnce({ ...sample, at_ms: Date.now() });
  await v.get("button").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("未知");
  expect(v.text()).toContain("2.0 GiB");
  expect(v.text()).toContain("123");
  expect(v.text()).toContain("任务活动未知");
  await v.get("button").trigger("click");
  expect(v.find("table").exists()).toBe(false);
  expect(call).toHaveBeenLastCalledWith("stop_local", { generation: 1 });
  v.unmount();
});
it("discards a late reply after revocation", async () => {
  const v = mount(LocalMonitor);
  let done!: (data: unknown) => void;
  call
    .mockResolvedValueOnce(2)
    .mockImplementationOnce(() => new Promise((r) => (done = r)));
  await v.get("button").trigger("click");
  await flushPromises();
  await v.get("button").trigger("click");
  done(sample);
  await flushPromises();
  expect(v.find("table").exists()).toBe(false);
  v.unmount();
});
it("rejects other devices and retains no rows", async () => {
  const v = mount(LocalMonitor);
  call
    .mockResolvedValueOnce(3)
    .mockResolvedValueOnce({ ...sample, device: "pi" });
  await v.get("button").trigger("click");
  await flushPromises();
  expect(v.find("table").exists()).toBe(false);
  expect(call).toHaveBeenLastCalledWith("stop_local", { generation: 3 });
  v.unmount();
});
it("expires a sample when its successor is stalled", async () => {
  vi.useFakeTimers();
  const v = mount(LocalMonitor);
  call
    .mockResolvedValueOnce(4)
    .mockResolvedValueOnce({ ...sample, at_ms: Date.now() })
    .mockImplementationOnce(() => new Promise(() => {}));
  await v.get("button").trigger("click");
  await vi.advanceTimersByTimeAsync(6100);
  expect(v.text()).toContain("已过期");
  v.unmount();
  expect(call).toHaveBeenLastCalledWith("stop_local", { generation: 4 });
});
it("leaves gaps, discards invalid data and needs three consecutive high readings", () => {
  const cpu = (n: number | null, i: number): Reading => ({
    ...sample,
    at_ms: 1000 * i,
    cpu_percent: n,
  });
  const observed = trend(
    [cpu(99, 10), cpu(95, 8), cpu(90, 6), cpu(null, 4), cpu(5, 2)],
    "cpu",
  );
  expect(observed.path.match(/M/g)).toHaveLength(2);
  expect(observed.high).toBe(true);
  expect(observed.median).toBe(92.5);
  expect(trend([cpu(98, 12), cpu(98, 6), cpu(98, 4)], "cpu").high).toBe(false);
  expect(trend([cpu(101, 12), cpu(null, 4)], "cpu").peak).toBeNull();
  expect(trend([{ ...sample, total_bytes: 2 }], "memory").latest).toBeNull();
  expect(trend([sample, sample, sample], "processes").high).toBe(false);
});
it("counts requests once and keeps conflicting evidence unknown", () => {
  const running = { request: "a", phase: "running" };
  expect(
    activeRequests([running, running, { request: "b", phase: "review" }]),
  ).toEqual({ running: 1, waiting: 1, uncertain: 0 });
  expect(activeRequests([running, { ...running, phase: "unknown" }])).toEqual({
    running: 0,
    waiting: 0,
    uncertain: 1,
  });
});
