// @vitest-environment jsdom
import { expect, vi, it } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Docker from "../src/Docker.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("requires a fresh read per action and keeps cleanup separate from removal", async () => {
  const v = mount(Docker);
  const call = vi.mocked(invoke);
  expect(call).not.toHaveBeenCalled();
  const report = [
    8,
    {
      totals: [["Images", "31", "2GB", "0"]],
      rows: Array.from({ length: 31 }, (_, i) => ({
        id: String(i),
        kind: "image",
        name: "sample",
        eligible: i > 0,
      })),
    },
  ];
  call
    .mockRejectedValueOnce(new Error("secret"))
    .mockResolvedValueOnce(report)
    .mockResolvedValueOnce("cancelled")
    .mockResolvedValueOnce(report)
    .mockResolvedValueOnce("pruned");
  const click = async (selector: string) => {
    await v.get(selector).trigger("click");
    await flushPromises();
  };
  await click("[data-docker]");
  expect(v.text()).toContain("不可用");
  expect(v.text()).not.toContain("secret");
  await click("[data-docker]");
  expect(v.get("[data-remove]").element.hasAttribute("disabled")).toBe(true);
  await click("footer button:last-child");
  await click("[data-remove]");
  expect(call).toHaveBeenLastCalledWith("docker_action", {
    generation: 8,
    action: { kind: "remove", index: 30 },
  });
  expect(v.text()).toContain("已取消");
  expect(v.find("table").exists()).toBe(false);
  await click("[data-docker]");
  await click("[data-prune]");
  expect(call).toHaveBeenLastCalledWith("docker_action", {
    generation: 8,
    action: { kind: "prune_cache" },
  });
  expect(v.text()).toContain("卷清单未变");
  v.unmount();
});
