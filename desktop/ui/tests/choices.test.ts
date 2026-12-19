// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { invoke } from "@tauri-apps/api/core";
import ScanChoices from "../src/ScanChoices.vue";
import { useInventory } from "../src/inventory";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
beforeEach(() => {
  call.mockReset();
  setActivePinia(createPinia());
  useInventory().state.ready = true;
});
it("never restores authority and passes only a selection id for a fresh scan", async () => {
  const v = mount(ScanChoices, { props: { hash: false, reconcile: true } });
  expect(call).not.toHaveBeenCalled();
  const id = Array(16).fill(5);
  call
    .mockResolvedValueOnce([{ id, label: "示例 保存" }])
    .mockResolvedValueOnce(false)
    .mockResolvedValueOnce([]);
  (v.element as HTMLDetailsElement).open = true;
  await new Promise((resolve) => setTimeout(resolve, 10));
  await flushPromises();
  expect(call).toHaveBeenCalledTimes(1);
  expect(v.text()).toContain("示例 保存");
  await v.get(".choice button").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("scan_choice", {
    id,
    hash: false,
    reconcile: false,
  });
  await v.findAll(".choice button")[1].trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("scan_choices", {
    action: { kind: "remove", id },
  });
  expect(v.text()).not.toContain("示例 保存");
  v.unmount();
});
it("does not start an unreadable saved choice", async () => {
  const v = mount(ScanChoices, { props: { hash: true, reconcile: true } });
  call.mockResolvedValueOnce([{ id: Array(16).fill(4), label: null }]);
  await v.findAll("button")[1].trigger("click");
  await flushPromises();
  expect(v.get(".choice button").attributes("disabled")).toBeDefined();
  v.unmount();
});
