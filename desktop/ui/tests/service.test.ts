// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Status from "../src/ServiceStatus.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("binds cancellation to the observed service and scan", async () => {
  const call = vi
    .mocked(invoke)
    .mockResolvedValueOnce({
      reply: { code: "ok", state: "busy", epoch: 8, actions: ["stop"] },
      job: { id: 5, state: "running" },
      last: { started: 500, files: 23 },
    })
    .mockRejectedValueOnce("旧连接已失效");
  const v = mount(Status);
  await v.get("[data-health]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("23 个文件");
  await v.findAll("button").at(-1)!.trigger("click");
  await flushPromises();
  expect(call.mock.calls[1][1]).toEqual({
    cancel: 5,
    request: JSON.stringify({ action: "status", epoch: 8 }),
  });
  expect(v.text()).toContain("旧连接已失效");
  expect(v.text()).not.toContain("23 个文件");
});
