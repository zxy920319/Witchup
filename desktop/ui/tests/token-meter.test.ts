// @vitest-environment jsdom
import { setLanguage } from "../src/i18n";
import { beforeEach, expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import TokenMeter from "../src/TokenMeter.vue";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const row = {
  id: "a",
  turn: 1,
  at: "2026-01-03T08:00:00Z",
  model: "demo",
  tools: ["edit"],
  failures: 0,
  input: 100,
  cached: 80,
  uncached: 20,
  output: 20,
  reasoning: 5,
  net: 40,
  total: 120,
  issue: "未归类",
  category: "未归类",
  manual: false,
};
const session = "a".repeat(64),
  second = "b".repeat(64);
const report = {
  session,
  version: 1,
  rows: [
    row,
    { ...row, turn: 2, id: "b", issue: "测试范围", category: "测试" },
  ],
  totals: {
    input: 200,
    cached: 160,
    uncached: 40,
    output: 40,
    reasoning: 10,
    net: 80,
    total: 240,
  },
  complete: true,
  warnings: [],
  preview: ['[{"n":1,"tools":{"edit":1}}]', '[{"n":2}]'],
};
function open() {
  return mount(TokenMeter);
}
const button = (v: ReturnType<typeof open>, text: string) => {
  const w = v.findAll("button").find((b) => b.text().includes(text));
  if (!w) throw Error(text);
  return w;
};
type Q = {
  action: string;
  session?: string;
  version?: number;
  category?: string;
  issue?: string;
  id?: string;
  model?: string;
};
const asked = () =>
  call.mock.calls.map((c) => (c[1] as { request: Q }).request);
function api(dispatch: (q: Q) => unknown) {
  call.mockImplementation(async (c, a) => {
    if (c !== "token_meter") throw Error("unexpected command");
    return dispatch((a as { request: Q }).request);
  });
}
beforeEach(() => {
  call.mockReset();
});
it("follows a live report, drills into new failures and stops the selected grant", async () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  const visibility = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  const initial = {
    active: true,
    session,
    grant: 7,
    version: 1,
    started: 5000,
    updated: 5000,
    checked: 5000,
    from: 2,
    responses: 0,
    added: null,
    tests: 0,
    testTokens: null,
    failedTurns: [] as number[],
  };
  const next = {
    ...initial,
    version: 2,
    added: 5000,
    responses: 2,
    failedTurns: [4],
    tests: 1,
    testTokens: 3000,
  };
  let live = false;
  api((q) => {
    if (q.action === "list") return [];
    if (q.action === "track_start") {
      live = true;
      return { ...report, tracking: initial };
    }
    if (q.action === "track_status") return next;
    if (q.action === "track_stop") {
      live = false;
      return { active: false };
    }
    if (q.action === "read" && (live || q.session === session))
      return {
        ...report,
        version: 2,
        tracking: live ? next : { active: false },
        rows: [
          ...report.rows,
          { ...row, id: "c", turn: 3, total: 3000, category: "测试" },
          { ...row, id: "d", turn: 4, total: 2000, failures: 2 },
        ],
      };
    return report;
  });
  const v = open();
  try {
    await flushPromises();
    expect(asked().some((q) => q.action === "track_start")).toBe(false);
    await button(v, "开始跟踪").trigger("click");
    await flushPromises();
    expect(v.text()).toContain("尚未识别");
    expect(v.text()).toContain("待计量");
    await vi.advanceTimersByTimeAsync(2000);
    await flushPromises();
    expect(v.text()).toContain("5,000 Token");
    expect(v.text()).toContain("3,000 Token");
    await button(v, "明确失败").trigger("click");
    expect(v.findAll(".tm-toggle")).toHaveLength(1);
    expect(v.get(".tm-toggle").text()).toContain("第 4 轮");
    await button(v, "新增").trigger("click");
    expect(v.findAll(".tm-toggle")).toHaveLength(2);
    await button(v, "停止跟踪").trigger("click");
    await flushPromises();
    expect(asked()).toContainEqual({ action: "track_stop", grant: 7 });
    expect(v.findAll(".tm-toggle")).toHaveLength(4);
    expect(v.text()).toContain("已停止跟踪");
  } finally {
    v.unmount();
    visibility.mockRestore();
    vi.useRealTimers();
  }
});
it("imports, drills down, corrects one response and restores its assignment after reopen", async () => {
  let saved: typeof report | null = null;
  api((q) => {
    if (q.action === "list")
      return saved ? [{ session, at: row.at, total: 240, model: "demo" }] : [];
    if (q.action === "import") saved = structuredClone(report);
    if (q.action === "correct" && saved) {
      saved.version++;
      Object.assign(saved.rows[0], {
        issue: q.issue,
        category: q.category,
        manual: true,
      });
    }
    return structuredClone(saved);
  });
  let v = open();
  await flushPromises();
  expect(v.text()).toContain("无需启动模型");
  await button(v, "选择或更新").trigger("click");
  await flushPromises();
  expect(v.get(".tm-amount strong").text()).toBe("240");
  expect(v.text()).toContain("两维度与总量一致");
  expect(v.findAll(".tm-toggle")).toHaveLength(2);
  await button(v, "未归类 1").trigger("click");
  expect(v.findAll(".tm-toggle")).toHaveLength(1);
  await v.get(".tm-toggle").trigger("click");
  expect(v.get(".tm-detail").text()).toContain("其中推理 5");
  await v.get('[aria-label="修正问题"]').setValue("权限修复");
  await v.get('[aria-label="修正活动"]').setValue("修复");
  await button(v, "保存修正").trigger("click");
  await flushPromises();
  expect(asked()).toContainEqual({
    action: "correct",
    id: "a",
    session,
    version: 1,
    category: "修复",
    issue: "权限修复",
  });
  expect(v.text()).toContain("权限修复");
  v.unmount();
  v = open();
  await flushPromises();
  expect(v.text()).toContain("已修正");
  expect(v.get(".tm-amount strong").text()).toBe("240");
  expect(asked().some((q) => q.action === "analyze")).toBe(false);
  v.unmount();
});
it("requires fresh consent after changing endpoint and never sends rows from the webview", async () => {
  api((q) => {
    if (q.action === "list") return [];
    if (q.action === "analyze") throw "本机模型不可用";
    return report;
  });
  const v = open();
  await flushPromises();
  expect(v.get("pre").text()).toBe(report.preview[0]);
  await button(v, "下一段").trigger("click");
  expect(v.get("pre").text()).toBe(report.preview[1]);
  const run = button(v, "开始本机分析");
  await v.get('[aria-label="本机模型名称"]').setValue("demo");
  expect(run.attributes("disabled")).toBeDefined();
  await v.get('input[type="checkbox"]').setValue(true);
  await v.get('[aria-label="本机模型服务"]').setValue("compatible:1234");
  expect(run.attributes("disabled")).toBeDefined();
  await v.get('input[type="checkbox"]').setValue(true);
  await run.trigger("click");
  await flushPromises();
  expect(asked().filter((q) => q.action === "analyze")).toEqual([
    {
      action: "analyze",
      previewConfirmed: true,
      session,
      version: 1,
      model: "demo",
      endpoint: { protocol: "compatible", port: 1234 },
    },
  ]);
  expect(v.text()).toContain("本机模型不可用");
  expect(v.get(".tm-amount strong").text()).toBe("240");
  expect(button(v, "开始本机分析").attributes("disabled")).toBeDefined();
  v.unmount();
});
it("ignores late responses after switching sessions and keeps unknown distinct from zero", async () => {
  let finish: (v: unknown) => void = () => {};
  api((q) => {
    if (q.action === "list") return [];
    if (q.action === "analyze")
      return new Promise((resolve) => (finish = resolve));
    if (q.action === "cancel") return null;
    if (q.session === second)
      return {
        ...report,
        session: second,
        rows: [{ ...row, total: null }],
        complete: false,
        warnings: ["来源不完整"],
        totals: { ...report.totals, total: null },
      };
    return report;
  });
  const v = open();
  await flushPromises();
  await v.get('[aria-label="本机模型名称"]').setValue("demo");
  await v.get('input[type="checkbox"]').setValue(true);
  await button(v, "开始本机分析").trigger("click");
  await v.setProps({ session: second });
  await flushPromises();
  expect(asked()).toContainEqual({ action: "cancel", session });
  finish(report);
  await flushPromises();
  expect(v.get(".tm-amount strong").text()).toBe("未知");
  expect(v.text()).toContain("来源不完整");
  expect(v.text()).not.toContain("测试范围");
  v.unmount();
});
it("shows only a preview of suggestions, filters turns and removes a record only on confirmation", async () => {
  let removed = false;
  api((q) => {
    if (q.action === "list")
      return removed
        ? []
        : [{ session, at: row.at, total: 240, model: "demo" }];
    if (q.action === "forget") {
      removed = true;
      return null;
    }
    return {
      ...report,
      rows: [
        row,
        {
          ...report.rows[1],
          confidence: 0.67,
          basis: "工具 3 次",
          advice: "可能是必要回归。",
        },
      ],
    };
  });
  const v = open();
  await flushPromises();
  await v.get('[aria-label="查看轮次"]').setValue("2");
  expect(v.findAll(".tm-toggle")).toHaveLength(1);
  await v.get(".tm-toggle").trigger("click");
  expect(v.text()).toContain("67%");
  const preview = v.get("textarea").element as HTMLTextAreaElement;
  expect(preview.value).toBe("工具 3 次\n可能是必要回归。");
  expect(preview.value).not.toContain("测试范围");
  await button(v, "移除本机记录").trigger("click");
  expect(removed).toBe(false);
  await button(v, "确认移除").trigger("click");
  await flushPromises();
  expect(asked()).toContainEqual({ action: "forget", session, version: 1 });
  expect(v.find(".tm-report").exists()).toBe(false);
  expect(v.find('[aria-label="本机用量记录"]').exists()).toBe(false);
  v.unmount();
});
it("keeps all responses in the reconciliation when the ranked chart only shows ten issues", async () => {
  const rows = Array.from({ length: 12 }, (_, i) => ({
    ...row,
    id: String(i),
    turn: i + 1,
    total: i + 1,
    issue: "验证 " + (i + 1),
    category: "测试",
  }));
  api((q) =>
    q.action === "list"
      ? []
      : { ...report, rows, totals: { ...report.totals, total: 78 } },
  );
  const v = open();
  await flushPromises();
  const issues = v.findAll(".tm-chart")[0].findAll(".tm-bar");
  expect(issues).toHaveLength(10);
  expect(issues[0].text()).toContain("验证 12");
  expect(v.text()).toContain("两维度与总量一致");
  expect(v.findAll(".tm-toggle")).toHaveLength(12);
  await issues[0].trigger("click");
  expect(v.findAll(".tm-toggle")).toHaveLength(1);
  expect(v.get(".tm-toggle").text()).toContain("第 12 轮");
  v.unmount();
});

it("keeps wire categories and custom issue names when editing in English", async () => {
  api(q => q.action === "list" ? [] : structuredClone(report));
  const v = open();
  try {
    await flushPromises();
    await button(v, "选择或更新").trigger("click");
    await flushPromises();
    setLanguage("en-US");
    await flushPromises();
    expect(v.text()).toContain("测试范围");
    await v.get(".tm-toggle").trigger("click");
    await v.get('[aria-label="Correct issue"]').setValue("权限修复");
    const category = v.get('[aria-label="Correct activity"]');
    expect(category.text()).toContain("Fix");
    await category.setValue("修复");
    await button(v, "Save correction").trigger("click");
    await flushPromises();
    expect(asked()).toContainEqual({ action: "correct", id: "a", session, version: 1, category: "修复", issue: "权限修复" });
  } finally { v.unmount(); setLanguage("zh-CN"); }
});
