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
  expect(boxes.every((b) => b.element.checked)).toBe(true);
  for (const box of boxes) await box.setValue(false);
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
  expect(v.get("[data-scan-selected]").attributes("disabled")).toBeDefined();
  await v.get(".recommend-list input").setValue(true);
  expect(v.text()).toContain("已选 1 个目录");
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

it("orders recommendations by size, saves only checked items, then scans the new id", async () => {
  const items = Array.from({ length: 7 }, (_, index) => ({
    index,
    path: "D:\\Example\\" + index,
    bytes: index,
    title: "项目",
  }));
  const catalog = {
    recommendations: (saved: string[]) =>
      items.filter((r) => !saved.includes(r.path)),
    loadingSuggestions: () => false,
  };
  const view = mount(ScanChoices, {
    props: {
      hash: false,
      reconcile: false,
      catalog: catalog as never,
      scanId: 8,
    },
  });
  const id = Array(16).fill(3);
  call
    .mockResolvedValueOnce([])
    .mockResolvedValueOnce(undefined)
    .mockResolvedValueOnce([{ id, label: items[6].path }])
    .mockResolvedValueOnce(false);
  await view.get("[data-refresh-choices]").trigger("click");
  await flushPromises();
  expect(view.find("[data-save-selected]").exists()).toBe(false);
  expect(view.findAll(".recommend-list input")).toHaveLength(7);
  await view.get(".recommend-list input").setValue(true);
  await view.get("[data-save-selected]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("use_groups", {
    id: 8,
    indices: [6],
    save: true,
  });
  expect(view.get(".choice input").element.checked).toBe(true);
  expect(view.find("[data-save-selected]").exists()).toBe(false);
  await view.get("[data-scan-selected]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("scan_choice", {
    id,
    additional: [],
    hash: false,
    reconcile: false,
  });
  expect(view.text()).toContain("已取消扫描");
  view.unmount();
});
it("deduplicates children and lets users drop unavailable paths without deleting favorites", async () => {
  const rows = ["D:\\Work\\child", "D:\\work", "D:\\offline"].map(
    (label, i) => ({ label, id: Array(16).fill(i + 1) }),
  );
  call
    .mockResolvedValueOnce(rows)
    .mockRejectedValueOnce("unavailable:" + JSON.stringify([rows[2].label]))
    .mockResolvedValueOnce(false);
  const v = mount(ScanChoices, { props: { hash: false, reconcile: false } });
  await v.get("[data-refresh-choices]").trigger("click");
  await flushPromises();
  await v.get("[data-scan-selected]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith(
    "scan_choice",
    expect.objectContaining({ id: rows[1].id, additional: [rows[2].id] }),
  );
  await v.get(".feedback button").trigger("click");
  expect(v.findAll(".choice")).toHaveLength(3);
  await v.get("[data-scan-selected]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith(
    "scan_choice",
    expect.objectContaining({ id: rows[1].id, additional: [] }),
  );
  v.unmount();
});

it("selects a workspace, supports exceptions and excludes worktrees from group selection", async () => {
  const items = ["one", "two", "linked"].map((name, index) => ({
    path: "D:\\Personal Projects\\" + name,
    index,
    bytes: 100,
    marker: index === 2 ? "Git 工作树或子模块" : "Git 仓库",
    kind: "projects",
    title: "项目",
  }));
  const catalog = {
    recommendations: () => items,
    loadingSuggestions: () => false,
  };
  const v = mount(ScanChoices, {
    props: {
      hash: false,
      reconcile: false,
      catalog: catalog as never,
      scanId: 8,
    },
  });
  const group = v.get(".workspace summary input");
  await group.setValue(true);
  expect(v.get("[data-save-selected]").text()).toContain("2");
  await v.get(".workspace label input").setValue(false);
  expect(v.get("[data-save-selected]").text()).toContain("1");
  expect((group.element as HTMLInputElement).indeterminate).toBe(true);
  call.mockResolvedValueOnce(undefined).mockResolvedValueOnce([]);
  await v.get("[data-save-selected]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("use_groups", {
    id: 8,
    indices: [1],
    save: true,
  });
  v.unmount();
});

