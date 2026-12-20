// @vitest-environment jsdom
import { beforeEach, it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "../src/inventory";
import DiskScan from "../src/DiskScan.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke),
  rows = ["C", "D"].map((letter) => ({
    letter,
    token: letter + "1",
    total: 100,
    free: 60,
  }));
async function open() {
  call.mockResolvedValueOnce(rows);
  const v = mount(DiskScan, {
    props: { hash: false, reconcile: true, size: String },
  });
  await flushPromises();
  return v;
}
beforeEach(() => {
  localStorage.clear();
  call.mockReset();
  setActivePinia(createPinia());
  useInventory().state.ready = true;
});
it("defaults to C, runs only after a click and restores confirmed disk selection", async () => {
  const v = await open();
  expect(call).toHaveBeenCalledTimes(1);
  expect(v.get("input").element.checked).toBe(true);
  await v.get("[data-all]").trigger("click");
  call.mockResolvedValueOnce(true).mockResolvedValueOnce({ sequence: -1 });
  await v.get("[data-start-disks]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("scan_disks", {
    selection: [
      ["C", "C1"],
      ["D", "D1"],
    ],
    hash: false,
    reconcile: false,
  });
  v.unmount();
  const next = await open();
  expect(next.findAll("input").every((x) => x.element.checked)).toBe(true);
  next.unmount();
});
it("rejects stale disks and never starts if none selected", async () => {
  localStorage.setItem("inventory.drives.v1", JSON.stringify(["Cprevious"]));
  const v = await open();
  expect(v.text()).toContain("已更换");
  expect(v.get("[data-start-disks]").attributes("disabled")).toBeDefined();
  v.unmount();
});
