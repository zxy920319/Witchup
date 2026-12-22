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
      changed: ["kept"],
      removed: ["removed"],
      items: [
        {
          kind: "agent",
          name: "手动配置",
          origin: "仅本次",
          state: "运行状态未知",
          flags: [],
        },
        {
          kind: "skill",
          name: "kept",
          origin: "项目级",
          state: "未知",
          flags: [],
        },
        {
          kind: "skill",
          name: "added",
          origin: "项目级",
          state: "未知",
          flags: [],
        },
        {
          kind: "plugin",
          name: "local",
          origin: "手动配置",
          state: "禁用",
          flags: [],
        },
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
  const config = JSON.stringify({
    mcpServers: { testing: { enabled: true, disabled: true } },
    plugins: { local: false },
  });
  await v.get("textarea").setValue(config);
  await v.get("[data-env-review]").trigger("click");
  await flushPromises();
  expect(v.get("textarea").element.value).toBe("");
  expect(call).toHaveBeenCalledWith("environment_action", {
    action: { kind: "review", id: 5, config },
  });
  expect(v.findAll("nav button").map((b) => b.text())).toEqual([
    "Agent",
    "项目",
    "Skills",
    "MCP",
    "插件",
    "安装明细",
    "重复与风险",
    "扫描说明",
  ]);
  for (const button of v.findAll("nav button")) {
    await button.trigger("click");
    if (button.text() === "项目") {
      for (const change of [
        "新增 1 · added",
        "移除 1 · removed",
        "内容变化 1 · kept",
      ])
        expect(v.text()).toContain(change);
    }
    const names = v.findAll("tbody tr").map((r) => r.findAll("td")[1].text());
    if (button.text() === "Agent") expect(names).toEqual(["手动配置"]);
    if (button.text() === "Skills") expect(names).toEqual(["kept", "added"]);
    if (button.text() === "插件") {
      expect(names).toEqual(["local"]);
      expect(v.text()).toContain("禁用");
    }
    if (button.text() === "安装明细") expect(names).toHaveLength(5);
    if (button.text() === "扫描说明")
      expect(v.text()).toContain("不处理会话索引");
    if (["重复与风险", "MCP"].includes(button.text()))
      expect(names).toEqual(["testing"]);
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
it("discards a late review and draft when the keyed scan changes", async () => {
  const call = vi.mocked(invoke);
  call.mockReset();
  let resolve!: (value: unknown) => void;
  call.mockImplementationOnce(() => new Promise((r) => (resolve = r)));
  const host = mount(
    {
      components: { Environment },
      props: ["id"],
      template: '<Environment :id="id" :key="id" />',
    },
    { props: { id: 5 } },
  );
  await host.get("[data-env-review]").trigger("click");
  await host.setProps({ id: 6 });
  resolve({
    run: 5,
    items: [
      {
        kind: "skill",
        name: "stale",
        origin: "test",
        flags: [],
        state: "未知",
      },
    ],
  });
  await flushPromises();
  expect(host.text()).not.toContain("stale");
  await host.get("textarea").setValue("prior-draft");
  await host.setProps({ id: 7 });
  expect(host.get("textarea").element.value).toBe("");
  expect(call).toHaveBeenCalledTimes(1);
  host.unmount();
});
it("rejects a response labelled with another project even if the request is current", async () => {
  const call = vi.mocked(invoke).mockReset();
  const v = mount(Environment, { props: { id: 6 } });
  call.mockResolvedValueOnce({
    run: 5,
    items: [
      {
        kind: "skill",
        name: "wrong-scope",
        origin: "project",
        flags: [],
        state: "已发现",
      },
    ],
  });
  await v.get("[data-env-review]").trigger("click");
  await flushPromises();
  expect(v.text()).not.toContain("wrong-scope");
  expect(v.text()).toContain("无法完成核对");
  v.unmount();
});

it("keeps an invalid config for correction, clears it on success and scans on request", async () => {
  const call = vi
    .mocked(invoke)
    .mockReset()
    .mockRejectedValueOnce("config_invalid")
    .mockResolvedValueOnce({ run: 1, items: [] })
    .mockResolvedValueOnce(true);
  const v = mount(Environment, {
    props: { id: 1, quick: true, ranges: ["demo"] },
  });
  expect(v.text()).toContain("快速扫描 · demo");
  const input = v.get("textarea");
  await input.setValue("{");
  await v.get("[data-env-review]").trigger("click");
  await flushPromises();
  expect(input.element.value).toBe("{");
  expect(v.text()).toContain("修正 JSON");
  await input.setValue("{}");
  await v.get("[data-env-review]").trigger("click");
  await flushPromises();
  expect(input.element.value).toBe("");
  expect(v.text()).toContain("未发现");
  await v
    .findAll("button")
    .find((b) => b.text().includes("常规扫描"))!
    .trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith(
    "pick_scan",
    expect.objectContaining({ regular: true, hash: false }),
  );
  expect(v.emitted("refresh")).toHaveLength(1);
  v.unmount();
});
