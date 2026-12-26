// From the repo root, run node desktop/ui/tests/feedback.browser.cjs with Playwright available.
// CHROMIUM_PATH optionally selects a local Chromium executable. All IPC and HTTP are mocked.
const { chromium } = require("playwright");
const { pathToFileURL } = require("node:url");
(async () => {
  const b = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH || undefined,
    headless: true,
  });
  try {
    const p = await b.newPage({ viewport: { width: 1140, height: 760 } });
    p.setDefaultTimeout(5000);
    const errors = [];
    p.on("pageerror", (e) => errors.push(e.message));
    process.chdir(require("node:path").join(__dirname, ".."));
    const { build } = await import(pathToFileURL(require.resolve("vite")));
    const vue = (
      await import(pathToFileURL(require.resolve("@vitejs/plugin-vue")))
    ).default;
    const { output } = await build({
      configFile: false,
      plugins: [vue()],
      build: { write: false },
      logLevel: "error",
    });
    const files = new Map(
      output.map((e) => ["/" + e.fileName, e.source ?? e.code]),
    );
    console.log([...files.keys()]);
    await p.route("**/*", (r) => {
      let s = new URL(r.request().url()).pathname;
      return r.fulfill({
        body: files.get(s === "/" ? "/index.html" : s) || "",
        contentType: s.endsWith("js")
          ? "application/javascript"
          : s.endsWith("css")
            ? "text/css"
            : "text/html",
      });
    });
    await p.addInitScript(() => {
      let tree = location.search.includes("tree"),
        multi = location.search.includes("many");
      const items = Array.from({ length: 12 }, (_, i) => ({
        repo: "Project",
        branch: "feature-" + i,
        target: "develop",
        head: "abc",
        reason: "已合并",
        eligible: true,
        pending: false,
        token: "t" + i,
        path: "D:/Projects/demo/worktree-" + i,
        size: { bytes: 23487899, partial: false },
      }));
      window.__TAURI_INTERNALS__ = {
        metadata: {
          currentWindow: { label: tree ? "worktrees" : "main" },
          currentWebview: { label: "main" },
        },
        invoke: async (c, a = {}) => {
          if (c == "access_status")
            return {
              sequence: 1,
              monitor: null,
              pairing: null,
              scan: null,
              check: null,
            };
          if (c == "model_settings_impact") return false;
          if (c == "model_settings_read")
            return { revision: 1, preference: null, invalid: false };
          if (c == "ai_catalog")
            return [
              {
                protocol: "ollama",
                model: "test-local",
                credential: "anonymous",
                endpoint: "http://127.0.0.1:11434",
                timeout_seconds: 90,
              },
            ];
          if (c == "snapshot")
            return {
              sequence: 1,
              busy: false,
              ready: true,
              paused: false,
              failure: false,
              progress: null,
              ...(multi
                ? {
                    paused: true,
                    startup_check: "expired",
                    capacity_notice: "C 盘可用空间不足",
                  }
                : {}),
            };
          if (c == "list_disks")
            return ["C", "D", "E"].map((letter, i) => ({
              letter,
              token: letter,
              total: 512 * 2 ** 30,
              free: (50 + 110 * i) * 2 ** 30,
              mft: true,
            }));

          if (c == "assistant_connection") return null;
          if (
            c == "scans" ||
            c == "results" ||
            (c == "scan_choices" && a.action.kind == "list")
          )
            return [];
          if (c == "cleanup_records")
            return { rules: [], holds: [], operations: [] };
          if (c == "worktree_manager") {
            if (a.action == "models") return [];
            if (a.action == "progress") return null;
            if (a.action == "confirm_preview")
              return {
                id: "preview",
                action: "clean",
                title: "清理这 12 个目录？",
                confirmLabel: "清理所选目录",
                message: "完整核对文本",
                items,
                count: items.length,
                totalBytes: 281854788,
                lose: "所选目录；符合条件的已合并本地分支也会一并清理",
                keep: ["远端分支", "待确认项", "受保护目录", "未选中的目录"],
                recovery: "无法撤销",
                warning: "只会处理复核通过的目录，但删除后无法撤销。",
                expiresInSeconds: 300,
              };
            if (a.action == "confirm_commit")
              throw "确认已过期，请关闭后重新核对。";
            return { items, rules: [], notes: [], history: [] };
          }
          throw "暂时无法读取，请重试。";
        },
      };
    });
    const load = async (q = "") => {
        await p.goto("http://127.0.0.1:18437/?" + q);
        await p.waitForTimeout(200);
      },
      click = async (s) => p.locator(s).first().click(),
      resize = async (width, height) => p.setViewportSize({ width, height });
    const assert = require("node:assert/strict");
    let checks = 0;
    const visible = async (...selectors) => {
      await p.waitForTimeout(100);
      for (const s of selectors) {
        const problem = await p
          .locator(s)
          .first()
          .evaluate((e) => {
            const b = e.getBoundingClientRect();
            const rect = [b.left, b.top, b.right, b.bottom].map(Math.round);
            if (
              !b.width ||
              !b.height ||
              b.left < -0.5 ||
              b.top < -0.5 ||
              b.right > innerWidth + 0.5 ||
              b.bottom > innerHeight + 0.5
            )
              return ["viewport", rect];
            for (let a = e.parentElement; a; a = a.parentElement) {
              let c = getComputedStyle(a);
              const r = a.getBoundingClientRect();
              if (
                a !== document.documentElement &&
                ((/(auto|scroll|clip|hidden)/.test(c.overflowY) &&
                  (b.top < r.top - 1 || b.bottom > r.bottom + 1)) ||
                  (/(auto|scroll|clip|hidden)/.test(c.overflowX) &&
                    (b.left < r.left - 1 || b.right > r.right + 1)))
              )
                return ["clipped", rect, a.className];
            }
            for (const y of [b.top + 3, b.bottom - 3, b.top + b.height / 2])
              for (const x of [
                b.left + b.width * 0.2,
                b.left + b.width * 0.5,
                b.left + b.width * 0.8,
              ]) {
                if (x !== b.left + b.width * 0.5 && y !== b.top + b.height / 2)
                  continue;
                let top = document.elementFromPoint(x, y);
                if (!e.contains(top)) return ["obscured", rect, top?.className];
              }
            return null;
          });
        assert.equal(problem, null, s + " " + JSON.stringify(problem));
        checks++;
      }
    };
    const active = (s) =>
      p.evaluate((s) => document.activeElement?.matches(s), s);
    for (const [w, h, n] of [
      [720, 500, 12],
      [960, 700, 1],
      [720, 500, 1],
      [960, 700, 12],
    ]) {
      await resize(w, h);
      await load("tree");
      await p.evaluate((n) => {
        const base = window.__TAURI_INTERNALS__.invoke;
        window.events = [];
        window.__TAURI_INTERNALS__.invoke = async (c, a = {}) => {
          if (a.action) window.events.push(a.action);
          const r = await base(c, a);
          if (r?.items) {
            r.items = r.items.slice(0, n);
            r.items[0].path = "D:/" + "长目录名".repeat(90) + "/worktree-0";
            if (a.action === "confirm_preview") {
              r.count = n;
              r.title = "清理这 " + n + " 个目录？";
            }
          }
          return r;
        };
      }, n);
      // The shortest Workspace must expose selection without scrolling past the overview.
      await visible(".head-actions button:has-text('重新扫描')", ".cleanbar input", ".cleanbar button", ".category summary");
      await click(".head-actions button:has-text('重新扫描')");
      await visible(".notice-toast", ".notice-toast button");
      assert.equal(await p.locator(".cleanbar input").isChecked(), false);
      await click(".cleanbar input");
      await click(".cleanbar button");
      await visible("#confirm-impact", ".confirm-actions .danger-solid");
      assert(await active(".confirm-actions .outline"));
      await p.keyboard.press("Tab");
      assert(await active(".confirm-actions .danger-solid"));
      await p
        .locator(".confirm-body")
        .evaluate((e) => (e.scrollTop = e.scrollHeight));
      await p.locator(".confirm-actions .danger-solid").evaluate((e) => {
        e.click();
        e.click();
      });
      await visible(
        ".confirm-error",
        ".confirm-actions .primary",
        ".confirm-actions .outline",
      );
      await click(".confirm-actions .primary");
      await visible(".confirm-actions .danger-solid");
      assert.deepEqual(
        await p.evaluate(() =>
          window.events.filter((v) => v.startsWith("confirm_")),
        ),
        ["confirm_preview", "confirm_commit", "confirm_preview"],
      );
      await p.keyboard.press("Escape");
      await p.waitForTimeout(75);
      assert(await active(".cleanbar button"));
      console.log("Workspace", w, h, n, "OK");
    }
    for (const [w, h] of [
      [840, 570],
      [1140, 760],
    ]) {
      await resize(w, h);
      await load();
      await visible(
        "[data-start-disks]",
        ".disk-grid label:first-child",
        ".disk-grid label:last-child",
        ".rail-tools .panel-link",
        ".rail-tools button:last-child",
      );
      assert.equal(await p.locator(".wu-rail").evaluate(el => el.scrollHeight <= el.clientHeight), true);
      assert.equal(await p.locator("[aria-current=page]").innerText(), "文件盘点");
      await p.locator(".disk-grid input").last().focus();
      for (const selector of [".inv-docker input", "[data-settings]", "[data-settings] + button"]) {
        await p.keyboard.press("Tab");
        assert(await active(selector), selector);
        await visible(selector);
      }
      await click("[data-start-disks]");
      await visible(".disk-scan [role=alert]", ".disk-scan .wu-feedback button");
      for (const [section, target] of [
        ["history", ".page-empty"],
        ["processes", "[data-read-processes]"],
        ["report", "main > header button"],
        ["tasks", ".task-feedback button"],
      ]) {
        await click("[data-" + section + "]");
        await visible("main h1", target);
        assert.equal(await p.evaluate(() => window.scrollY), 0);
        assert.equal(await p.locator("[aria-current=page]").count(), 1);
      }
      await click("[data-access]");
      await click(".settings-tabs button:nth-child(2)");
      await visible('[aria-label="默认 AI"]', "[data-model-settings]");
      await click(".wu-panel .wu-link");
      await p.locator("dialog[open]").evaluate(el => el.scrollTop = el.scrollHeight);
      await visible("dialog[open] .wu-dialog-close");
      await p.keyboard.press("Escape");
      await click("[data-model-settings]");
      await visible("dialog[open] .wu-dialog-close", ".model-actions .ms-primary");
      await p.keyboard.press("Escape");
      await click("[data-cleanup]");
      await click("[data-tool-cache]");
      await visible(".cache-hint button");
      await click(".cache-hint button");
      await visible("[data-start-disks]");
      const protection = p.locator(".inv-protection");
      await protection.hover();
      assert.equal(await protection.evaluate(el => getComputedStyle(el).backgroundColor), "rgb(69, 50, 96)");
      await click(".inv-protection");
      // Wait beyond QuickPlan's automatic preview delay before checking the actual destination.
      await p.waitForTimeout(400);
      await visible("[data-rules-title]");
      assert(await active("[data-rules-title]"));
      await load();
      await click("[data-cleanup]");
      await click(".clean-view .inv-tabs button:last-child");
      await p.waitForTimeout(400);
      assert.equal(await p.locator(".clean-view .inv-tabs button:last-child").getAttribute("aria-pressed"), "true");
      await click(".clean-view .inv-tabs button:first-child");
      await click("[data-quick-preview]");
      await visible(".actions .plan-result", "[data-quick-preview]");
      await click("[data-monitor]");
      await click(".archive button:last-child");
      await click(".archive .primary");
      await visible(
        ".history-feedback",
        "[data-review]",
        ".archive button:last-child",
      );
      await click("[data-access]");
      await click(".settings-tabs button:nth-child(2)");
      let a = p.locator('select[aria-label="工单审核"]');
      await a.evaluate((e) => e.scrollIntoView({ block: "center" }));
      await a.selectOption("0");
      let f = '[data-purpose-feedback="ticket_review"]';
      await visible(f, f + " button");
      for (const key of ["F1", "Alt+Home", "click"]) {
        if (key === "click") await click(".wu-rail .panel-link");
        else await p.keyboard.press(key);
        await p.waitForSelector("dialog[open]");
        await p.keyboard.press("Escape");
        await p.waitForTimeout(80);
        assert.equal(await p.locator("dialog[open]").count(), 0);
        await visible(f, f + " button");
      }
      await click(f + " button");
      assert.match(await p.locator(f).innerText(), /当前设置/);
      await load("many");
      await visible(
        ".inventory-feedback",
        ".inventory-feedback button",
        ".reminder-row:first-child button",
        ".reminder-row:last-child button",
      );
      console.log("Main", w, h, "OK");
    }
    await resize(840,570);
    await load();
    await p.evaluate(() => {
      const base = window.__TAURI_INTERNALS__.invoke;
      window.calls = [];
      window.__TAURI_INTERNALS__.invoke = async (op, args = {}) => {
        window.calls.push([op,args]);
        if (op === "worktree_manager" && args.action === "summary") return { pending: 6 };
        if (op === "scan_choices" && !window.allowList) throw "目录读取失败";
        if (op === "scan_choices") return [{id:[1],label:"D:/Studio"}];
        if (op === "model_settings_impact") return true;
        if (op === "model_settings_update") return { revision:2, preference:args.edit.preference, invalid:false };
        return base(op,args);
      };
    });
    await click("[data-exclude-private]");
    assert.equal(await p.evaluate(() => window.calls.some(([op]) => op === "pick_scan")), false);
    assert.match(await p.locator("[data-start-disks]").innerText(),/扫描 C 盘/);
    await p.locator(".disk-grid input").nth(1).check();
    assert.match(await p.locator("[data-start-disks]").innerText(),/2 个磁盘/);
    await click("[data-settings]");
    const retry = p.getByRole("button",{name:"重新读取目录"});
    await retry.waitFor();
    await click(".disk-scan details summary:has-text('扫描预设')");
    await click(".disk-scan details button:has-text('刷新')");
    await retry.waitFor();
    await p.evaluate(() => {window.allowList = true;});
    await retry.click();
    await p.locator("[data-extra-choice]").check();
    assert.equal(await retry.count(),0);
    assert.match(await p.locator("[data-start-disks]").innerText(),/扫描已选范围/);
    await p.locator(".disk-scan select").first().selectOption("models");
    await click(".disk-scan details summary:has-text('扫描预设')");
    assert.match(await p.locator(".disk-actions h2").first().innerText(),/跨盘模型库/);
    await click("button:has-text('返回磁盘扫描')");
    await click("[data-cleanup]");
    await click(".inv-tabs button:has-text('最近产生')");
    await click("[data-tool-cache]");
    await click(".cache-hint button");
    await click("[data-back-cleanup]");
    assert.match(await p.locator(".inv-tabs [aria-pressed=true]").innerText(),/最近产生/);
    assert(await active(".cache-hint button"));
    await click(".protect button");
    assert.equal(await p.locator(".inv-protection").getAttribute("aria-current"),"page");
    assert.equal(await p.locator("[data-quick-preview]:visible").count(),0);
    await click(".inv-protection");
    assert.equal(await p.locator("[data-back-cleanup]").count(),0);
    assert.equal(await p.locator("main h1").innerText(),"保护清单");
    await p.locator(".inv-protection").focus();
    await p.keyboard.press("Control+Shift+e");
    assert(await active(".settings-tabs button:first-child"));
    await p.keyboard.press("Escape");
    assert(await active(".inv-protection"));
    await click("[data-access]");
    for(let i=1;i<=4;i++){
      await click(".settings-tabs button:nth-child("+i+")");
      await click(".device-foot");
      assert(await active(".settings-tabs button:nth-child(3)"));
    }
    await click(".settings-tabs button:nth-child(2)");
    const ai = p.locator("select[aria-label='默认 AI']");
    await ai.selectOption("0");
    await visible(".model-change[open] [data-confirm-change]");
    await p.keyboard.press("Escape");
    assert.equal(await p.evaluate(()=>window.calls.some(([op])=>op==="model_settings_update")),false);
    await ai.selectOption("0");
    await click("[data-confirm-change]");
    assert.equal(await p.evaluate(()=>window.calls.filter(([op,a])=>op==="model_settings_update" && a.acknowledged).length),1);
    await p.keyboard.press("Alt+Home");
    await visible("[data-workspace-pending]");
    assert.match(await p.locator("[data-workspace-pending]").innerText(),/6 项待确认/);
    await click("[data-workspace-pending]");
    assert(await p.evaluate(()=>window.calls.some(([op,a])=>op==="worktree_manager" && a.action==="window" && a.values[0]==="pending")));
    await p.evaluate(() => {
      const base = window.__TAURI_INTERNALS__.invoke;
      window.__TAURI_INTERNALS__.invoke = async (op, args = {}) => {
        if (op === "worktree_manager" && args.action === "summary") {
          if (!window.resolved) throw "unavailable";
          return {pending:0};
        }
        return base(op,args);
      };
      window.dispatchEvent(new Event("focus"));
    });
    await p.locator(".workspace-queue").filter({hasText:"尚未核对"}).waitFor();
    assert.doesNotMatch(await p.locator("[data-workspace-pending]").innerText(),/0 项/);
    await p.evaluate(()=>{window.resolved = true;});
    await click(".workspace-queue button:has-text('重试')");
    await p.locator("[data-workspace-pending]").filter({hasText:"0 项"}).waitFor();
    await load("tree&tab=pending");
    assert(await active(".tabs [aria-pressed=true]"));
    assert.match(await p.locator(".tabs [aria-pressed=true]").innerText(),/需要你确认/);
    console.log("Navigation, exclusions, retry, AI cancellation and pending handoff OK");
    console.log("Bounds & occlusion checks", checks);
    await p.emulateMedia({ reducedMotion: "reduce" });
    await p.clock.install();
    await resize(720, 500);
    await load("tree");
    await click(".head-actions button:has-text('重新扫描')");
    const toast = p.locator(".notice-toast");
    await toast.waitFor();
    assert.equal(
      await toast.evaluate((e) => getComputedStyle(e).animationName),
      "none",
    );
    await p.evaluate(() => window.dispatchEvent(new Event("blur")));
    await p.clock.fastForward(7000);
    assert(await toast.isVisible());
    await p.evaluate(() => window.dispatchEvent(new Event("focus")));
    await p.clock.fastForward(1500);
    assert(await toast.isVisible());
    await toast.hover();
    await p.clock.fastForward(6500);
    assert(await toast.isVisible());
    await toast.locator("button").focus();
    await p.mouse.move(70, 50);
    await p.clock.fastForward(6500);
    assert(await toast.isVisible());
    await p.locator(".head-actions button:has-text('重新扫描')").first().focus();
    await p.clock.fastForward(6500);
    assert(!(await toast.isVisible()));
    console.log("Reduced motion, blur/focus, hover and keyboard timeout OK");
    assert.deepEqual(errors, []);
  } finally {
    await b.close();
  }
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
