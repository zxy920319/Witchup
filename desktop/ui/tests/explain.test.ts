// @vitest-environment jsdom
import { it, expect, vi, beforeEach } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import ExplainScan from "../src/ExplainScan.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const config = {
  endpoint: { protocol: "ollama", port: 11434 },
  timeout: 30,
  name: "sample",
};
const sample = {
  generation: 5,
  facts: {
    Inventory: {
      files: 3,
      bytes: 42,
      allocated: null,
      links: 0,
      errors: 1,
      offline: 0,
      excluded: 2,
    },
  },
};
beforeEach(() => {
  call.mockReset();
});
async function open() {
  const v = mount(ExplainScan, {
    props: {
      id: 3,
      started: Math.floor(Date.now() / 1000),
      status: "complete",
    },
  });
  expect(call).not.toHaveBeenCalled();
  (v.element as HTMLDetailsElement).open = true;
  await new Promise((r) => setTimeout(r, 20));
  await flushPromises();
  return v;
}
it("keeps unavailable, empty, changed settings and declined saves distinct", async () => {
  call
    .mockResolvedValueOnce(null)
    .mockRejectedValueOnce(new Error("secret"))
    .mockResolvedValueOnce({ generation: 2, names: [] })
    .mockResolvedValueOnce({ generation: 3, names: ["a", "b"] })
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce(config);
  const v = await open();
  const click = async (s: string) => {
    await v.get(s).trigger("click");
    await flushPromises();
  };
  await click("[data-models]");
  expect(v.text()).not.toContain("secret");
  expect(v.text()).toContain("无法确认");
  await click("[data-models]");
  expect(v.text()).toContain("没有可用");
  await click("[data-models]");
  await v.findAll("select")[1].setValue("1");
  await click("[data-save-provider]");
  expect(v.text()).toContain("已取消");
  expect(v.find("[data-select-facts]").exists()).toBe(false);
  await click("[data-save-provider]");
  expect(v.text()).toContain("sample");
  expect(call).toHaveBeenLastCalledWith("explain_local", {
    request: { kind: "save", index: 1, generation: 3, timeout: 60 },
  });
  v.unmount();
});
it("never sends renderer facts and drops late answers after clearing", async () => {
  let finish!: () => void;
  call
    .mockResolvedValueOnce(config)
    .mockResolvedValueOnce(sample)
    .mockReturnValueOnce(
      new Promise((resolve) => {
        finish = () => resolve({ decision: "late answer" });
      }),
    );
  const v = await open();
  await v.get("[data-select-facts]").trigger("click");
  await flushPromises();
  await v.get("textarea").setValue("解释统计");
  await v.get("[data-ask]").trigger("click");
  expect(call).toHaveBeenLastCalledWith("explain_local", {
    request: { kind: "ask", question: "解释统计", generation: 5 },
  });
  await v.get("[data-clear-answer]").trigger("click");
  finish();
  await flushPromises();
  expect(v.text()).not.toContain("late answer");
  expect(v.find("textarea").exists()).toBe(false);
  expect(call).toHaveBeenLastCalledWith("close_explanation");
  v.unmount();
});
it("renders only the last three exchanges as text", async () => {
  call
    .mockResolvedValueOnce(config)
    .mockResolvedValueOnce(sample)
    .mockResolvedValue({
      decision: "<img src=x>",
      evidence: "3 文件",
      limits: "未确认",
      next: "复核",
    });
  const v = await open();
  await v.get("[data-select-facts]").trigger("click");
  await flushPromises();
  for (let i = 1; i <= 4; i++) {
    await v.get("textarea").setValue("question" + i);
    await v.get("[data-ask]").trigger("click");
    await flushPromises();
  }
  expect(v.findAll("article")).toHaveLength(3);
  expect(v.text()).not.toContain("question1");
  expect(v.find("img").exists()).toBe(false);
  v.unmount();
});
it("invalidates old menus on failed refresh and never selects facts for a different endpoint", async () => {
  call
    .mockResolvedValueOnce(config)
    .mockResolvedValueOnce({ generation: 2, names: ["old"] })
    .mockRejectedValueOnce(new Error("not for display"));
  const v = await open();
  await v.get("[data-models]").trigger("click");
  await flushPromises();
  await v.findAll("select")[1].setValue("0");
  await v.get("[data-models]").trigger("click");
  await flushPromises();
  expect(v.find("[data-save-provider]").exists()).toBe(false);
  expect(v.text()).not.toContain("not for display");
  await v.get("select").setValue("1");
  expect(v.find("[data-select-facts]").exists()).toBe(false);
  call.mockResolvedValueOnce({ generation: 4, names: ["replacement"] });
  await v.get("[data-models]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("replacement");
  expect(v.text()).not.toContain("old");
  v.unmount();
});
it("binds the review model menu and save to review only", async () => {
  call
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce({ generation: 3, names: ["sample"] })
    .mockResolvedValueOnce(config);
  const v = mount(ExplainScan, { props: { review: true } });
  (v.element as HTMLDetailsElement).open = true;
  await new Promise((r) => setTimeout(r, 20));
  await flushPromises();
  await v.get("[data-models]").trigger("click");
  await flushPromises();
  await v.get('[aria-label="审核模型"]').setValue("0");
  await v.get("[data-save-provider]").trigger("click");
  await flushPromises();
  expect(call.mock.calls.map((x) => x[1])).toEqual([
    { request: { kind: "config", purpose: "review" } },
    {
      request: { kind: "models", purpose: "review", endpoint: config.endpoint },
    },
    {
      request: {
        kind: "save",
        purpose: "review",
        index: 0,
        generation: 3,
        timeout: 60,
      },
    },
  ]);
  expect(v.text()).toContain("当前审核模型");
  expect(v.find("[data-select-facts]").exists()).toBe(false);
  v.unmount();
});
