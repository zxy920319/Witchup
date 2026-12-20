// @vitest-environment jsdom
import { expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { invoke } from "@tauri-apps/api/core";
import BindingStatus from "../src/BindingStatus.vue";
import { useInventory } from "../src/inventory";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("shares confirmed, paused, unreachable and revoked evidence without inventing online state", async () => {
  setActivePinia(createPinia());
  const store = useInventory();
  const schedule = {
    request: "only-id",
    ticket: "test",
    project: "alpha",
    execution: "one",
    origin: "https://example.invalid",
    tool: "demo",
    paired_locally: true,
  };
  store.state = { ...store.state, sequence: 1, schedule };
  const inbox = mount(BindingStatus),
    panel = mount(BindingStatus);
  const call = vi.mocked(invoke);
  expect(inbox.text()).toContain("Hub 状态未知");
  expect(call).not.toHaveBeenCalled();
  call
    .mockResolvedValueOnce(true)
    .mockResolvedValueOnce({
      ...store.state,
      sequence: 2,
      binding_event: { state: "confirmed", at: 100 },
    });
  await inbox.get("[data-probe]").trigger("click");
  await flushPromises();
  expect(call.mock.calls[0]).toEqual(["probe_local", { request: "only-id" }]);
  expect(panel.text()).toContain("上次核对时 Hub 已确认");
  store.state.paused = true;
  await flushPromises();
  expect(inbox.get("[data-probe]").attributes("disabled")).toBeDefined();
  store.state.paused = false;
  await flushPromises();
  call
    .mockRejectedValueOnce(new Error("not for display"))
    .mockResolvedValueOnce({
      ...store.state,
      sequence: 3,
      binding_event: { state: "unconfirmed", at: 200 },
    });
  await panel.get("[data-probe]").trigger("click");
  await flushPromises();
  expect(inbox.text()).toContain("未能确认");
  expect(panel.text()).not.toContain("not for display");
  store.state = {
    ...store.state,
    schedule: null,
    sequence: 4,
    binding_event: { state: "revoked", at: 300 },
  };
  await flushPromises();
  for (const view of [panel, inbox]) {
    expect(view.text()).toContain("已确认撤销");
    expect(view.find("[data-probe]").exists()).toBe(false);
    view.unmount();
  }
});
