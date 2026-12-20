// @vitest-environment jsdom
import { mount } from "@vue/test-utils";
import { expect, it } from "vitest";
import ModelStatus from "../src/ModelStatus.vue";
import ServiceList from "../src/ServiceList.vue";
const target = {
  device: "local",
  source: "fixture",
  generation: 8,
  model: "demo",
};
const reading = {
  ...target,
  health: { at_ms: 91, ttl_ms: 20, value: false },
  resident: { at_ms: 93, ttl_ms: 50, value: true },
  inference: { at_ms: 96, ttl_ms: 10, value: false },
};
const props = { target, reading, connection: "connected" as const, now: 100 };
it("keeps a listening socket, failed service, resident model and idle inference distinct", async () => {
  const local = { device: "local", source: "Windows SCM", generation: 8 };
  const ports = mount(ServiceList, {
    props: {
      target: local,
      now: 100,
      snapshot: {
        ...local,
        at_ms: 95,
        ttl_ms: 25,
        items: [],
        listeners: [{ port: 11434, listening: true }],
      },
    },
  });
  const v = mount(ModelStatus, { props });
  expect(ports.text()).toContain("有监听");
  const values = () => v.findAll("dd").map((n) => n.text().split(" ")[0]);
  expect(values()).toEqual(["异常", "已驻留", "无推理"]);
  await v.setProps({ now: 106 });
  expect(values()).toEqual(["异常", "已驻留", "已过期"]);
  expect(v.findAll("time")).toHaveLength(3);
  await v.setProps({
    reading: {
      ...target,
      health: { at_ms: 105, ttl_ms: 10, value: null },
      inference: { at_ms: 105, ttl_ms: 10, value: null },
    },
  });
  expect(values()).toEqual(["未知", "已驻留", "未知"]);
  await v.setProps({ stale: true });
  expect(values()).toEqual(["已过期", "已过期", "已过期"]);
  ports.unmount();
  v.unmount();
});
it("does not revive a revoked model subscription after removing the target", async () => {
  const v = mount(ModelStatus, { props });
  await v.setProps({
    connection: "denied",
    target: undefined,
    reading: undefined,
  });
  await v.setProps(props);
  expect(v.text()).not.toContain("demo");
  expect(v.findAll("time")).toHaveLength(0);
  await v.setProps({
    target: { ...target, generation: 9 },
    reading: { ...reading, generation: 9 },
  });
  expect(v.text()).toContain("已驻留");
  await v.setProps(props);
  expect(v.text()).not.toContain("已驻留");
  v.unmount();
});
it("ignores model timestamps outside the Date range", () => {
  const now = Number.MAX_SAFE_INTEGER;
  const v = mount(ModelStatus, {
    props: {
      ...props,
      now,
      reading: { ...target, health: { at_ms: now, ttl_ms: 20, value: true } },
    },
  });
  expect(v.findAll("time")).toHaveLength(0);
  v.unmount();
});
it("rejects older signals and requires a fresh subscription after disconnect", async () => {
  const v = mount(ModelStatus, { props });
  await v.setProps({
    reading: { ...reading, inference: { at_ms: 92, ttl_ms: 100, value: true } },
  });
  expect(v.text()).toContain("无推理");
  await v.setProps({ connection: "offline" });
  await v.setProps({ connection: "connected", reading });
  expect(v.findAll("time")).toHaveLength(0);
  await v.setProps({
    target: { ...target, generation: 9 },
    reading: { ...reading, generation: 9 },
  });
  expect(v.text()).toContain("已驻留");
  v.unmount();
});
it("hides signals on revoked access, disconnect, replacement and mismatched observations", async () => {
  const v = mount(ModelStatus, { props });
  for (const connection of ["offline", "denied", "unconfigured"] as const) {
    await v.setProps({ connection });
    expect(v.text()).not.toContain("demo");
    expect(v.findAll("time")).toHaveLength(0);
  }
  for (const change of [
    { device: "pi" },
    { generation: 9 },
    { model: "different" },
    { source: "other" },
  ]) {
    await v.setProps({
      connection: "connected",
      target: { ...target, ...change },
    });
    expect(v.findAll("time")).toHaveLength(0);
    expect(v.text()).not.toContain("已驻留");
  }
  await v.setProps({ target, now: 90 });
  expect(v.findAll("time")).toHaveLength(0);
  v.unmount();
});
