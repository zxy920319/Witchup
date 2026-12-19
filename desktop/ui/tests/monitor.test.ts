// @vitest-environment jsdom
import { beforeEach, afterEach, expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import LocalMonitor from "../src/LocalMonitor.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), Channel: class {} }));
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
  call.mockReset();
  call.mockResolvedValue(undefined);
});
afterEach(() => vi.useRealTimers());
it("clears on tray revoke and ignores stale notifications after restart", async () => {
  const v = mount(LocalMonitor);
  call.mockResolvedValueOnce(7).mockResolvedValueOnce([sample]);
  await v.get("button").trigger("click");
  await flushPromises();
  const { revoked } = call.mock.calls[0][1] as {
    revoked: { onmessage: (id: number) => void };
  };
  revoked.onmessage(7);
  await flushPromises();
  expect(v.text()).toContain("从托盘停止");
  expect(v.text()).not.toContain("123");
  call
    .mockResolvedValueOnce(8)
    .mockResolvedValueOnce([{ ...sample, at_ms: Date.now() }]);
  await v.get("button").trigger("click");
  await flushPromises();
  revoked.onmessage(7);
  await flushPromises();
  expect(v.text()).toContain("123");
  v.unmount();
});
it("keeps measured zero distinct from missing counters and expires delayed PDH data", async () => {
  const v = mount(LocalMonitor);
  const at_ms = Date.now();
  const performance = {
    at_ms,
    read_bps: 0,
    write_bps: null,
    dedicated_bytes: 3 * 1024 ** 3,
  };
  call
    .mockResolvedValueOnce(13)
    .mockResolvedValueOnce([{ ...sample, at_ms, performance }]);
  await v.get("button").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("读取 0.0 KiB/s");
  expect(v.text()).toContain("写入 未知");
  expect(v.text()).toContain("3.00 GiB");
  await v.get("button").trigger("click");
  call.mockResolvedValueOnce(14).mockResolvedValueOnce([
    {
      ...sample,
      at_ms,
      performance: { ...performance, at_ms: at_ms - 16000 },
    },
  ]);
  await v.get("button").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("读取 已过期");
  expect(v.text()).not.toContain("3.00 GiB");
  v.unmount();
});
it("releases the grant when the document is discarded", async () => {
  const v = mount(LocalMonitor);
  call
    .mockResolvedValueOnce(9)
    .mockResolvedValueOnce([{ ...sample, at_ms: Date.now() }]);
  await v.get("button").trigger("click");
  await flushPromises();
  window.dispatchEvent(new Event("pagehide"));
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("stop_local", { generation: 9 });
  expect(v.find("table").exists()).toBe(false);
  v.unmount();
});
it("collects only after opt-in and clears the local view", async () => {
  const v = mount(LocalMonitor);
  expect(call).not.toHaveBeenCalled();
  call
    .mockResolvedValueOnce(1)
    .mockResolvedValueOnce([{ ...sample, at_ms: Date.now() }]);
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
  done([sample]);
  await flushPromises();
  expect(v.find("table").exists()).toBe(false);
  v.unmount();
});
it("rejects other devices and retains no rows", async () => {
  const v = mount(LocalMonitor);
  call
    .mockResolvedValueOnce(3)
    .mockResolvedValueOnce([{ ...sample, device: "pi" }]);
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
    .mockResolvedValueOnce([{ ...sample, at_ms: Date.now() }])
    .mockImplementationOnce(() => new Promise(() => {}));
  await v.get("button").trigger("click");
  await vi.advanceTimersByTimeAsync(6100);
  expect(v.text()).toContain("已过期");
  v.unmount();
  expect(call).toHaveBeenLastCalledWith("stop_local", { generation: 4 });
});
it("resumes the same grant and restores hidden samples without duplicate timers", async () => {
  vi.useFakeTimers();
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  const v = mount(LocalMonitor);
  try {
    const first = { ...sample, at_ms: Date.now() };
    call.mockResolvedValueOnce(5).mockResolvedValueOnce([first]);
    await v.get("button").trigger("click");
    await vi.advanceTimersByTimeAsync(0);
    hidden.mockReturnValue(true);
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(12000);
    expect(call).toHaveBeenCalledTimes(2);
    call.mockResolvedValue([
      { ...first, at_ms: Date.now(), process_count: 77 },
      first,
    ]);
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(2000);
    expect(v.findAll("tbody tr")).toHaveLength(2);
    expect(v.text()).toContain("77");
    expect(call).toHaveBeenCalledTimes(4);
    expect(call).toHaveBeenLastCalledWith("read_local", { generation: 5 });
  } finally {
    hidden.mockRestore();
    v.unmount();
  }
});
