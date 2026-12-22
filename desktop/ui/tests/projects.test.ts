// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Projects from "../src/Projects.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("binds searches to a registered revision rather than an editable directory", async () => {
  const base = {
    items: [{ id: [2], version: 4, name: "alpha", root: [1] }],
    choices: [{ id: [1], label: "sample" }],
  };
  const call = vi
    .mocked(invoke)
    .mockResolvedValueOnce(base)
    .mockResolvedValueOnce({
      ...base,
      page: {
        device: "fixture",
        files: [{ path: "test.txt", bytes: 1 }],
        folders: [],
      },
    });
  const v = mount(Projects, { props: { scan: 12 } });
  await v.get("button").trigger("click");
  await flushPromises();
  await v
    .findAll("button")
    .find((x) => x.text().includes("alpha"))!
    .trigger("click");
  await v.get("[data-query]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("test.txt");
  expect(call.mock.calls[1][1]).toEqual({
    action: {
      kind: "search",
      query: {
        rev: { id: [2], version: 4 },
        scan: 12,
        offset: 0,
        filter: "",
        duplicates: false,
        folders: false,
      },
    },
  });
  await v.findAll("input")[1].setValue("x");
  expect(v.text()).not.toContain("test.txt");
});
it("separates same-name registrations and prevents queries on unsaved changes", async () => {
  const base = {
    items: [1, 2].map((n) => ({
      id: [n],
      version: 1,
      name: "same",
      root: [n],
    })),
    choices: [1, 2].map((n) => ({ id: [n], label: String(n) })),
  };
  const call = vi.mocked(invoke).mockReset().mockResolvedValue(base);
  const v = mount(Projects, { props: { scan: 12 } });
  await v.get("button").trigger("click");
  await flushPromises();
  const btns = v.findAll("button").filter((x) => x.text().includes("same"));
  expect(btns[0].text()).not.toEqual(btns[1].text());
  await btns[1].trigger("click");
  await v.get("[data-query]").trigger("click");
  await flushPromises();
  expect(call.mock.calls[1][1]).toMatchObject({
    action: { query: { rev: { id: [2], version: 1 } } },
  });
  await v.get("input").setValue("rename");
  expect(v.find("[data-query]").exists()).toBe(false);
  v.unmount();
});

it("allows archiving a disconnected project, rebinding and scanning after save", async () => {
  const project = { name: "sample", root: [1], id: [3], version: 1 };
  const choices = [{ id: [2], label: "new root" }];
  const call = vi
    .mocked(invoke)
    .mockReset()
    .mockResolvedValueOnce({ items: [project], choices: [] })
    .mockResolvedValueOnce(choices)
    .mockResolvedValueOnce({
      items: [{ ...project, root: [2], version: 2 }],
      choices,
    })
    .mockResolvedValueOnce(true);
  const v = mount(Projects, { props: { scan: 7 } });
  const click = async (text: string) => {
    await v
      .findAll("button")
      .find((b) => b.text().includes(text))!
      .trigger("click");
    await flushPromises();
  };
  await click("刷新");
  await click("sample");
  expect(v.text()).toContain("改绑");
  expect(v.find("[data-query]").exists()).toBe(false);
  expect(
    v.findAll("button").find((b) => b.text() === "归档")!.element.disabled,
  ).toBe(false);
  await click("添加目录");
  await click("保存并扫描");
  expect(call).toHaveBeenLastCalledWith("scan_choice", {
    id: [2],
    hash: false,
    reconcile: false,
  });
  expect(v.emitted("refresh")).toHaveLength(1);
  v.unmount();
});
it.each([true, false])(
  "binds duplicate review to a matching project, digest=%s",
  async (content) => {
    const items = [{ name: "sample", root: [1], id: [3], version: 1 }],
      choices = [{ id: [1], label: "root" }];
    const call = vi
      .mocked(invoke)
      .mockReset()
      .mockResolvedValueOnce({ items, choices })
      .mockResolvedValueOnce({
        items,
        choices,
        page: { files: [], folders: [] },
      });
    const v = mount(Projects, { props: { scan: 7, content } });
    await v.get("button").trigger("click");
    await flushPromises();
    await v
      .findAll("button")
      .find((b) => b.text().includes("sample"))!
      .trigger("click");
    await v.findAll("select")[1].setValue("duplicates");
    await v.get("[data-query]").trigger("click");
    await flushPromises();
    expect(call.mock.calls[1][1]).toMatchObject({
      action: { query: { duplicates: content, scan: 7 } },
    });
    expect(v.text()).toContain(content ? "没有匹配项" : "单独授权");
    expect(call).toHaveBeenCalledTimes(2);
    v.unmount();
  },
);
