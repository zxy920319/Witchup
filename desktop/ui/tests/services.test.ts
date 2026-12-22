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
it("keeps revoked service generations retired across target changes", async () => {
  const props = { target: pc, snapshot: snap(pc, 95, "running"), now: 100 };
  const v = mount(ServiceList, { props });
  await v.setProps({ target: null, snapshot: null });
  await v.setProps(props);
  expect(v.text()).not.toContain("同名服务");
  const other = { ...pc, device: "other" };
  await v.setProps({ target: other, snapshot: snap(other, 96, "stopped") });
  expect(v.text()).toContain("已停止");
  await v.setProps(props);
  expect(v.text()).not.toContain("同名服务");
  const next = { ...pc, generation: 2 };
  await v.setProps({ target: next, snapshot: snap(next, 97, "running") });
  expect(v.text()).toContain("运行中");
  v.unmount();
});
it("keeps service details scoped to the selected device and grant and deduplicates cached polls", async () => {
  const current = snap(pc, 95, "running");
  const old = snap(pc, 70, "stopped");
  const view = mount(ServiceList, {
    props: {
      target: pc,
      snapshot: current,
      now: 100,
      history: [
        current,
        current,
        old,
        snap(pi, 65, "running"),
        snap({ ...pc, generation: 0 }, 60, "running"),
        snap(pc, 110, "running"),
      ],
    },
  });
  await view.get("input").setValue("同名");
  await view.get("button.detail").trigger("click");
  expect(view.findAll("ol li")).toHaveLength(2);
  expect(view.get("ol").text()).toContain("已停止");
  await view.get("button.detail").trigger("click");
  expect(view.find("ol").exists()).toBe(false);
  expect(view.get("input").element.value).toBe("同名");
  await view.get("button.detail").trigger("click");
  await view.setProps({ target: pi, snapshot: snap(pi, 99, "running") });
  expect(view.find("ol").exists()).toBe(false);
  await view.get("button.detail").trigger("click");
  expect(view.text()).not.toContain("已停止");
  await view.setProps({ target: null });
  expect(view.find("ol").exists()).toBe(false);
  view.unmount();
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
  await v.setProps({ offline: false, snapshot: snap(pi, 169, "running") });
  expect(v.text()).not.toContain("运行中");
  expect(v.text()).toContain("未知");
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
it("does not revive a cleared service or listener from a delayed same-grant poll", async () => {
  const first = {
    ...snap(pc, 95, "running"),
    listeners: [{ port: 11434, listening: true }],
  };
  const v = mount(ServiceList, {
    props: { target: pc, snapshot: first, now: 100 },
  });
  await v.get("button.detail").trigger("click");
  await v.setProps({ snapshot: null });
  expect(v.text()).not.toContain("11434");
  for (const at_ms of [90, 95]) {
    await v.setProps({ snapshot: { ...first, at_ms } });
    expect(v.text()).not.toContain("同名服务");
    expect(v.text()).not.toContain("有监听");
  }
  await v.setProps({ snapshot: { ...first, at_ms: 96 }, history: [first] });
  expect(v.text()).toContain("有监听");
  expect(v.find("ol").exists()).toBe(false);
  await v.get("button.detail").trigger("click");
  expect(v.findAll("ol li")).toHaveLength(1);
  await v.setProps({ offline: true });
  expect(v.text()).not.toContain("同名服务");
  expect(v.text()).not.toContain("11434");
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
