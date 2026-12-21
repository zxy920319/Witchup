// @vitest-environment jsdom
import { it, expect, vi, beforeEach } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Quick from "../src/QuickPlan.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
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
        cleanup_hold: [],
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
  expect(w.find("[data-quick-run]").exists()).toBe(false);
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
  expect(v.text()).toContain("已选 3 项");
  await v.get("[data-quick-run]").trigger("click");
  await flushPromises();
  expect(mock.mock.calls.some((c) => c[0] === "cleanup_hold")).toBe(false);
  v.unmount();
});
