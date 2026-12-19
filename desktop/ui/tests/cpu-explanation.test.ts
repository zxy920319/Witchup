// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import CpuExplanation from "../src/CpuExplanation.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
it("sends only subscription and request IDs and cancels abandoned explanations", async () => {
  const v = mount(CpuExplanation, { props: { generation: 7 } });
  expect(call).not.toHaveBeenCalled();
  let finish!: (result: unknown) => void;
  call
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValueOnce(undefined);
  await v.get("button").trigger("click");
  expect(call).toHaveBeenCalledWith("explain_cpu", {
    generation: 7,
    request: expect.any(Number),
  });
  await v.get("button").trigger("click");
  expect(call).toHaveBeenCalledWith("cancel_cpu", call.mock.calls[0][1]);
  finish({ decision: "late" });
  await flushPromises();
  expect(v.text()).not.toContain("late");
  call.mockResolvedValueOnce({
    decision: "<b>check</b>",
    limits: "few samples",
    evidence: "sample",
    next: "wait",
  });
  await v.get("button").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("few samples");
  expect(v.find("b").exists()).toBe(false);
  call.mockRejectedValueOnce("credential");
  await v.get("button").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("Windows 凭据管理器");
  expect(v.text()).not.toContain("few samples");
  v.unmount();
});
