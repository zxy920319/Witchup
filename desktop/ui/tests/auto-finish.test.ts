// @vitest-environment jsdom
import { it, expect, vi, afterEach } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import AutoFinish from "../src/AutoFinish.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const initial = { generation: 0, attempts: 0, enabled: false, state: "off" };
const props = { cursor: Array(16).fill(3), initial, phase: "applied" };
afterEach(() => call.mockReset());
it("honors native refusal, then binds and revokes just this execution", async () => {
  const v = mount(AutoFinish, { props });
  const box = v.get("input");
  expect(box.element.checked).toBe(false);
  call
    .mockResolvedValueOnce(initial)
    .mockResolvedValueOnce({
      ...initial,
      generation: 1,
      enabled: true,
      state: "waiting",
    })
    .mockResolvedValueOnce({ ...initial, generation: 2 });
  for (const checked of [false, true, false]) {
    await box.trigger("click");
    await flushPromises();
    expect(box.element.checked).toBe(checked);
  }
  expect(call).toHaveBeenLastCalledWith("auto_finish", {
    cursor: props.cursor,
    generation: 1,
    enabled: false,
  });
  v.unmount();
});
it("restores outstanding attempts and refreshes the terminal outcome", async () => {
  const v = mount(AutoFinish, {
    props: {
      ...props,
      initial: { ...initial, enabled: true, state: "verify", attempts: 2 },
    },
  });
  expect(v.text()).toContain("待核实");
  expect(v.text()).toContain("2 次");
  await v.setProps({ initial: { ...initial, state: "done" } });
  expect(v.get("input").element.disabled).toBe(true);
  expect(v.text()).toContain("Hub 已确认完成");
  expect(call).not.toHaveBeenCalled();
  v.unmount();
});
it.each(["unknown", "cancelled", "complete"])("never starts %s", (phase) => {
  const v = mount(AutoFinish, { props: { ...props, phase } });
  expect(v.get("input").element.disabled).toBe(true);
  v.unmount();
});
