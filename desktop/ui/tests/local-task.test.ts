// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import LocalTask from "../src/LocalTask.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("requests native registration review without passing a target", async () => {
  const v = mount(LocalTask);
  const call = vi
    .mocked(invoke)
    .mockResolvedValueOnce({ id: 0, message: "保留分支", ended: true });
  await v.get("[data-stale]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("local_task", {
    request: { kind: "review_stale" },
  });
  expect(v.text()).toContain("保留分支");
  v.unmount();
});
it("ends one-shot approval and ignores late replies after stop", async () => {
  const call = vi.mocked(invoke).mockResolvedValue(undefined);
  const v = mount(LocalTask);
  call.mockResolvedValueOnce({ id: 1, message: "tree", ended: false });
  await v.get("[data-begin]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("local_task", {
    request: { kind: "begin", task: false },
  });
  await v.get("input").setValue("src/test.ts");
  await v.get("textarea").setValue("foo");
  call.mockResolvedValueOnce({ id: 1, message: "saved", ended: true });
  await v.get("[data-apply]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("单次授权已结束");
  expect(v.find("textarea").exists()).toBe(false);
  let finish!: (r: unknown) => void;
  call.mockImplementationOnce(() => new Promise((r) => (finish = r)));
  await v.get("select").setValue("true");
  await v.get("[data-begin]").trigger("click");
  expect(call).toHaveBeenLastCalledWith("local_task", {
    request: { kind: "begin", task: true },
  });
  await v.get("[data-end]").trigger("click");
  finish({ id: 2, message: "late", ended: false });
  await flushPromises();
  expect(v.text()).not.toContain("late");
  expect(v.find("[data-apply]").exists()).toBe(false);
  v.unmount();
});
