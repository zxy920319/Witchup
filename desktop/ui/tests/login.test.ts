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

it("shows explicit feedback for repeated checks even when the path stays the same", async () => {
  const call = vi
    .mocked(invoke)
    .mockReset()
    .mockResolvedValueOnce(true)
    .mockResolvedValue({
      current: "current/WuMode.exe",
      registered: "current/WuMode.exe",
      matches: true,
    });
  const v = mount(Login, { props: { mode: "general" } });
  await flushPromises();
  for (const n of [1, 2]) {
    await v.get("[data-target]").trigger("click");
    await flushPromises();
    expect(v.text()).toContain("启动项与当前版本一致");
    expect(v.text()).toContain("第 " + n + " 次检查");
  }
  expect(call.mock.calls.slice(1)).toEqual([
    ["login_target"],
    ["login_target"],
  ]);
  v.unmount();
});
it("distinguishes an absent target from another installation without modifying it", async () => {
  const call = vi
    .mocked(invoke)
    .mockReset()
    .mockResolvedValueOnce(false)
    .mockResolvedValueOnce({ current: "new", registered: null, matches: false })
    .mockResolvedValueOnce({
      current: "new",
      registered: "old",
      matches: false,
    });
  const v = mount(Login, { props: { mode: "general" } });
  await flushPromises();
  await v.get("[data-target]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("没有登记程序");
  await v.get("[data-target]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("old");
  expect(v.text()).toContain("new");
  expect(v.get("[data-repair]").text()).toContain("改为当前版本");
  expect(call.mock.calls.slice(1)).toEqual([
    ["login_target"],
    ["login_target"],
  ]);
  v.unmount();
});