it("keeps the saved category and scans a selected ancestor only once", async () => {
  const catalog = {
    recommendations: () => [
      {
        path: "D:\\dev\\repo",
        index: 7,
        bytes: 100,
        marker: "Git 仓库",
        kind: "projects",
        title: "Git 仓库",
      },
    ],
    loadingSuggestions: () => false,
  };
  const v = mount(ScanChoices, {
    props: {
      hash: false,
      reconcile: false,
      catalog: catalog as never,
      scanId: 8,
    },
  });
  const store = useInventory();
  store.state.ready = true;
  store.knownGroups = {};
  call
    .mockResolvedValueOnce([
      {
        id: Array(16).fill(7),
        label: "D:\\dev\\repo\\child",
        category: "开发项目",
      },
    ])
    .mockResolvedValueOnce(false);
  await v.get("[data-refresh-choices]").trigger("click");
  await flushPromises();
  expect(v.get(".scope-group").text()).toContain("开发项目");
  await v.get(".recommend-list input").setValue(true);
  await v.get("[data-scan-selected]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith(
    "scan_suggestions",
    expect.objectContaining({ indices: [7], ids: [] }),
  );
  v.unmount();
});

it("bounds the DOM for 7000 results, keeps selections and resets pagination on filtering", async () => {
  const items = Array.from({ length: 7000 }, (_, i) => ({
    path: "D:\\dev\\p" + i,
    title: i === 6999 ? "模型" : "缓存",
    index: i,
    bytes: 7000 - i,
  }));
  const catalog = {
    recommendations: () => items,
    loadingSuggestions: () => false,
  };
  const v = mount(ScanChoices, {
    props: {
      hash: false,
      reconcile: false,
      catalog: catalog as never,
      scanId: 9,
    },
  });
  expect(v.findAll(".recommend-list label")).toHaveLength(20);
  await v.get(".recommend-list input").setValue(true);
  await v.get('.recommended [aria-label="下一页"]').trigger("click");
  expect(v.get(".recommend-list").text()).toContain("p20");
  await v.get(".recommended select").setValue("模型");
  expect(v.findAll(".recommend-list label")).toHaveLength(1);
  expect(v.get(".recommend-list").text()).toContain("p6999");
  await v.get(".recommended input[type=search]").setValue("missing");
  expect(v.text()).toContain("没有匹配");
  await v.get(".recommended select").setValue("");
  await v.get(".recommended input[type=search]").setValue("d:/DEV/P0");
  expect(
    (v.get(".recommend-list input").element as HTMLInputElement).checked,
  ).toBe(true);
  v.unmount();
});
it("pages saved folders separately and only changes selection on the current page", async () => {
  const v = mount(ScanChoices, { props: { hash: false, reconcile: false } });
  call.mockResolvedValueOnce(
    Array.from({ length: 41 }, (_, i) => ({
      label: "D:\\projects\\p" + i,
      id: Array(16).fill(i),
    })),
  );
  await v.get("[data-refresh-choices]").trigger("click");
  await flushPromises();
  expect(v.findAll(".choice")).toHaveLength(20);
  await v.get(".choice-list .inv-bar button").trigger("click");
  expect(v.text()).toContain("已选择 21");
  await v.get('.choice-list [aria-label="下一页"]').trigger("click");
  expect((v.get(".choice input").element as HTMLInputElement).checked).toBe(
    true,
  );
  await v.get(".choice-list input[type=search]").setValue("p40");
  expect(v.findAll(".choice")).toHaveLength(1);
  v.unmount();
});

it("shows net skill growth by matching the correct range in a combined scan", async () => {
  const v = mount(ScanChoices, {
    props: { hash: false, reconcile: false, size: (n: number) => n + " B" },
  });
  const path = "C:\\Users\\me\\.agents\\skills";
  useInventory().history = [
    {
      id: 42,
      ranges: ["C盘-1 · C:\\dev", "C盘-2 · " + path],
      skill_totals: [{ position: 1, count: 5, bytes: 120, net: 2, delta: 20 }],
    } as never,
  ];
  call.mockResolvedValueOnce([
    { id: Array(16).fill(1), label: path, category: "Skills 目录" },
  ]);
  await v.get("[data-refresh-choices]").trigger("click");
  await flushPromises();
  expect(v.get(".choice").text()).toContain(
    "5 个技能 · 120 B · 净增 2 个 · +20 B",
  );
  v.unmount();
});
