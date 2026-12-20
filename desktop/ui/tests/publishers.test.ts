// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Publishers from "../src/Publishers.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("does not fetch on entry or forward local queries", async () => {
  const v = mount(Publishers);
  const call = vi.mocked(invoke);
  expect(call).not.toHaveBeenCalled();
  const feed = { publisher: "Qwen", entries: [{ id: "Qwen/demo" }], at: 3 };
  call
    .mockResolvedValueOnce([feed])
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce([{ ...feed, unavailable: true }]);
  const click = async (sel: string) => {
    await v.get(sel).trigger("click");
    await flushPromises();
  };
  await click("[data-cache]");
  expect(call).toHaveBeenLastCalledWith("model_publishers", { online: false });
  await v.get("input").setValue("private");
  expect(v.findAll("li")).toHaveLength(0);
  await click("[data-refresh-publishers]");
  expect(call).toHaveBeenLastCalledWith("model_publishers", { online: true });
  expect(v.text()).toContain("已取消");
  await v.get("input").setValue("");
  await click("[data-refresh-publishers]");
  expect(v.text()).toContain("保留上次");
  expect(v.text()).toContain("Qwen/demo");
  v.unmount();
  const reopened = mount(Publishers);
  call.mockResolvedValueOnce([{ ...feed, unavailable: true }]);
  await reopened.get("[data-cache]").trigger("click");
  await flushPromises();
  expect(reopened.text()).toContain("上次更新未成功");
  expect(reopened.text()).toContain("Qwen/demo");
  reopened.unmount();
});
