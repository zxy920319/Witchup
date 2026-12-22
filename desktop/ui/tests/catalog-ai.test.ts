// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { vi, it, expect, beforeEach, afterEach } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import Catalog from "../src/ScanCatalog.vue";
const call = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: call, Channel: class {} }));
const kinds = [
  "projects",
  "models",
  "agents",
  "skills",
  "mcp",
  "plugins",
  "folders",
  "cache",
];
const labels = [
  "项目与工作树",
  "模型与绘画",
  "Agent 与会话",
  "Skills",
  "MCP",
  "插件",
  "目录与小文件",
  "开发工具缓存",
];
beforeEach(() => {
  setActivePinia(createPinia());
  Object.assign(HTMLDialogElement.prototype, {
    showModal: vi.fn(),
    close: vi.fn(),
  });
  call.mockReset().mockImplementation(async (op: string) => {
    if (op === "discover")
      return {
        groups: kinds.map((kind) => ({
          kind,
          path: "D:\\private\\" + kind,
          relative: kind,
          marker: "项目标记",
          files: 1,
          bytes: 15,
          models: 0,
          small: 0,
          flows: 0,
        })),
        omitted: 0,
      };
    if (op === "space_panel")
      return { choices: [{ id: "local", label: "本机模型" }], cached: null };
    if (op === "explain_space")
      return { answer: { decision: "本机解释" }, model: "test", generated: 1 };
    if (op === "read_docker")
      return [
        9,
        {
          rows: [
            {
              kind: "image",
              name: "test",
              id: "12345",
              size: "42",
              state: "stopped",
            },
          ],
          totals: [],
        },
      ];
  });
});
afterEach(() => vi.restoreAllMocks());
it.each(labels)(
  "reviews a selected %s item via the native catalog",
  async (label) => {
    const v = mount(Catalog, { props: { id: 3, size: String } });
    await flushPromises();
    await v
      .findAll("nav button")
      .find((b) => b.text() === label)!
      .trigger("click");
    const icon = v.get('.group button[title="这是什么"]');
    await icon.trigger("click");
    await flushPromises();
    expect(call).toHaveBeenCalledWith("explain_space", {
      id: 3,
      path: ":group:" + labels.indexOf(label),
      folder: true,
      choice: "local",
    });
    expect(v.text()).toContain("本机解释");
    expect(JSON.stringify(call.mock.calls)).not.toContain("private");
    v.unmount();
  },
);
it("uses the current Docker snapshot without triggering a Docker action", async () => {
  const v = mount(Catalog, { props: { id: 3, size: String } });
  await flushPromises();
  await v
    .findAll("nav button")
    .find((b) => b.text() === "Docker")!
    .trigger("click");
  await v.get("[data-docker]").trigger("click");
  await flushPromises();
  await v.get('td button[title="这是什么"]').trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith(
    "explain_space",
    expect.objectContaining({ path: ":docker:9:0" }),
  );
  expect(call).not.toHaveBeenCalledWith("docker_action", expect.anything());
  v.unmount();
});
