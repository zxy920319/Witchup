// @vitest-environment jsdom
import { mount } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import { beforeEach, afterEach, expect, it, vi } from "vitest";
import Access from "../src/AccessSettings.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const active = {
  check: "matched",
  pairing: { device: "device-a", project: "project-b" },
  scan: 17,
  hashing: false,
  monitor: [4, { services: false, performance: true }],
};
beforeEach(() => {
  vi.useFakeTimers();
  call.mockReset();
  // jsdom lacks the native dialog methods. The Windows smoke checks the actual modal.
  Object.assign(HTMLDialogElement.prototype, {
    showModal: vi.fn(),
    close: vi.fn(),
  });
});
afterEach(() => {
  Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
  vi.useRealTimers();
});
it("reports only checked identities and removes them on conflict or unavailable status", async () => {
  call
    .mockResolvedValueOnce(active)
    .mockResolvedValueOnce({ ...active, check: "mismatch" })
    .mockRejectedValueOnce("busy");
  const v = mount(Access);
  await vi.advanceTimersByTimeAsync(1);
  expect(v.text()).toContain("device-a");
  expect(v.text()).toContain("仅文件信息");
  expect(v.text()).toContain("GPU 和磁盘性能");
  expect(v.text()).not.toContain("服务和监听端口");
  await vi.advanceTimersByTimeAsync(2000);
  expect(v.text()).toContain("绑定冲突");
  expect(v.text()).not.toContain("project-b");
  await vi.advanceTimersByTimeAsync(2000);
  expect(v.find("[data-cancel-scan]").exists()).toBe(false);
  expect(v.text()).toContain("暂时无法核对");
  v.unmount();
});
it.each([
  ["cancel-scan", "cancel", 17],
  ["revoke-monitor", "revoke_monitor", 4],
] as const)(
  "targets the displayed generation only for %s",
  async (selector, command, generation) => {
    call
      .mockResolvedValueOnce(active)
      .mockResolvedValueOnce(false)
      .mockResolvedValueOnce({ ...active, scan: 18, monitor: null });
    const v = mount(Access);
    await vi.advanceTimersByTimeAsync(1);
    await v.get("[data-" + selector + "]").trigger("click");
    await vi.advanceTimersByTimeAsync(1);
    expect(call.mock.calls[1]).toEqual([command, { generation }]);
    expect(call).toHaveBeenCalledTimes(3);
    expect(v.text()).toContain("未影响新任务");
    v.unmount();
  },
);
it("does not restore access from a late status reply", async () => {
  let done!: (data: unknown) => void;
  call.mockImplementationOnce(() => new Promise((r) => (done = r)));
  const v = mount(Access);
  await vi.advanceTimersByTimeAsync(4100);
  done(active);
  await vi.advanceTimersByTimeAsync(1);
  expect(v.text()).not.toContain("device-a");
  expect(v.find("[data-revoke-monitor]").exists()).toBe(false);
  v.unmount();
});
