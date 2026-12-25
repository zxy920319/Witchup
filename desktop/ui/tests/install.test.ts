// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import VolumeSnapshot from "../src/VolumeSnapshot.vue";
import InstallCheck from "../src/InstallCheck.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
beforeEach(() => call.mockReset());
it("requests only a closed tool and action and never treats installation as login", async () => {
  const v = mount(InstallCheck);
  expect(call).not.toHaveBeenCalled();
  call.mockResolvedValueOnce({
    tool: "codex",
    source: "standalone",
    version: "0.175.0",
    status: "verified",
  });
  await v.find("button").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("inspect_install", {
    action: "default",
    tool: "codex",
  });
  expect(v.text()).toContain("不检查登录状态");
  expect(v.text()).toContain("0.175.0");
  await v.find("select").setValue("dsh");
  expect(v.text()).not.toContain("0.175.0");
  call.mockResolvedValueOnce({
    tool: "dsh",
    source: "本机自选",
    status: "wrapper",
  });
  await v.findAll("button")[1].trigger("click");
  await flushPromises();
  expect(v.text()).toContain("禁止执行");
  call.mockResolvedValueOnce({
    tool: "dsh",
    source: "本机自选",
    status: "changed",
  });
  await v.findAll("button")[2].trigger("click");
  await flushPromises();
  expect(v.text()).toContain("文件已变更");
  v.unmount();
});
it("drops mismatched, cancelled and late results", async () => {
  const v = mount(InstallCheck);
  call
    .mockResolvedValueOnce({ tool: "agy", status: "verified" })
    .mockResolvedValueOnce(null);
  await v.find("button").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("检查未完成");
  await v.find("button").trigger("click");
  await flushPromises();
  expect(v.text()).not.toContain("检查未完成");
  let finish!: (r: unknown) => void;
  call.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  await v.find("button").trigger("click");
  await v.find("details").trigger("toggle");
  finish({ tool: "codex", status: "verified" });
  await flushPromises();
  expect(v.text()).not.toContain("已核验");
  v.unmount();
});
it("keeps the online volume and drops stale values on disconnect", async () => {
  const v = mount(VolumeSnapshot);
  for (const online of [true, false, true]) {
    const bytes = (n: number) => String(n * 2 ** 30);
    call.mockResolvedValueOnce([
      { drive: "C", total: bytes(100), free: bytes(40) },
      {
        drive: "D",
        total: online ? bytes(200) : null,
        free: online ? bytes(15) : null,
      },
    ]);
    await v.get("button").trigger("click");
    await flushPromises();
    expect(v.text()).toContain("已用 60.00 GiB");
    expect(v.text()).toContain("可用 40.00 GiB");
    expect(v.text().includes("已用 185.00 GiB")).toBe(online);
    expect(v.text().includes("可用 15.00 GiB")).toBe(online);
    expect(v.text().includes("容量不可用")).toBe(!online);
    expect(v.findAll("progress")).toHaveLength(online ? 2 : 1);
  }
  v.unmount();
});
it("clears quota snapshots on timeout and on an unavailable volume", async () => {
  vi.useFakeTimers();
  const v = mount(VolumeSnapshot);
  try {
    const row = { drive: "D", total: "3221225472", free: "1073741824" };
    call
      .mockResolvedValueOnce([row])
      .mockResolvedValueOnce([row])
      .mockRejectedValueOnce(Error());
    await v.get("button").trigger("click");
    await flushPromises();
    expect(call).toHaveBeenCalledWith("selected_capacity");
    expect(v.text()).toContain("已用 2.00 GiB");
    await vi.advanceTimersByTimeAsync(15000);
    expect(v.find("progress").exists()).toBe(false);
    await v.get("button").trigger("click");
    await flushPromises();
    expect(v.text()).toContain("可用 1.00 GiB");
    await v.get("button").trigger("click");
    await flushPromises();
    expect(v.text()).toContain("容量不可用");
    expect(v.find("progress").exists()).toBe(false);
  } finally {
    vi.useRealTimers();
    v.unmount();
  }
});
