// @vitest-environment jsdom
import { expect, vi, it } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Resident from "../src/Resident.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("queries on demand, handles outages and submits just the selected slot once", async () => {
  const v = mount(Resident, { props: { size: String } });
  const call = vi.mocked(invoke);
  expect(call).not.toHaveBeenCalled();
  call
    .mockRejectedValueOnce(new Error("private"))
    .mockResolvedValueOnce([
      7,
      ["a", "b"].map((name) => ({
        name,
        digest: "abc",
        size: 4,
        size_vram: 2,
      })),
    ])
    .mockResolvedValueOnce("changed");
  const read = async () => {
    await v.get("[data-resident]").trigger("click");
    await flushPromises();
  };
  await read();
  expect(v.text()).toContain("未响应");
  expect(v.text()).not.toContain("private");
  await read();
  await v.findAll("[data-unload]")[1].trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("unload_model", {
    generation: 7,
    index: 1,
  });
  expect(v.text()).toContain("模型已变化");
  call
    .mockResolvedValueOnce([
      8,
      [{ name: "test", digest: "test", size: 1, size_vram: 1 }],
    ])
    .mockResolvedValueOnce("busy");
  await read();
  await v.get("[data-unload]").trigger("click");
  await flushPromises();
  expect(v.get('[role="alert"]').text()).toContain("无法卸载");
  expect(v.find("table").exists()).toBe(false);
  v.unmount();
});
