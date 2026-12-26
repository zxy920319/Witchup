// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { expect, it } from "vitest";
import OverviewTrees from "../src/OverviewTrees.vue";

const tree = {
  id: "checkout",
  project: "org/app",
  github: "org/app",
  path: "D:\\dev\\app",
  head: "abcdef01234567",
  branch: "feature",
  target: "main",
  contained: true,
  changed: 1,
  untracked: 2,
  conflicts: 1,
  active: true,
  ahead: 4,
  behind: 3,
  upstream: "origin/feature",
};
const props = {
  data: { items: [tree] },
  project: "",
  focusRef: "",
  related: {},
};

it("keeps local changes and occupation visible even when the target contains HEAD", async () => {
  const v = mount(OverviewTrees, { props });
  expect(v.text()).toContain("已分叉 ↑4 ↓3");
  expect(v.text()).toContain("冲突 1");
  expect(v.text()).toContain("未跟踪 2");
  await v.get(".tree-toggle").trigger("click");
  expect(v.text()).toContain("本地目标已包含此提交");
  expect(v.text()).toContain("仍有本地内容或活动需复核");
  expect(v.text()).toContain("远端实时状态未知");
  await v.get(".tree-links button").trigger("click");
  expect(v.emitted("manage")).toEqual([[tree.path]]);
});
it("navigates only by the same repository, branch and head", async () => {
  const p = {
    head: tree.head,
    headBranch: tree.branch,
    headRepo: tree.github,
    repo: "org/app",
    number: 3,
    id: "pull",
  };
  const s = {
    head: tree.head,
    branch: tree.branch,
    project: tree.github,
    agent: "Codex",
    ref: "session",
  };
  const v = mount(OverviewTrees, {
    props: {
      ...props,
      focusRef: tree.id,
      related: {
        pulls: { items: [p, { ...p, headRepo: "different/app", number: 4 }] },
        sessions: { items: [s, { ...s, head: "new", agent: "Grok" }] },
      },
    },
  });
  await flushPromises();
  expect(v.text()).toContain("org/app #3");
  expect(v.text()).not.toContain("#4");
  expect(v.text()).not.toContain("Grok");
  const actions = v.findAll(".tree-links button");
  await actions[0].trigger("click");
  await actions[1].trigger("click");
  expect(v.emitted("jump")).toEqual([
    ["pulls", "pull"],
    ["sessions", "session"],
  ]);
});
it("keeps missing, detached and untracked cases distinct and expands deep links", async () => {
  const items = Array.from({ length: 7 }, (_, i) => ({
    id: "work-" + i,
    path: "folder-" + i,
    project: i ? "app" : "other",
    head: tree.head,
  }));
  const v = mount(OverviewTrees, {
    props: {
      ...props,
      data: {
        items: [...items, { ...tree, error: "目录缺失", prunable: true }],
      },
    },
  });
  expect(v.findAll(".tree-toggle")).toHaveLength(5);
  expect(v.text()).toContain("目录缺失 · 失效登记");
  expect(v.text()).toContain("游离 HEAD");
  expect(v.text()).toContain("无跟踪信息");
  await v.get("input").setValue("folder-2");
  expect(v.findAll(".tree-toggle")).toHaveLength(1);
  await v.setProps({ focusRef: "work-6" });
  expect(v.text()).toContain("folder-6");
  await v.setProps({ project: "other" });
  expect(v.findAll(".tree-toggle")).toHaveLength(1);
  await v.setProps({ data: { items: [] } });
  expect(v.text()).not.toContain("folder-6");
});
