// @vitest-environment jsdom
import { mount } from "@vue/test-utils";
import { expect, it } from "vitest";
import OverviewPulls from "../src/OverviewPulls.vue";

const item = (n: number) => ({
  ref: "pull" + n,
  number: n,
  repo: "me/project",
  title: "Update " + n,
  author: "someone",
  time: 1700000000,
  mine: false,
  requested: false,
  draft: false,
  bot: false,
  security: false,
  head: "a".repeat(40),
  headRepo: "me/project",
  headBranch: "feature",
  url: "https://github.com/me/project/pull/" + n,
});
const initial = {
  project: "",
  focusRef: "",
  related: {},
  data: {
    login: "me",
    scope: "account",
    repoCount: 3,
    partial: false,
    items: [item(1)],
  },
};
it("keeps bot security hints visible, folds noise, paginates and follows the exact event", async () => {
  const items = Array.from({ length: 32 }, (_, n) => ({
    ...item(n + 1),
    bot: n < 30,
    security: n === 0,
  }));
  const v = mount(OverviewPulls, {
    props: { ...initial, data: { ...initial.data, items } },
  });
  expect(v.findAll(".pr-item")).toHaveLength(3);
  expect(v.text()).toContain("全部 32");
  expect(v.text()).toContain("机器人 30");
  expect(v.text()).toContain("已折叠 29");
  expect(v.find(".pr-item").text()).toContain("安全相关");
  await v.find(".pr-more button").trigger("click");
  expect(v.findAll(".pr-item")).toHaveLength(6);
  await v.find(".pr-more button").trigger("click");
  expect(v.findAll(".pr-item")).toHaveLength(12);
  await v.setProps({ focusRef: "pull24" });
  expect(v.find(".pr-item").text()).toContain("Update 24");
  await v.find(".pr-title").trigger("click");
  expect(v.emitted("open")).toEqual([[items[23].url]]);
});
it("separates status, roles and partial pages and resets filters on account change", async () => {
  const items = [
    {
      ...item(1),
      requested: true,
      review: "CHANGES_REQUESTED",
      checks: "SUCCESS",
      mergeable: "CONFLICTING",
    },
    { ...item(2), repo: "other/example", mine: true, draft: true },
  ];
  const v = mount(OverviewPulls, {
    props: { ...initial, data: { ...initial.data, items, partial: true } },
  });
  expect(v.get("[role=status]").text()).toContain("仅载入 2 条");
  expect(v.find(".pr-item").text()).toContain("检查通过");
  expect(v.find(".pr-item").text()).toContain("有合并冲突");
  expect(v.find(".pr-item").text()).toContain("合并条件未知");
  expect(v.find(".pr-item").text()).toContain("要求修改");
  await v.get("select").setValue("other/example");
  expect(v.findAll(".pr-item")).toHaveLength(1);
  expect(v.text()).toContain("检查未知");
  await v.findAll(".pr-filters button")[1].trigger("click");
  expect(v.findAll(".pr-item")).toHaveLength(0);
  await v.setProps({
    data: {
      ...initial.data,
      scope: "another",
      login: "another",
      items: [item(3)],
    },
  });
  expect(v.text()).toContain("@another");
  expect(v.text()).toContain("Update 3");
  expect(v.text()).not.toContain("other/example");
});
it("only follows a trusted PR head and exact destination", async () => {
  const one = item(1);
  const related = {
    trees: [
      { id: "wrong", github: one.repo, head: "wrong", branch: "feature" },
      { id: "tree", github: one.repo, head: one.head, branch: "feature" },
    ],
    sessions: [
      { ref: "wrong", head: one.head, prUrl: "wrong" },
      {
        ref: "session",
        head: one.head,
        prUrl: one.url,
        key: "WI-1",
        request: "request-1",
      },
    ],
  };
  const v = mount(OverviewPulls, {
    props: {
      ...initial,
      related: {
        trees: { items: related.trees },
        sessions: { items: related.sessions },
      },
    },
  });
  const buttons = v.findAll(".pr-line button");
  expect(buttons).toHaveLength(3);
  for (const button of buttons) await button.trigger("click");
  expect(v.emitted("task")).toEqual([["request-1"]]);
  expect(v.emitted("jump")).toEqual([
    ["trees", "tree"],
    ["sessions", "session"],
  ]);
});
