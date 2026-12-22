// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import LocalMonitor from "../src/LocalMonitor.vue";
import { createPinia, setActivePinia } from "pinia";
import SystemOverview from "../src/SystemOverview.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
afterEach(() => {
  vi.useRealTimers();
  call.mockReset();
});
it("uses the device link and never asks customers for broker settings", async () => {
  setActivePinia(createPinia());
  const v = mount(LocalMonitor, { props: { hub: "unbound" } });
  await v.get("[data-connect-hub]").trigger("click");
  expect(v.emitted("connect")).toHaveLength(1);
  await v.setProps({ hub: "unsupported" });
  expect(v.text()).toContain("暂未提供资源监控");
  await v.setProps({ hub: "enabled" });
  expect(v.text()).toContain("自动显示服务器资源");
  expect(v.text()).not.toMatch(/树莓派|MQTT|代理地址|状态主题/);
  expect(v.find("[data-connect-hub]").exists()).toBe(false);
  v.unmount();
});
it("preserves history through gaps and marks remote stale independently", async () => {
  vi.useFakeTimers();
  const now = Date.now();
  const latest = {
    at: now,
    uptime: 90000,
    cpu: 13,
    memory: 30,
    disk: 50,
    gpu: null,
  };
  call.mockResolvedValue({
    state: "ok",
    latest,
    hub: [
      { ...latest, at: now - 7200000 },
      { ...latest, at: now - 120000 },
      latest,
    ],
    local: [],
  });
  const v = mount(SystemOverview, {
    props: {
      host: true,
      visible: true,
      gpu: true,
      latest: {
        generation: 1,
        at_ms: now,
        cpu_percent: 34,
        total_bytes: 100,
        available_bytes: 40,
      },
      stale: false,
    },
  });
  await vi.advanceTimersByTimeAsync(1100);
  expect(v.text()).toContain("资源正常");
  expect(v.get(".meters button").attributes("aria-pressed")).toBe("true");
  await v
    .findAll(".chart button")
    .find((b) => b.text() === "CPU")!
    .trigger("click");
  expect(v.get(".plot path[stroke]").attributes("d").match(/M/g)).toHaveLength(
    2,
  );
  await v
    .findAll("button")
    .find((b) => b.text().includes("24"))!
    .trigger("click");
  expect(v.get(".plot path[stroke]").attributes("d").match(/M/g)).toHaveLength(
    3,
  );
  await vi.advanceTimersByTimeAsync(45000);
  expect(v.text()).toContain("采样中断");
  expect(v.text()).toContain("34%");
  await vi.advanceTimersByTimeAsync(30000);
  expect(v.text()).toContain("数据已过期");
  await v
    .findAll("button")
    .find((b) => b.text() === "GPU")!
    .trigger("click");
  expect(v.findAll(".plot path[stroke]")).toHaveLength(1);
  call.mockResolvedValue({ state: "denied", latest: null, hub: [], local: [] });
  await vi.advanceTimersByTimeAsync(5000);
  expect(v.text()).toContain("无查看权限");
  v.unmount();
});

it("reads the last day without starting a monitor and shows VRAM in GiB", async () => {
  const now = Date.now();
  call.mockResolvedValue({
    state: "",
    latest: null,
    hub: [],
    local: [
      { at: now - 6000, vram: 3.5 },
      { at: now - 3000, vram: 7.25, gap: true },
    ],
  });
  const v = mount(SystemOverview, {
    props: { visible: true, gpu: true, host: false, stale: true },
  });
  await flushPromises();
  expect(call).toHaveBeenCalledWith("system_timeline", {
    generation: null,
    localAfter: 0,
    hubAfter: 0,
  });
  expect(v.find(".computer").exists()).toBe(false);
  await v
    .findAll(".chart button")
    .find((b) => b.text() === "显存")!
    .trigger("click");
  expect(v.get(".plot path[stroke]").attributes("d").match(/M/g)).toHaveLength(
    2,
  );
  expect(v.get(".plot").text()).toContain("GiB");
  expect(v.get(".chart").text()).toContain("上下文");
  v.unmount();
});
