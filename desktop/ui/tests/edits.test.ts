// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Editor from "../src/LocalEdits.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("retains CRLF, editing the preview invalidates approval, never writes automatically", async () => {
  const call = vi
    .mocked(invoke)
    .mockResolvedValueOnce({
      draft: { key: [1], items: [["a.md", "old\r\n"]] },
      history: [],
    })
    .mockResolvedValueOnce({
      note: {
        key: [1],
        items: [{ name: "a.md", before: "a", after: "b" }],
        stage: "preview",
      },
      history: [],
    });
  const v = mount(Editor);
  expect(call).not.toHaveBeenCalled();
  await v.get("[data-inspect]").trigger("click");
  await flushPromises();
  await v.get("textarea").setValue("next\n");
  await v.get("[data-diff]").trigger("click");
  await flushPromises();
  expect(call.mock.calls[1][1]).toEqual({
    action: { kind: "preview", key: [1], changes: ["next\r\n"] },
  });
  expect(v.find("[data-apply]").exists()).toBe(true);
  expect(v.get(".removed").text()).toContain("− 1");
  expect(v.get(".added").text()).toContain("+ 1");
  await v.get("textarea").setValue("later");
  expect(v.find("[data-apply]").exists()).toBe(false);
  expect(call).toHaveBeenCalledTimes(2);
  call.mockResolvedValueOnce(undefined);
  v.unmount();
});
it("requests a single original without invoking rollback and expires the visible copy", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const call = vi.mocked(invoke).mockReset().mockResolvedValue(undefined);
  call
    .mockResolvedValueOnce({
      history: [
        {
          key: [1],
          stage: "applying",
          items: [{ name: "first.md", before: "a", after: "b" }],
        },
      ],
    })
    .mockResolvedValueOnce({
      history: [],
      original: ["first.md", "original sample"],
    });
  const v = mount(Editor);
  await v.get("[data-journals]").trigger("click");
  await flushPromises();
  expect(v.text()).not.toContain("original sample");
  await v.get("[data-original]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("local_edits", {
    action: { kind: "original", key: [1], index: 0 },
  });
  expect(v.text()).toContain("original sample");
  await vi.advanceTimersByTimeAsync(120000);
  expect(v.text()).not.toContain("original sample");
  expect(call).toHaveBeenLastCalledWith("close_editor");
  v.unmount();
  vi.useRealTimers();
});
