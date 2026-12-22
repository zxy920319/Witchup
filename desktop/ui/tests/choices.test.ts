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
  await v.get("[data-refresh-choices]").trigger("click");
  await flushPromises();
  expect(v.get(".choice button").attributes("disabled")).toBeDefined();
  v.unmount();
});
it("submits only ordered selected identities and preserves selection after a refresh", async () => {
  const v = mount(ScanChoices, { props: { hash: true, reconcile: true } });
  const rows = [1, 2, 3].map((n) => ({
    id: Array(16).fill(n),
    label: "private" + n,
  }));
  call
    .mockResolvedValueOnce(rows)
    .mockResolvedValueOnce(false)
    .mockResolvedValueOnce(rows);
  await v.get("[data-refresh-choices]").trigger("click");
  await flushPromises();
  const boxes = v.findAll(".choice input");
  await boxes[2].setValue(true);
  expect(v.get("[data-scan-selected]").attributes("disabled")).toBeUndefined();
  await boxes[0].setValue(true);
  await v.get("[data-scan-selected]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("scan_choice", {
    id: rows[2].id,
    additional: [rows[0].id],
    hash: false,
    reconcile: false,
  });
  await v.get("[data-refresh-choices]").trigger("click");
  await flushPromises();
  expect(v.get("[data-scan-selected]").attributes("disabled")).toBeUndefined();
  call
    .mockResolvedValueOnce(structuredClone(rows))
    .mockRejectedValueOnce("保存失败")
    .mockResolvedValueOnce(structuredClone([rows[0], rows[2]]));
  for (let i = 0; i < 3; i++) {
    await v.findAll(".choice")[1].findAll("button")[1].trigger("click");
    await flushPromises();
    expect(
      v.findAll(".choice input").filter((b) => b.element.checked),
    ).toHaveLength(2);
  }
  expect(v.findAll(".choice")).toHaveLength(2);
  call.mockResolvedValueOnce([rows[2]]);
  await v.findAll(".choice")[0].findAll("button")[1].trigger("click");
  await flushPromises();
  expect(v.get(".choice input").element.checked).toBe(true);
  v.unmount();
});
it("pages a batch without supplying paths and discards results on change", async () => {
  const v = mount(ScanChoices, { props: { hash: false, reconcile: false } });
  const store = useInventory();
  store.state.model_batch = 9;
  const id = Array(16).fill(8);
  call
    .mockResolvedValueOnce([{ id, label: "local" }])
    .mockResolvedValueOnce(
      Array.from({ length: 51 }, (_, i) => ({
        path: "item-" + i,
        bytes: 40,
        precision: "fp16",
      })),
    )
    .mockResolvedValueOnce([{ path: "last", bytes: 1, precision: null }]);
  await v.get("[data-refresh-choices]").trigger("click");
  await flushPromises();
  await v.findAll(".choice button")[2].trigger("click");
  await flushPromises();
  expect(v.findAll("li")).toHaveLength(50);
  await v.findAll("[data-model-page] button")[1].trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("batch_models", {
    batch: 9,
    id,
    offset: 50,
  });
  expect(v.text()).toContain("last");
  store.state.model_batch = null;
  await flushPromises();
  expect(v.find("[data-model-page]").exists()).toBe(false);
  v.unmount();
});

it("scans recommended positions without requiring a saved folder", async () => {
  const catalog = {
    recommendations: () => [
      { path: "F:\\Sample", index: 3, title: "开发项目" },
    ],
    loadingSuggestions: () => false,
    message: () => "",
  };
  const v = mount(ScanChoices, {
    props: {
      hash: false,
      reconcile: false,
      scanId: 71,
      catalog: catalog as never,
    },
  });
  expect(v.text()).toContain("本次已选 1 个目录");
  call.mockResolvedValueOnce(false);
  await v.get("[data-scan-selected]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("scan_suggestions", {
    id: 71,
    indices: [3],
    ids: [],
    hash: false,
    minimum: 0,
    reconcile: false,
  });
  expect(call).toHaveBeenCalledTimes(1);
  v.unmount();
});
