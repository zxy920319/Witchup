// Run after npm run build with playwright-core available. All IPC is simulated.
const { chromium } = require("playwright-core");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const assert = require("node:assert/strict");
(async () => {
  const b = await chromium.launch({ ...(process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : { channel: "msedge" }), headless: true });
  try {
    const p = await b.newPage({
      viewport: { width: 960, height: 700 },
      locale: "zh-CN",
    });
    p.setDefaultTimeout(5000);
    const errors = [];
    p.on("pageerror", (e) => errors.push(e.message));
    await p.route("**/*", (route) => {
      const u = new URL(route.request().url());
      if (
        u.origin !== "https://fixture.invalid" ||
        !/^\/(assets\/[\w.-]+)?$/.test(u.pathname)
      )
        return route.abort();
      const file = u.pathname === "/" ? "index.html" : u.pathname;
      return route.fulfill({
        body: readFileSync(join(__dirname, "../dist", file)),
        contentType: file.endsWith("html")
          ? "text/html; charset=utf-8"
          : file.endsWith("css")
            ? "text/css"
            : "text/javascript",
      });
    });
    await p.addInitScript(() => {
      const project = "studio/deck",
        head = "c".repeat(40),
        branch = "feat/journal";
      const time = Math.floor(Date.now() / 1000) - 60;
      const items = {
        sessions: [
          {
            ref: "r",
            agent: "Codex",
            project,
            device: "desktop",
            source: "Hub",
            request: "abc",
            title: "等待答复",
            action: "等待用户答复",
            state: "waiting",
            time,
            contact: time,
            key: "DEMO-17",
            tickets: ["DEMO-17"],
            head,
            branch,
            usage: {
              meter: "a".repeat(64), start: time-60, end: time,
              total: 120,
              input: 100,
              cached: 80,
              output: 20,
              reasoning: 5,
              model: "example",
              groups: [{ category: "构建验证", tokens: 120 }],
            },
          },
        ],
        pulls: [
          {
            ref: "pr",
            id: "pr",
            repo: project,
            project,
            title: "按项目查看最近工作",
            author: "example",
            url: "https://github.com/studio/deck/pull/42",
            head,
            headRepo: project,
            headBranch: branch,
            number: 42,
            checks: "SUCCESS",
            time: time - 200,
            requested: true,
          },
        ],
        trees: [
          {
            id: "tree",
            project,
            github: project,
            repo: "D:/demo",
            path: "D:/demo/client",
            head,
            branch,
            time: time - 700,
            ahead: 2,
            behind: 0,
            upstream: "origin/feat/journal",
            changed: 1,
            untracked: 1,
          },
        ],
      };
      window.ops = [];
      window.__TAURI_INTERNALS__ = {
        metadata: {
          currentWindow: { label: "worktrees" },
          currentWebview: { label: "worktrees" },
        },
        invoke: async (op, args) => {
          window.ops.push([op, args]);
          if (op === "token_meter") {
            const session = "a".repeat(64), at = new Date(time * 1000).toISOString();
            const totals = { input:100,cached:80,uncached:20,output:20,reasoning:5,net:40,total:120 };
            const record = { session, at, model:"gpt-5", total:120 };
            if (args.request.action === "list") return [record];
            if (args.request.action !== "read") throw Error("unexpected write");
            return {session,version:1,complete:true,totals,warnings:[],preview:[],
              rows:[{...totals,at,model:"gpt-5",id:"one",turn:1,tools:["shell"],failures:0,
                     issue:"回归验证",category:"测试",manual:true}]};
          }
          if (op === "decision_mark") return {seen: true, later:0};
          if (op === "decision_open") return "pr";
          if (op === "worktree_manager")
            return { rules: [], items: [], history: [], notes: [] };
          if (op !== "workspace_read") return null;
          const src = args.source === "hub" ? "sessions" : args.source;
          return {
            fetchedAt: time,
            scope: "demo",
            login: "example",
            partial: false,
            repoCount: 1,
            decisions: src === "pulls" ? [{
              token:"a".repeat(64),expiry:time+3600,source:"pulls",rank:2,
              reason:"请你评审",seen:false,later:0,
              targets:[{label:"#42 · 按项目查看最近工作",project,id:"demo"}],
            }] : [],
            items: items[src],
            events: items[src].map((r) => ({
              id: src,
              project,
              time: r.time,
              title: r.title || "保存工作区筛选条件",
              actor: src === "sessions" ? "Agent" : "未知",
              ref: r.ref || r.id,
              token: src[0].repeat(64),
              seen: 0,
            })),
          };
        },
      };
    });
    await p.goto("https://fixture.invalid/?overview");
    await p.locator(".ws-event").first().waitFor();
    const click = (label) =>
      p.getByRole("button", { name: label, exact: true }).first().click();
    const shot = async (label) => {
      if (process.env.WORKSPACE_SHOTS)
        await p.screenshot({
          path: join(process.env.WORKSPACE_SHOTS, label + ".png"),
        });
    };
    const check = async () =>
      assert.ok(
        await p.evaluate(
          () =>
            document.documentElement.scrollWidth <= innerWidth &&
            Array.from(
              document.querySelectorAll(".ws-home,.ws-detail,.ws-grid"),
            ).every((e) => e.scrollWidth <= e.clientWidth + 1),
        ),
      );
    await click("读取 GitHub");
    await p.getByText("请你评审").waitFor();
    assert.equal(await p.locator("[data-decision-count]").innerText(), "1");
    await click("标为已读");
    await p.getByText("已读",{exact:true}).waitFor();
    await p.locator(".decision-link").click();
    assert.ok(await p.evaluate(()=>window.ops.some(([op])=>op==="decision_open")));
    assert.equal(await p.locator("[data-decision-count]").innerText(), "1");
    await p.waitForFunction(() =>
      window.ops.some(([op]) => op === "workspace_viewed"),
    );
    await check();
    await shot("journal");
    await p.locator(".ws-event").filter({ hasText: "等待答复" }).click();
    await p.getByText("构建验证", { exact: false }).first().waitFor();
    await shot("session");
    await click("查看问题与轮次");
    await p.locator(".tm-report").waitFor();
    assert.ok(await p.evaluate(()=>window.ops.some(([op,q])=>op==="token_meter" && q.request.session==="a".repeat(64))));
    await p.getByText("回归验证",{exact:false}).first().waitFor();
    await check();
    await shot("meter");
    await click("返回AI 会话");
    await p.locator(".measure button").waitFor();
    await click("返回工作记录");
    await p.locator(".ws-event").filter({ hasText: "按项目" }).click();
    await p.locator(".pr-title").first().waitFor();
    await shot("pr");
    await p.locator(".pr-title").first().click();
    assert.ok(
      await p.evaluate(() =>
        window.ops.some(([op]) => op === "workspace_open_pr"),
      ),
    );
    await click("返回工作记录");
    await p.locator(".ws-event").filter({ hasText: "保存工作区" }).click();
    await p.locator("[aria-expanded=true]").first().waitFor();
    await shot("tree");
    for (const width of [720, 960, 1350]) {
      await p.setViewportSize({ width, height: 700 });
      for (const name of ["最近变化", "AI 会话", "Token 用量", "开放 PR", "工作树"]) {
        await p.locator(".ws-tabs button").filter({ hasText: name }).click();
        await check();
      }
    }
    await click("空间管理");
    await p.getByRole("heading", { name: "工作区管理" }).waitFor();
    await click("工作总览");
    await p.locator(".ws-tabs").waitFor();
    await p.evaluate(() => window.dispatchEvent(new Event("wumode-pending")));
    await p.locator(".trees .tabs [aria-pressed=true]").filter({hasText:"需要你确认"}).waitFor();
    await click("工作总览");
    await p.locator(".ws-tabs").waitFor();
    assert.deepEqual(errors, []);
    assert.ok(
      await p.evaluate(() =>
        window.ops.every(
          ([op, args]) =>
            op !== "worktree_manager" ||
            ["read", "progress"].includes(args.action),
        ),
      ),
    );
    console.log(
      "Workspace: journal, viewed markers, session usage, PR link, worktree, layout and management passed",
    );
  } finally {
    await b.close();
  }
})().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
