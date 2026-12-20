// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Environment from "../src/Environment.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("separates the eight views and does not sync on review", async () => {
  const v = mount(Environment, { props: { id: 5 } });
  const call = vi.mocked(invoke);
  expect(call).not.toHaveBeenCalled();
  call
    .mockResolvedValueOnce({
      run: 5,
      baseline: true,
      added: ["added"],
      changed: [],
      removed: [],
      items: [
        {
          kind: "mcp",
          name: "testing",
          flags: ["开关冲突"],
          state: "未知",
          origin: "手动配置",
        },
      ],
    })
    .mockResolvedValueOnce("conflict")
    .mockResolvedValueOnce([[42, "conflict"]]);
  await v.get("textarea").setValue("{}");
  await v.get("[data-env-review]").trigger("click");
  await flushPromises();
  expect(v.get("textarea").element.value).toBe("");
  expect(v.findAll("nav button")).toHaveLength(8);
  for (const button of v.findAll("nav button")) {
    await button.trigger("click");
    if (button.text() === "项目") expect(v.text()).toContain("added");
    if (["重复与风险", "MCP", "安装明细"].includes(button.text()))
      expect(v.text()).toContain("开关冲突");
  }
  expect(call).toHaveBeenCalledTimes(1);
  await v.findAll("nav button")[2].trigger("click");
  await v.get("[data-sync-skill]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("保留了本地修改");
  expect(call).toHaveBeenCalledWith("environment_action", {
    action: { kind: "sync" },
  });
  v.unmount();
});
