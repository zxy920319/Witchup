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
  await v.get("textarea").setValue("later");
  expect(v.find("[data-apply]").exists()).toBe(false);
  expect(call).toHaveBeenCalledTimes(2);
  call.mockResolvedValueOnce(undefined);
  v.unmount();
});
