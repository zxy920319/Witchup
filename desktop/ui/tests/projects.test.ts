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
