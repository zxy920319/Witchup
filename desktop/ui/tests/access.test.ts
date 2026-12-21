// @vitest-environment jsdom
import { mount } from "@vue/test-utils";

import { beforeEach, afterEach, expect, it, vi } from "vitest";
import Access from "../src/AccessSettings.vue";
const call = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (op: string, ...args: unknown[]) =>
    op === "model_settings_read"
      ? Promise.resolve({ preference: null })
      : call(op, ...args),
}));
const active = {
  sequence: 7,
  check: "matched",
  can_recheck: true,
  pairing: {
    origin: "https://hub.invalid:8443",
    device: "device-a",
    project: "project-b",
    memory_read: false,
    execution_start: true,
    vault_manage: null,
    checked_at: 123456,
    expires_at: null,
  },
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
it("drops a timed grant even during a stalled refresh and rejects a late copy", async () => {
  vi.setSystemTime(new Date(100000));
  const timed = { ...active, pairing: { ...active.pairing, expires_at: 103 } };
  let late!: (v: unknown) => void;
  call
    .mockResolvedValueOnce(timed)
    .mockImplementationOnce(() => new Promise((resolve) => (late = resolve)));
  const v = mount(Access);
  try {
    await vi.advanceTimersByTimeAsync(2999);
    expect(v.text()).toContain("授权有效至");
    expect(v.text()).toContain("device-a");
    await vi.advanceTimersByTimeAsync(1);
    expect(v.text()).toContain("原授权已到期");
    expect(v.text()).not.toContain("device-a");
    late(timed);
    await vi.advanceTimersByTimeAsync(1);
    expect(v.text()).not.toContain("hub.invalid");
    expect(v.find("[data-recheck]").exists()).toBe(true);
    expect(v.find("[data-revoke-monitor]").exists()).toBe(true);
  } finally {
    v.unmount();
  }
});
it("masks cached grants across reconnect while allowing local revocation", async () => {
  call
    .mockResolvedValueOnce(active)
    .mockResolvedValueOnce(true)
    .mockResolvedValueOnce({ ...active, monitor: null })
    .mockResolvedValueOnce({
      ...active,
      monitor: null,
      sequence: 9,
      check: "mismatch",
      pairing: null,
    });
  const v = mount(Access);
  await vi.advanceTimersByTimeAsync(1);
  expect(v.text()).toContain("device-a");
  expect(v.text()).toContain("https://hub.invalid:8443");
  await v.setProps({ offline: true, bindingFloor: Infinity });
  expect(v.text()).not.toContain("hub.invalid");
  expect(v.text()).not.toContain("device-a");
  expect(v.find("[data-recheck]").exists()).toBe(false);
  await v.get("[data-revoke-monitor]").trigger("click");
  await vi.advanceTimersByTimeAsync(1);
  expect(call).toHaveBeenCalledWith("revoke_monitor", { generation: 4 });
  await v.setProps({ offline: false, bindingFloor: 8 });
  expect(v.text()).not.toContain("project-b");
  expect(v.text()).toContain("尚未重新核对");
  await vi.advanceTimersByTimeAsync(2100);
  expect(v.text()).toContain("绑定冲突");
  expect(v.text()).not.toContain("hub.invalid");
  expect(v.text()).not.toContain("device-a");
  v.unmount();
});
it("rechecks the original native binding with no renderer-selected identity", async () => {
  call
    .mockResolvedValueOnce(active)
    .mockResolvedValueOnce(true)
    .mockResolvedValueOnce({
      ...active,
      check: "checking",
      pairing: null,
      can_recheck: false,
    })
    .mockResolvedValueOnce({ ...active, check: "mismatch", pairing: null });
  const v = mount(Access);
  await vi.advanceTimersByTimeAsync(1);
  expect(v.text()).toContain("Memory 读取 拒绝");
  expect(v.text()).toContain("Vault 管理 未核实");
  await v.get("[data-recheck]").trigger("click");
  await vi.advanceTimersByTimeAsync(1);
  expect(call.mock.calls[1]).toEqual(["recheck_binding"]);
  expect(v.text()).not.toContain("device-a");
  await vi.advanceTimersByTimeAsync(2100);
  expect(v.text()).toContain("绑定冲突");
  expect(v.text()).not.toContain("project-b");
  v.unmount();
});
it("reports only checked identities and removes them on conflict or unavailable status", async () => {
  call
    .mockResolvedValueOnce(active)
    .mockResolvedValueOnce({ ...active, check: "mismatch" })
    .mockRejectedValueOnce("busy");
  const v = mount(Access);
  await vi.advanceTimersByTimeAsync(1);
  expect(v.text()).toContain("device-a");
  expect(v.text()).toContain("仅读取文件信息");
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

it("separates receiver failure from project access and keeps both AI paths discoverable", async () => {
  call.mockResolvedValue({ ...active, receiver_check: "client" });
  const v = mount(Access);
  await vi.advanceTimersByTimeAsync(1);
  expect(v.text()).toContain("暂不能接收任务");
  expect(v.text()).toContain("project-b");
  await v.findAll(".settings-tabs button")[1].trigger("click");
  expect(v.get("[data-model-settings]").isVisible()).toBe(true);
  expect(v.text()).toContain("本机工具检查");
  v.unmount();
});

it("keeps new scans and diagnostics out of general while retaining stop controls", async () => {
  call.mockImplementation(async (op) =>
    op === "access_status" ? active : op === "login_entry" ? false : null,
  );
  const v = mount(Access);
  await vi.advanceTimersByTimeAsync(1);
  await v.findAll(".settings-tabs button")[0].trigger("click");
  await vi.advanceTimersByTimeAsync(1);
  const general = v.get("section.wu-flat");
  expect(general.text()).not.toContain("选择目录");
  expect(general.text()).not.toContain("开启查询");
  expect(general.get("[data-cancel-scan]").isVisible()).toBe(true);
  expect(general.get("[data-revoke-monitor]").isVisible()).toBe(true);
  expect(call.mock.calls.some(([op]) => op === "local_status")).toBe(false);
  v.unmount();
});

it("项目范围随设备恢复更新，无需离开高级页", async () => {
  call.mockResolvedValue(null);
  const v = mount(Access, { props: { projectLabel: "正在核对 Hub 连接。" } });
  try {
    await v.findAll("button").find(b => b.text() === "高级")!.trigger("click");
    expect(v.text()).toContain("正在核对 Hub 连接。");
    await v.setProps({ projectLabel: "已连接 7 个项目。" });
    expect(v.text()).toContain("已连接 7 个项目。");
  } finally {
    v.unmount();
  }
});
