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
it("keeps valid workflows and reports damaged and empty documents by number", async () => {
  const v = open();
  call
    .mockResolvedValueOnce([
      {
        graph: 0,
        node: 1,
        matches: ["a/demo.gguf", "b/demo.gguf"],
        downstream: [2],
      },
      { graph: 0, node: 3, matches: [], downstream: [] },
    ])
    .mockRejectedValueOnce(new Error("secret"))
    .mockResolvedValueOnce([]);
  await v.get("textarea").setValue("{}\r\n---\r\n{\n---\n{}");
  await v.get("[data-analyze]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledTimes(3);
  expect(v.text()).toContain("第 1 份");
  expect(v.text()).toContain("同名多路径");
  expect(v.text()).toContain("未能核对第 2 份");
  expect(v.text()).toContain("第 3 份未识别到模型依赖");
  expect(v.text()).not.toContain("secret");
  await v.get("textarea").setValue(Array(9).fill("{}").join("\n---\n"));
  await v.get("[data-analyze]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledTimes(3);
  expect(v.findAll("li")).toHaveLength(0);
  v.unmount();
});
it("abandons remaining inputs when the scan changes", async () => {
  const v = open();
  let finish!: (value: unknown) => void;
  call.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  await v.get("textarea").setValue("{}\n---\n{}");
  await v.get("[data-analyze]").trigger("click");
  await v.setProps({ id: 9 });
  finish([{ graph: 0, node: 3, matches: [], downstream: [] }]);
  await flushPromises();
  expect(call).toHaveBeenCalledTimes(1);
  expect(v.find("li").exists()).toBe(false);
  v.unmount();
});
