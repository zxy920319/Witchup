// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Login from "../src/LoginEntry.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("inspects first and never assumes a requested change succeeded", async () => {
  const call = vi
    .mocked(invoke)
    .mockResolvedValueOnce(false)
    .mockResolvedValueOnce(false);
  const v = mount(Login);
  expect(call).not.toHaveBeenCalled();
  await v.get("[data-login]").trigger("click");
  await flushPromises();
  await v.findAll("button")[1].trigger("click");
  await flushPromises();
  expect(v.text()).toContain("未登记");
  expect(call.mock.calls.map((c) => c[1])).toEqual([
    { enable: null },
    { enable: true },
  ]);
});
it("preserves stale handlers and never registers on a check", async () => {
  const call = vi.mocked(invoke).mockClear().mockResolvedValueOnce("conflict");
  const v = mount(Login);
  await v.get("[data-uri]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("已保留原项");
  expect(call.mock.calls).toEqual([["uri_entry", { register: false }]]);
  expect(v.find("[data-register]").exists()).toBe(false);
});
it("offers a separate repair after an installation conflict", async () => {
  const call = vi
    .mocked(invoke)
    .mockClear()
    .mockRejectedValueOnce("登录项不可用或属于其他安装")
    .mockResolvedValueOnce(true);
  const v = mount(Login);
  await v.get("[data-login]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledTimes(1);
  await v.get("[data-repair]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("login_entry", {
    enable: true,
    repair: true,
  });
  expect(v.text()).toContain("已登记");
});
