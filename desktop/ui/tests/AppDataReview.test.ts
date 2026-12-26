// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import AppDataReview from "../src/AppDataReview.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

it("sends only checked AppData tokens and keeps selection on cancellation", async () => {
  const call = vi.mocked(invoke);
  const rows = ["a","b"].map(token => ({
    token, compact: token === "b", path: "C:/" + token, kind: "test",
    estimate: 42, detail: "keep", files: 1,
  }));
  call.mockResolvedValueOnce({rows,skipped:[]}).mockResolvedValueOnce(null)
    .mockResolvedValueOnce({done:[{bytes:42}],failed:[]})
    .mockResolvedValueOnce({rows:[],skipped:[]});
  const w = mount(AppDataReview,{props:{disabled:false,format:String}});
  await w.get("button").trigger("click");
  await flushPromises();
  expect(w.get(".primary").attributes("disabled")).toBeDefined();
  await w.get('[aria-label="C:/b"]').setValue(true);
  await w.get(".primary").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("worktree_manager",{action:"appdata_clean",values:["b"]});
  await w.get(".primary").trigger("click");
  await flushPromises();
  expect(w.text()).toContain("完成 1 项");
  expect(w.emitted("refreshed")).toHaveLength(1);
  await w.get("button").trigger("click");
  await flushPromises();
  expect(w.text()).toContain("没有符合规则");
});
