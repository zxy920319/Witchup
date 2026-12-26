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

it("shows pressure per tool, persists the idle window and drops the stale selection", async () => {
  const call = vi.mocked(invoke);
  const rows = [{ token: "old", path: "C:/cache", kind: "Go", files: 1, estimate: 42, detail: "keep" }];
  const budgets = [{ tool:"Go", cap:256, hours:24, used:300000000, estimate:42, alert:true }];
  call.mockResolvedValueOnce({rows,skipped:[],budgets}).mockResolvedValueOnce(null)
    .mockResolvedValueOnce({rows:[],skipped:[{path:"pending",reason:"待安装"}],budgets:[{...budgets[0],hours:72,estimate:0}]});
  const w = mount(AppDataReview,{props:{disabled:false,format:String}});
  await w.get("button").trigger("click");
  await flushPromises();
  expect(w.text()).toContain("1 项超出预算");
  await w.get('[aria-label="C:/cache"]').setValue(true);
  await w.get(".budget-row button").trigger("click");
  await w.get("select").setValue("72");
  await w.get("form").trigger("submit");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("worktree_manager",{action:"appdata_budget",values:["Go",JSON.stringify({cap:256,hours:72})]});
  expect(w.text()).toContain("闲置 72 小时");
  expect(w.text()).toContain("待安装");
  expect(w.find(".primary").exists()).toBe(false);
});
