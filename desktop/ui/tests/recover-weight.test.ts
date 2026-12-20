// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Cleanup from "../src/Cleanup.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("requires a manual selection and sends no renderer file or URL", async () => {
  setActivePinia(createPinia());
  const call = vi.mocked(invoke);
  const data = {
    rules: [],
    holds: [],
    recoverable: [{ relative: "sample.gguf", bytes: 40, id: 3 }],
  };
  call.mockImplementation(async (op) =>
    op === "cleanup_records" ? data : null,
  );
  const v = mount(Cleanup);
  await flushPromises();
  expect(call.mock.calls.some(([op]) => op === "cleanup_pick")).toBe(false);
  await v.get("[data-recover-weight]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("cleanup_pick", {
    id: 3,
    action: "recover_weight",
  });
  expect(v.text()).toContain("已取消下载");
  expect(v.text()).toContain("sample.gguf");
  v.unmount();
});
