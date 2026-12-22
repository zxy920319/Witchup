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
    .mockResolvedValueOnce({ status: "cancelled", report: null })
    .mockResolvedValueOnce(report)
    .mockResolvedValueOnce({
      status: "pruned",
      before: [["Build Cache", "2", "500MB", "0"]],
      report: [9, { rows: [], totals: [["Build Cache", "1", "120MB", "0"]] }],
    });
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
  expect(v.text()).toContain("500MB → 120MB");
  call.mockResolvedValueOnce({ status: "cancelled", report: null });
  await click("[data-prune]");
  expect(call).toHaveBeenLastCalledWith(
    "docker_action",
    expect.objectContaining({ generation: 9 }),
  );
  v.unmount();
});

it("follows a neighboring resource after removal, then disables stale actions", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const v = mount(Docker);
  try {
    const rows = Array.from({ length: 32 }, (_, i) => ({
      id: String(i),
      kind: "image",
      name: "img-" + i,
      eligible: true,
    }));
    const after = rows.filter((r) => r.id !== "30");
    vi.mocked(invoke)
      .mockReset()
      .mockResolvedValueOnce([4, { rows, totals: [] }])
      .mockResolvedValueOnce({
        status: "removed",
        before: [["Images", "32", "3GB", "0"]],
        report: [5, { rows: after, totals: [["Images", "31", "2GB", "0"]] }],
      });
    for (const selector of [
      "[data-docker]",
      "footer button:last-child",
      "[data-remove]",
    ]) {
      await v.get(selector).trigger("click");
      await flushPromises();
    }
    expect(v.get('[role="status"]').text()).toContain("img-30");
    expect(v.text()).toContain("3GB → 2GB");
    expect(v.get("[data-remove]").element.hasAttribute("disabled")).toBe(false);
    expect(v.text()).toContain("img-31");
    expect(v.text()).not.toContain("img-29");
    await vi.advanceTimersByTimeAsync(120001);
    expect(v.get("[data-remove]").element.hasAttribute("disabled")).toBe(true);
  } finally {
    v.unmount();
    vi.useRealTimers();
  }
});
