// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Applications from "../src/Applications.vue";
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
it("loads software registrations only by explicit action and keeps system settings separate", async () => {
  const v = mount(Applications, {
    props: { size: (n) => String(n ?? "未知") },
  });
  const row = {
    name: "<svg onload=alert()>",
    version: null,
    publisher: "Fixture",
    location: "C:\\Demo",
    user: true,
    view32: false,
    estimated: null,
  };
  expect(call).not.toHaveBeenCalled();
  call.mockResolvedValueOnce({
    partial: true,
    rows: [
      row,
      {
        ...row,
        user: false,
        publisher: null,
        location: null,
        estimated: null,
        name: "Unknown",
      },
    ],
  });
  await v.get("button").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("installed");
  expect(v.findAll("tbody tr")).toHaveLength(2);
  expect(v.find("tbody svg").exists()).toBe(false);
  expect(v.text()).toContain("未登记 · 待核对");
  expect(v.text()).toContain("版本未知");
  expect(v.text()).toContain("位置未登记或不适用");
  expect(v.text()).toContain("未经签名核验");
  expect(call).toHaveBeenCalledTimes(1);
  expect(v.text()).toContain("部分来源");
  await v.get('[aria-label="登记范围"]').setValue("user");
  expect(v.text()).not.toContain("Unknown");
  await v.get("[data-filter]").setValue("Fixture");
  expect(v.findAll("tbody tr")).toHaveLength(1);
  await v.get("input[type=checkbox]").setValue(true);
  expect(v.findAll("tbody tr")).toHaveLength(0);
  await v.findAll("button")[1].trigger("click");
  expect(call).toHaveBeenLastCalledWith("app_settings");
  v.unmount();
});
it("discards registry results after the user clears the pending query", async () => {
  const v = mount(Applications, { props: { size: () => "" } });
  let finish!: (r: unknown) => void;
  call.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  await v.get("button").trigger("click");
  await v.findAll("button")[2].trigger("click");
  finish({ rows: [{ name: "late fixture" }] });
  await flushPromises();
  expect(v.text()).not.toContain("late fixture");
  expect(v.find("section").exists()).toBe(false);
  v.unmount();
});
it("separates process consent and expires counts without polling", async () => {
  vi.useFakeTimers();
  const v = mount(Applications, { props: { size: () => "" } });
  try {
    call.mockResolvedValueOnce({
      sampled: true,
      incomplete: true,
      rows: [{ name: "fixture", observed: 2 }],
    });
    await v.get("[data-usage]").trigger("click");
    await flushPromises();
    expect(call).toHaveBeenCalledWith("installed", { usage: true });
    expect(v.text()).toContain("部分进程不可读");
    expect(v.findAll("td")[3].text()).toBe("2");
    await vi.advanceTimersByTimeAsync(10000);
    expect(v.findAll("td")[3].text()).toBe("已过期");
    expect(call).toHaveBeenCalledTimes(1);
  } finally {
    vi.useRealTimers();
    v.unmount();
  }
});
it("refreshes observed counts without confusing adjacent folders or stale values", async () => {
  const v = mount(Applications, { props: { size: () => "" } });
  for (const observed of [1, 0]) {
    call.mockResolvedValueOnce({
      sampled: true,
      rows: [
        { name: "one", location: "C:\\demo\\中文", observed },
        { name: "other", location: "C:\\demo\\中文2", observed: 0 },
        { name: "unknown", location: null, observed: null },
      ],
    });
    await v.get("[data-usage]").trigger("click");
    await flushPromises();
    expect(v.findAll("tbody tr").map((r) => r.findAll("td")[3].text())).toEqual(
      [observed ? "1" : "未观察到", "未观察到", "未知"],
    );
  }
  expect(call.mock.calls).toEqual([
    ["installed", { usage: true }],
    ["installed", { usage: true }],
  ]);
  v.unmount();
});
it("requests a read-only cache preview without accepting a path or command", async () => {
  const v = mount(Applications, { props: { size: (n) => String(n) } });
  for (const kind of ["pip", "uv", "npm"]) {
    await v.get('[aria-label="缓存工具"]').setValue(kind);
    expect(v.text()).not.toContain("跳过 2 项");
    call.mockResolvedValueOnce({
      files: 3,
      bytes: 15,
      skipped: 2,
      tool_found: false,
      truncated: false,
    });
    await v.get("[data-cache-preview]").trigger("click");
    await flushPromises();
    expect(call).toHaveBeenLastCalledWith("cache_preview", { kind });
    expect(v.text()).toContain("跳过 2 项");
    expect(v.text()).toContain("未找到工具");
  }
  v.unmount();
});
it("offers a fixed action only after complete preview and reports actual growth", async () => {
  const v = mount(Applications, { props: { size: String } });
  call
    .mockResolvedValueOnce({
      files: 3,
      bytes: 15,
      skipped: 0,
      tool_found: true,
      truncated: false,
    })
    .mockResolvedValueOnce({ code: 0, before: 15, after: 28 });
  await v.get("[data-cache-preview]").trigger("click");
  await flushPromises();
  await v.get("[data-cache-apply]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("cache_apply", { kind: "npm" });
  expect(v.text()).toContain("退出码 0 · 增加 13 字节");
  expect(v.find("[data-cache-apply]").exists()).toBe(false);
  v.unmount();
});
it("distinguishes an inaccessible cache from an empty one", async () => {
  const v = mount(Applications, { props: { size: () => "0" } });
  call.mockResolvedValueOnce({
    unavailable: true,
    tool_found: false,
    files: 0,
    bytes: 0,
    skipped: 0,
  });
  await v.get("[data-cache-preview]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("无法统计");
  expect(v.text()).not.toContain("0 个文件");
  expect(v.text()).toContain("常用位置未找到工具");
  v.unmount();
});
