// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import FileReview from "../src/FileReview.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("requires a choice and never submits a renderer path", async () => {
  const file = {
    entry: 7,
    path: "sample.tmp",
    category: "file",
    duplicate: false,
    advice: "temporary",
  };
  const v = mount(FileReview, { props: { id: 3, file } });
  expect(v.get("[data-prefer]").element.hasAttribute("disabled")).toBe(true);
  expect(v.findAll("option")).toHaveLength(6);
  const call = vi.mocked(invoke);
  call.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  await v.get("select").setValue("later30");
  await v.get("[data-prefer]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("file_preference", {
    id: 3,
    entry: 7,
    choice: "later30",
  });
  expect(v.text()).toContain("已取消");
  await v.get("[data-prefer]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("已保存");
  await v.setProps({ file: { ...file, advice: "protect" } });
  expect(v.find("[data-prefer]").exists()).toBe(false);
  v.unmount();
});
