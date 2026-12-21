// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Status from "../src/ServiceStatus.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("reads only on demand without changing the protocol session", async () => {
  const call = vi
    .mocked(invoke)
    .mockResolvedValueOnce({
      reply: { code: "ok", state: "busy", epoch: 8, actions: ["stop"] },
      job: { id: 5, state: "running" },
      last: { started: 500, files: 23 },
    })
    .mockRejectedValueOnce("读取中断");
  const v = mount(Status);
  expect(call).not.toHaveBeenCalled();
  await v.get("[data-health]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("23 个文件");
  await v.findAll("button").at(-1)!.trigger("click");
  await flushPromises();
  expect(call.mock.calls[1][1]).toEqual({
    cancel: null,
    request: "snapshot",
  });
  expect(v.text()).toContain("读取中断");
  expect(v.text()).not.toContain("23 个文件");
});
