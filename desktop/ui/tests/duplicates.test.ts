// @vitest-environment jsdom
import { expect, it, vi, beforeEach } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import DuplicateCheck from "../src/DuplicateCheck.vue";
const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
beforeEach(() => {
  invoke.mockReset();
});
const open = () =>
  mount(DuplicateCheck, {
    props: { id: 3, folder: "A", models: true, partial: true, size: String },
  });
const page = {
  stats: {
    eligible: 55,
    checked: 54,
    matched: 51,
    skipped: 1,
    groups: 1,
    read_bytes: 54,
  },
  rows: [{ entry: 8, group: 1, bytes: 1, copies: 51, path: "copy.gguf" }],
};
it("scopes checks to the current folder and models, paginates and locates by entry", async () => {
  const w = open();
  expect(invoke).not.toHaveBeenCalled();
  invoke
    .mockResolvedValueOnce(page)
    .mockResolvedValueOnce(page)
    .mockRejectedValueOnce("changed");
  await w.get('[aria-label="文件大小"]').setValue("16");
  await w.get("[data-start-check]").trigger("click");
  await flushPromises();
  const token = invoke.mock.calls[0][1].token;
  expect(invoke).toHaveBeenCalledWith("check_duplicates", {
    token,
    filter: { id: 3, models: true, folder: "A", minimum: 16 },
  });
  expect(w.text()).toContain("原盘点范围不完整");
  expect(w.text()).toContain("跳过 1");
  await w.get('[aria-label="下一页"]').trigger("click");
  await flushPromises();
  await w.get(".member button").trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenCalledWith("duplicate_result", {
    token,
    offset: 50,
    entry: 8,
  });
  expect(w.text()).toContain("无法定位");
  await w.get('[aria-label="查重范围"]').setValue("");
  expect(w.find(".member").exists()).toBe(false);
  expect(invoke).toHaveBeenLastCalledWith("duplicate_progress", {
    token,
    cancel: true,
  });
  w.unmount();
});
it("supports refusal, busy retry, stop and empty results", async () => {
  const w = open();
  const run = async () => {
    await w.get("[data-start-check]").trigger("click");
    await flushPromises();
  };
  let resolve!: (value: null) => void;
  invoke
    .mockResolvedValueOnce(null)
    .mockRejectedValueOnce("busy")
    .mockImplementationOnce(() => new Promise((r) => (resolve = r)));
  await run();
  expect(w.text()).toContain("已取消");
  await run();
  expect(w.text()).toContain("其他任务");
  await run();
  await w.get("button.outline").trigger("click");
  expect(invoke.mock.calls.at(-1)?.[1].cancel).toBe(true);
  resolve(null);
  await flushPromises();
  expect(w.text()).toContain("已取消");
  invoke.mockResolvedValueOnce({
    stats: { ...page.stats, matched: 0, checked: 0, skipped: 0, groups: 0 },
    rows: [],
  });
  await run();
  expect(w.text()).toContain("没有大小相同");
  w.unmount();
});
