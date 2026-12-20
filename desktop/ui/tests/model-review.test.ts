// @vitest-environment jsdom
import { expect, vi, it, beforeEach } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import ModelReview from "../src/ModelReview.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
beforeEach(() => call.mockReset());
function open() {
  return mount(ModelReview, {
    props: {
      id: 5,
      files: [
        { entry: 8, category: "model", path: "a/demo.pt" },
        { entry: 9, category: "model", path: "b/demo.pt" },
        { entry: 10, category: "model_partial", path: "part" },
      ],
    },
  });
}
it("keeps ambiguous matches and missing nodes, clears stale output on malformed input", async () => {
  const v = open();
  expect(call).not.toHaveBeenCalled();
  call
    .mockResolvedValueOnce([
      {
        graph: 0,
        node: 1,
        matches: ["a/demo.pt", "b/demo.pt"],
        downstream: [2],
      },
      { graph: 0, node: 3, matches: [], downstream: [] },
    ])
    .mockRejectedValueOnce(new Error("secret"));
  const analyze = async (input: string) => {
    await v.get("textarea").setValue(input);
    await v.get("[data-analyze]").trigger("click");
    await flushPromises();
  };
  await analyze("fixture");
  expect(v.text()).toContain("同名多路径");
  expect(v.text()).toContain("缺少模型");
  expect(v.text()).toContain("下游 2");
  expect(v.get("textarea").element.value).toBe("");
  await analyze("{");
  expect(v.text()).not.toContain("secret");
  expect(v.find("li").exists()).toBe(false);
  v.unmount();
});
it("keys measurements by snapshot and entry, never by display name", async () => {
  const v = open();
  call
    .mockResolvedValueOnce({ note: "4 GiB", candidate: null })
    .mockResolvedValueOnce(false)
    .mockResolvedValueOnce({ note: "6 GiB", candidate: null });
  await v.get("select").setValue("read");
  expect(v.findAll("[data-model] option")).toHaveLength(3);
  await v.get("[data-model]").setValue("8");
  await flushPromises();
  expect(v.get("textarea").element.value).toBe("4 GiB");
  await v.get("[data-note]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("model_review", {
    id: 5,
    request: { kind: "note", entry: 8, input: "4 GiB" },
  });
  expect(v.text()).toContain("已取消");
  await v.get("[data-model]").setValue("9");
  await flushPromises();
  expect(v.get("textarea").element.value).toBe("6 GiB");
  v.unmount();
});
