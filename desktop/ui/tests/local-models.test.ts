// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import LocalModels from "../src/LocalModels.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("queries once per click, distinguishes idle inventory from activity, and clears on expiry or denial", async () => {
  const now = Date.now();
  const v = mount(LocalModels, { props: { generation: 5, now } });
  const call = vi.mocked(invoke);
  expect(call).not.toHaveBeenCalled();
  call
    .mockResolvedValueOnce({ names: ["demo:7b"], at_ms: now })
    .mockResolvedValueOnce({ names: [], at_ms: now })
    .mockRejectedValueOnce("denied");
  async function query() {
    await v.get("button").trigger("click");
    await flushPromises();
  }
  await query();
  expect(call).toHaveBeenCalledWith("local_residents", { generation: 5 });
  expect(v.text()).toContain("demo:7b");
  expect(v.text()).toContain("已驻留");
  expect(v.text()).toContain("推理活动未知");
  await v.setProps({ now: now + 15000 });
  expect(v.text()).not.toContain("demo:7b");
  await v.setProps({ now });
  await query();
  expect(v.text()).toContain("无驻留模型");
  await query();
  expect(v.text()).toContain("未授权");
  expect(v.text()).not.toContain("无驻留模型");
  v.unmount();
});
