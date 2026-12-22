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
  if (localStorage.getItem("inventory.plan.v1"))
    call.mockResolvedValueOnce([{ id: Array(16).fill(3), label: "extra" }]);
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
    quick: true,
    hash: false,
    reconcile: false,
  });
  v.unmount();
  const next = await open();
  expect(next.findAll(".disk-grid input").every((x) => x.element.checked)).toBe(
    true,
  );
  next.unmount();
});
it("rejects stale disks and never starts if none selected", async () => {
  localStorage.setItem("inventory.drives.v1", JSON.stringify(["Cprevious"]));
  const v = await open();
  expect(v.text()).toContain("已更换");
  expect(v.get("[data-start-disks]").attributes("disabled")).toBeDefined();
  v.unmount();
});

it("combines disks and saved folders and remembers independent model choices", async () => {
  const v = await open();
  await v.setProps({ hash: true });
  await v.findAll("select")[1].setValue("16");
  const id = Array(16).fill(3);
  call.mockResolvedValueOnce([{ id, label: "extra" }]);
  await v.get("[data-settings]").trigger("click");
  await flushPromises();
  await v.get("[data-extra-choice]").setValue(true);
  call.mockResolvedValueOnce(false);
  await v.get("[data-start-disks]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("scan_disks", {
    selection: [["C", "C1"]],
    hash: true,
    reconcile: true,
    minimum: 16,
    extra: [id],
  });
  await v.get("select").setValue("models");
  expect(v.get("[data-start-disks]").attributes("disabled")).toBeDefined();
  await v.get("[data-extra-choice]").setValue(true);
  await v.get("[data-model-hash]").setValue(true);
  v.unmount();
  const again = await open();
  await again.get("select").setValue("models");
  call.mockResolvedValueOnce(false);
  await again.get("[data-start-disks]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("scan_disks", {
    selection: [],
    hash: true,
    reconcile: true,
    collection: "models",
    extra: [id],
  });
  again.unmount();
});

it("passes the same threshold to a folder pick, never to metadata scans", async () => {
  const v = await open();
  await v.setProps({ hash: true });
  await v.findAll("select")[1].setValue("16");
  call.mockResolvedValue(false);
  await useInventory().start(true);
  expect(call).toHaveBeenLastCalledWith("pick_scan", {
    excludePrivate: false,
    hash: true,
    reconcile: false,
    minimum: 16,
  });
  await useInventory().start(false);
  expect(call).toHaveBeenLastCalledWith("pick_scan", {
    excludePrivate: false,
    hash: false,
    reconcile: false,
  });
  v.unmount();
});

it("requests MFT only for one explicit scan on a capable drive", async () => {
  call.mockResolvedValueOnce(rows.map((r) => ({ ...r, mft: true })));
  const v = mount(DiskScan, {
    props: { hash: false, reconcile: false, size: String },
  });
  await flushPromises();
  expect(v.get("[data-mft]").element).toHaveProperty("checked", false);
  await v.get("[data-mft]").setValue(true);
  await v.get("[data-all]").trigger("click");
  expect(v.find("[data-mft]").exists()).toBe(false);
  await v.findAll("input")[1].setValue(false);
  expect(v.get("[data-mft]").element).toHaveProperty("checked", false);
  await v.get("[data-mft]").setValue(true);
  call.mockResolvedValueOnce(false);
  await v.get("[data-start-disks]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith(
    "scan_disks",
    expect.objectContaining({ quick: true, mft: true }),
  );
  expect(v.get("[data-mft]").element).toHaveProperty("checked", false);
  v.unmount();
});
