// @vitest-environment jsdom
import { it, vi, expect } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Cache from "../src/CacheInventory.vue";
import { cacheResult } from "../src/cacheFeedback";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("reports redirects, nonzero exits and measured changes separately", async () => {
  const v = mount(Cache, { props: { rows: [], size: String } });
  vi.mocked(invoke)
    .mockRejectedValueOnce("redirected")
    .mockResolvedValueOnce({ bytes: 50, files: 1, tool_found: true })
    .mockResolvedValueOnce({ code: 17, before: 50, after: 35 });
  const click = async (text: string) => {
    await v
      .findAll("button")
      .find((b) => b.text().includes(text))!
      .trigger("click");
    await flushPromises();
  };
  await click("核对缓存");
  expect(v.text()).toContain("路径重定向");
  await click("核对缓存");
  await click("清理");
  expect(v.text()).toContain("工具执行失败 · 退出码 17 · 减少 15 字节");
  expect(v.text()).toContain("50 → 35");
  expect(cacheResult(null)).toContain("已取消");
  expect(cacheResult({ code: null, before: 4, after: null })).toContain(
    "超时或中断",
  );
  v.unmount();
});
