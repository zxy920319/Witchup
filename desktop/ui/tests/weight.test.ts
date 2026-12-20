// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { it, expect, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import WeightActions from "../src/WeightActions.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("never submits paths or a token-bearing URL and clears input on action change", async () => {
  const v = mount(WeightActions, {
    props: {
      id: 3,
      files: [
        { entry: 1, path: "sample.gguf", category: "model" },
        { entry: 2, path: "repo/weight.gguf", category: "model" },
      ],
    },
  });
  const call = vi.mocked(invoke);
  expect(v.findAll("option")).toHaveLength(2);
  await v.get("select").setValue("1");
  await v
    .get("input")
    .setValue("https://huggingface.co/a/b/resolve/main/sample.gguf?token=fake");
  await v.get("button").trigger("click");
  expect(call).not.toHaveBeenCalled();
  expect(v.get("input").element.value).toBe("");
  await v.findAll("select")[1].setValue("hold");
  await v.get("textarea").setValue("fixture");
  call.mockResolvedValueOnce(true);
  await v.get("button").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("weight_action", {
    id: 3,
    entry: 1,
    action: { kind: "hold", workflow: "fixture" },
  });
  expect(v.find("button").exists()).toBe(false);
  v.unmount();
});
