// @vitest-environment jsdom
import { expect, it } from "vitest";
import { mount } from "@vue/test-utils";
import ServiceList, { type ServiceSnapshot } from "../src/ServiceList.vue";
const pc = { device: "local", source: "Windows SCM", generation: 1 };
const pi = { device: "pi", source: "Home", generation: 2 };
it("does not attribute a listener to an app, a model or a task", async () => {
  const snapshot = {
    ...snap(pc, 90, "stopped"),
    listeners: [
      { port: 11434, listening: true },
      { port: 8188, listening: null },
    ],
  };
  const v = mount(ServiceList, { props: { target: pc, snapshot, now: 100 } });
  expect(v.text()).toContain("有监听");
  expect(v.text()).toContain("未知");
  expect(v.text()).toContain("推理活动均未核实");
  expect(v.text()).not.toContain("运行中");
  await v.setProps({ now: 170 });
  expect(v.text()).not.toContain("有监听");
  await v.setProps({ target: pi });
  expect(v.text()).not.toContain("11434");
  v.unmount();
});
const snap = (
  target: typeof pc,
  at_ms: number,
  state: "running" | "stopped",
): ServiceSnapshot => ({
  ...target,
  at_ms,
  ttl_ms: 75,
  items: [{ name: "同名服务", state }],
});
it("switches devices, rejects late and stale generations and clears on revocation", async () => {
  const v = mount(ServiceList, {
    props: { target: pc, snapshot: snap(pc, 90, "running"), now: 100 },
  });
  expect(v.text()).toContain("运行中");
  await v.setProps({ target: pi });
  expect(v.text()).not.toContain("同名服务");
  await v.setProps({ snapshot: snap(pi, 95, "stopped") });
  expect(v.text()).toContain("已停止");
  await v.setProps({ snapshot: snap(pc, 99, "running") });
  expect(v.text()).not.toContain("运行中");
  await v.setProps({ snapshot: snap(pi, 80, "running") });
  expect(v.text()).toContain("已停止");
  await v.setProps({ now: 170 });
  expect(v.text()).toContain("已过期");
  expect(v.text()).not.toContain("已停止");
  await v.setProps({ offline: true });
  expect(v.text()).toContain("已离线");
  await v.setProps({
    target: { ...pi, generation: 3 },
    offline: false,
    snapshot: snap(pi, 170, "running"),
  });
  expect(v.text()).toContain("未知");
  await v.setProps({
    snapshot: snap({ ...pi, generation: 3 }, 170, "running"),
  });
  expect(v.text()).toContain("运行中");
  await v.setProps({ target: null });
  expect(v.text()).toContain("未授权");
  expect(v.text()).not.toContain("同名服务");
  v.unmount();
});
it("filters Windows service names and never promotes running into a health claim", async () => {
  const v = mount(ServiceList, {
    props: {
      target: pc,
      now: 100,
      snapshot: {
        ...snap(pc, 90, "running"),
        items: [
          { name: "EventLog", state: "running" },
          { name: "WSearch", state: "unknown" },
        ],
      },
    },
  });
  expect(v.text()).toContain("运行状态不代表服务健康");
  await v.get("input").setValue("搜索");
  expect(v.text()).toContain("未知");
  expect(v.text()).not.toContain("EventLog");
  v.unmount();
});
