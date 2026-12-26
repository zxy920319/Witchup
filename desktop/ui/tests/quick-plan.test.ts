// @vitest-environment jsdom
import { setLanguage } from "../src/i18n";
import { it, expect, vi, beforeEach } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Quick from "../src/QuickPlan.vue";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), Channel: class {} }));
const mock = vi.mocked(invoke);
const props = { recent: false, days: 3, disabled: false };
const report = {
  files: {
    number: 77,
    rows: [
      {
        relative: "one.log",
        entry: 3,
        bytes: 1024,
        idle_seconds: 320000,
        created_seconds: 1,
        kind: "review",
      },
      {
        relative: "two.tmp",
        entry: 4,
        idle_seconds: 5,
        created_seconds: 864000,
        kind: "low",
        bytes: 12,
      },
    ],
  },
  partial: false,
  caches: [
    ["pip", { files: 8, bytes: 512, tool_found: true }, true],
    ["uv", { files: 8, bytes: 512, tool_found: true }, false],
  ],
};
const image = {
  kind: "image",
  eligible: true,
  name: "ok",
  size: "2 GB",
  id: "sha256:example",
};
const docker = [
  33,
  {
    totals: [["Build Cache", "246", "14GB"]],
    rows: [
      { ...image, kind: "container", protected: true, name: "never" },
      { ...image, name: "locked", protected: true, id: "p" },
      image,
      { ...image, kind: "volume", name: "vault" },
      { ...image, eligible: false, name: "used", id: "f" },
    ],
  },
];
beforeEach(() => {
  mock.mockReset();
  mock.mockImplementation(
    async (n) =>
      ({
        quick_inventory: report,
        read_docker: docker,
        cleanup_hold: { items: [], skipped: 0, free_delta: null },
        quick_docker: ["pruned", "removed"],
        cache_apply: { code: 0, before: 500, after: 0 },
      })[n as string],
  );
});
async function ready() {
  const v = mount(Quick, { props });
  for (const id of ["build", "tools", "images"])
    await v.get('[data-want="' + id + '"]').setValue(true);
  await v.get("[data-quick-preview]").trigger("click");
  await flushPromises();
  return v;
}
it("previews only, excluding protected images, volumes, containers, and in-use resources", async () => {
  const v = await ready();
  expect(mock.mock.calls.map((c) => c[0])).toEqual([
    "quick_inventory",
    "read_docker",
  ]);
  expect(v.text()).toContain("one.log");
  for (const x of ["two.tmp", "never", "locked", "vault", "used"])
    expect(v.text()).not.toContain(x);
  expect(v.text()).toContain("已选 1 项");
  for (const key of ["build:3", "tpip", "i:sha256:example"])
    await v.get('[data-item="' + key + '"]').setValue(true);
  expect(v.text()).toContain("已选 4 项");
  await v.get("[data-quick-run]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("cleanup_hold", {
    number: 77,
    entries: [3],
  });
  expect(mock).toHaveBeenCalledWith("quick_docker", {
    generation: 33,
    images: [2],
    days: 3,
  });
  expect(mock).toHaveBeenCalledWith("cache_apply", { kind: "pip" });
  expect(mock).not.toHaveBeenCalledWith("cache_apply", { kind: "uv" });
  v.unmount();
});
it("cancellation stops subsequent commands and mode changes invalidate the preview", async () => {
  const v = await ready();
  mock.mockResolvedValueOnce(null);
  await v.get("[data-quick-run]").trigger("click");
  await flushPromises();
  expect(
    mock.mock.calls.some((c) => ["cache_apply", "quick_docker"].includes(c[0])),
  ).toBe(false);
  expect(v.text()).toContain("已停止");
  v.unmount();
  const w = await ready();
  await w.setProps({ recent: true });
  await flushPromises();
  expect(w.find('[data-item="build:3"]').exists()).toBe(false);
  expect(w.get("[data-want=build]").attributes("disabled")).toBeDefined();
  w.unmount();
});
it("does not preselect empty temp files", async () => {
  mock.mockResolvedValueOnce({
    ...report,
    files: { number: 91, rows: [{ ...report.files.rows[0], bytes: 0 }] },
  });
  const v = mount(Quick, { props });
  await v.get("[data-quick-preview]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("均为空文件");
  expect(v.get("[data-quick-run]").attributes("disabled")).toBeDefined();
  v.unmount();
});
it("deselects an entire category without losing other checks", async () => {
  const v = await ready();
  await v.get(".part input").setValue(false);
  expect(v.text()).toContain("已选 0 项");
  await v.get('[data-item="tpip"]').setValue(true);
  expect(v.text()).toContain("已选 1 项");
  await v.get("[data-quick-run]").trigger("click");
  await flushPromises();
  expect(mock.mock.calls.some((c) => c[0] === "cleanup_hold")).toBe(false);
  v.unmount();
});

it("remembers exclusions across a fresh preview and never carries an unrestricted operation into a new period", async () => {
  const v = await ready();
  const pip = () => v.get('[data-item="tpip"]');
  await pip().setValue(true);
  await pip().setValue(false);
  await v.get('[data-item^="f:"]').setValue(false);
  await v.get("[data-quick-preview]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("已选 0 项");
  await pip().setValue(true);
  await v.setProps({ days: 7 });
  expect((pip().element as HTMLInputElement).checked).toBe(false);
  v.unmount();
});
it("runs selected outputs and trees with snapshot indices only, stops on cancellation", async () => {
  const v = mount(Quick, { props });
  for (const id of ["files", "artifacts", "ai", "trees"])
    await v.get('[data-want="' + id + '"]').setValue(id !== "files");
  mock.mockResolvedValueOnce({
    revision: 2,
    trees: [{ path: "linked", branch: "feature", locked: false }],
    outputs: ["ai", "artifacts"].map((kind) => ({
      kind,
      path: kind,
      bytes: 23,
      idle_seconds: 400000,
    })),
  });
  await v.get("[data-quick-preview]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("已选 0 项");
  for (const key of ["o:ai", "o:artifacts", "w:linked"])
    await v.get('[data-item="' + key + '"]').setValue(true);
  expect(v.get("[data-quick-run]").attributes("disabled")).toBeUndefined();
  await v.get(".ticket").setValue("WI-040");
  mock
    .mockResolvedValueOnce({ items: [], skipped: 0, free_delta: null })
    .mockResolvedValueOnce(null);
  await v.get("[data-quick-run]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("quick_outputs", {
    revision: 2,
    indices: [1, 0],
  });
  expect(mock).toHaveBeenCalledWith("quick_tree", {
    revision: 2,
    index: 0,
    ticket: "WI-040",
  });
  expect(v.text()).toContain("已停止");
  v.unmount();
});

it("shares one preview across Git and Docker and batches manual holds", async () => {
  const v = mount(Quick, { props });
  for (const id of ["files", "trees", "images"])
    await v.get('[data-want="' + id + '"]').setValue(id !== "files");
  mock.mockResolvedValueOnce({
    revision: 7,
    trees: ["a", "b"].map((path) => ({
      path,
      branch: "feature",
      locked: false,
      bytes: 1073741824,
    })),
    outputs: [],
    docker,
  });
  await v.get("[data-quick-preview]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledTimes(1);
  expect(v.text()).toContain("2.00 GiB");
  for (const path of ["a", "b"])
    await v.get('[data-item="w:' + path + '"]').setValue(true);
  mock.mockResolvedValueOnce({
    items: [true, true],
    skipped: 0,
    free_delta: null,
  });
  await v.get("[data-quick-run]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("quick_local_trees", {
    revision: 7,
    indices: [0, 1],
    allowUnmerged: false,
  });
  v.unmount();
});

it("requires explicit selection and combines target and checkout removal", async () => {
  const v = mount(Quick, { props });
  for (const id of ["files", "artifacts", "trees"])
    await v.get('[data-want="' + id + '"]').setValue(id !== "files");
  mock.mockResolvedValueOnce({
    revision: 8,
    outputs: [],
    trees: [{ path: "a", bytes: 100, locked: false, branch: "work" }],
    targets: [
      { path: "target/debug", bytes: 85 * 1073741824, selectable: true },
      { path: "target/cargo", bytes: 0, selectable: false },
    ],
  });
  await v.get("[data-quick-preview]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("85.00 GiB");
  expect(v.get("[data-target='1']").attributes("disabled")).toBeDefined();
  expect(v.get("[data-quick-run]").attributes("disabled")).toBeDefined();
  await v.get("[data-item='w:a']").setValue(true);
  await v.get("[data-target='0']").setValue(true);
  await v.get("[data-erase-trees]").setValue(true);
  mock.mockResolvedValueOnce(null);
  await v.get("[data-quick-run]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenLastCalledWith("quick_local_trees", {
    revision: 8,
    indices: [0],
    targets: [0],
    permanent: true,
    allowUnmerged: false,
  });
  expect(v.text()).toContain("已取消目录操作");
  v.unmount();
});

it("streams temp batches without losing selections or mixing skipped files with candidates", async () => {
  const v = mount(Quick, { props });
  const rows = Array.from({ length: 51 }, (_, i) => ({
    ...report.files.rows[0],
    entry: i + 1,
    relative: i + ".tmp",
    bytes: 300 * 1024 * 1024,
  }));
  let send!: (value: unknown) => void;
  mock
    .mockResolvedValueOnce({
      files: { number: 88, rows },
      caches: [],
      page: { visited: 512, more: true, skipped: [["held.tmp", "busy", 7]] },
    })
    .mockImplementationOnce(() => new Promise((resolve) => (send = resolve)));
  await v.get("[data-quick-preview]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("正在检查");
  expect(v.text()).toContain("held.tmp");
  expect(v.text()).toContain("正被占用");
  expect(v.findAll("[data-item]")).toHaveLength(50);
  expect(v.find("[data-quick-run]").exists()).toBe(false);
  await v.get('[data-item="f:0.tmp"]').setValue(false);
  await v.get("[data-next-files]").trigger("click");
  await v.get('[data-item="f:50.tmp"]').setValue(true);
  send({
    files: {
      number: 88,
      rows: [{ ...rows[0], entry: 52, relative: "last.tmp" }],
    },
    page: {
      more: false,
      visited: 540,
      skipped: [["denied.log", "denied", null]],
    },
  });
  await flushPromises();
  expect(v.text()).toContain("无访问权限");
  expect(v.text()).toContain("last.tmp");
  expect(v.text()).toContain("大文件");
  expect(
    (v.get('[data-item="f:50.tmp"]').element as HTMLInputElement).checked,
  ).toBe(true);
  expect(v.text()).toContain("已选 1 项");
  v.unmount();
});
it("discards a cancelled cursor and ignores a late page", async () => {
  const v = mount(Quick, { props });
  let send!: (value: unknown) => void;
  mock
    .mockResolvedValueOnce({
      ...report,
      page: { more: true, visited: 512, skipped: [] },
    })
    .mockImplementationOnce(() => new Promise((resolve) => (send = resolve)));
  await v.get("[data-quick-preview]").trigger("click");
  await flushPromises();
  await v
    .findAll("button")
    .find((b) => b.text() === "取消检查")!
    .trigger("click");
  send({ ...report, page: { more: false, visited: 700, skipped: [] } });
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("cleanup_discard", { number: 77 });
  expect(v.find("[data-quick-run]").exists()).toBe(false);
  expect(v.text()).toContain("已取消预览");
  v.unmount();
});

it("selects 355 matching files across eight pages and confirms once", async () => {
  const v = mount(Quick, { props });
  const rows = Array.from({ length: 355 }, (_, i) => ({
    ...report.files.rows[0],
    entry: i + 1,
    relative: i + ".tmp",
    bytes: i,
    kind: "low",
  }));
  mock.mockResolvedValueOnce({
    files: { number: 88, rows: [...rows, report.files.rows[1]] },
    caches: [],
  });
  await v.get("[data-quick-preview]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("全选 355 项（跨页）");
  await v.get("[data-all-files]").trigger("click");
  expect(v.text()).toContain("已选 355 项");
  for (let i = 0; i < 7; i++) await v.get("[data-next-files]").trigger("click");
  await v.get('[data-item="f:354.tmp"]').setValue(false);
  expect(v.text()).toContain("已选 354 项");
  await v.get("[data-all-files]").trigger("click");
  expect(v.text()).toContain("已选 355 项");
  await v.get("[data-quick-run]").trigger("click");
  await flushPromises();
  expect(mock.mock.calls.filter(([name]) => name === "cleanup_hold")).toEqual([
    [
      "cleanup_hold",
      {
        number: 88,
        progress: expect.anything(),
        entries: rows.map((r) => r.entry),
      },
    ],
  ]);
  v.unmount();
});

it("counts confirmed files separately from skips, failures and free space", async () => {
  const v = mount(Quick, { props });
  const rows = [1, 2, 3].map((entry) => ({
    ...report.files.rows[0],
    entry,
    relative: entry + ".tmp",
    kind: "low",
  }));
  mock.mockResolvedValueOnce({ files: { number: 91, rows }, caches: [] });
  await v.get("[data-quick-preview]").trigger("click");
  await flushPromises();
  const permanent = v
    .findAll("label")
    .find((l) => l.text().includes("永久清除所选低风险临时文件"))!;
  await permanent.get("input").setValue(true);
  mock.mockResolvedValueOnce({ items: [2, 3], skipped: 1, free_delta: -1024 });
  await v.get("[data-quick-run]").trigger("click");
  await flushPromises();
  const text = v.get(".cleanup-result").text();
  expect(text).toContain("已删除 1 个文件");
  expect(text).toContain("跳过 1 · 失败或未确认 1");
  expect(text).toContain("可用空间减少 1 KiB");
  const summary = v.get(".actions .plan-result");
  expect(summary.attributes("data-tone")).toBe("warning");
  expect(summary.text()).toContain("跳过 1 项，失败或未确认 1 项");
  await summary.get("button").trigger("click");
  expect(v.get(".result-log").attributes("open")).toBeDefined();
  v.unmount();
});

it("keeps a failed preview beside the retry action without applying anything", async () => {
  const v = mount(Quick, { props });
  mock.mockRejectedValueOnce("读取失败");
  await v.get("[data-quick-preview]").trigger("click");
  await flushPromises();
  expect(v.get(".actions [role=alert]").text()).toBeTruthy();
  expect(v.get("[data-quick-preview]").text()).toContain("重新预览");
  await v.get("[data-quick-preview]").trigger("click");
  await flushPromises();
  expect(mock.mock.calls.map(([op]) => op)).toEqual(["quick_inventory", "quick_inventory"]);
  expect(v.find(".actions [role=alert]").exists()).toBe(false);
  v.unmount();
});

it("renders an English preview without executing cleanup", async () => {
  setLanguage("en-US");
  try {
    const v = await ready();
    expect(v.text()).toContain("one.log");
    expect(v.text()).toContain("Items selected: 1");
    expect(mock.mock.calls.map(([name]) => name)).toEqual(["quick_inventory", "read_docker"]);
    v.unmount();
  } finally { setLanguage("zh-CN"); }
});
