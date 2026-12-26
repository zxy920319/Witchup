// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import AssistantLink from "../src/AssistantLink.vue";
import AiPage from "../src/AiPage.vue";
let deviceOnly = true;
const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (op: string, ...args: unknown[]) =>
    op === "model_settings_impact" ? Promise.resolve(false) :
    deviceOnly && op === "model_settings_read"
      ? Promise.resolve({ preference: { model: "Qwen" } })
      : invoke(op, ...args),
}));
it.each([
  ["RPC_PIN_MISSING", "更新 WuMode"],
  ["CLIENT_NOT_FOUND", "未找到任务 Client"],
  ["CLIENT_HASH_MISMATCH", "版本不匹配"],
  ["CLIENT_SIGNATURE_INVALID", "签名未通过验证"],
  ["CLIENT_CHECK_FAILED", "文件访问权限"],
])("explains %s without initiating pairing", async (check, hint) => {
  const v = mount(AssistantLink, { props: { check } });
  await flushPromises();
  expect(v.text()).toContain(hint);
  expect(v.text()).not.toContain("连接这台电脑");
  v.unmount();
});
it("keeps live Hub projects visible when the receiver fails without enabling actions", async () => {
  invoke.mockReset().mockResolvedValueOnce({
    projects: 5, origin: "https://hub.test", model: "fixture", development: "demo",
  });
  const v = mount(AssistantLink, { props: { check: "RPC_PIN_MISSING" } });
  await flushPromises();
  expect(invoke).toHaveBeenCalledExactlyOnceWith("assistant_connection", {
    start: null, forget: null, open: false,
  });
  expect(v.text()).toContain("Hub 已连接");
  expect(v.text()).toContain("5 个项目");
  expect(v.text()).toContain("暂不能接收任务");
  expect(v.text()).not.toMatch(/暂停新任务|关闭手机开发授权|忘记本机连接/);
  v.unmount();
});
it("requires a local action to enable development independent of the review model", async () => {
  const link = { projects: 1, device: "fixture", phase: "online", model: "" };
  invoke.mockReset().mockResolvedValueOnce(link)
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce({ ...link, development: "demo.git" })
    .mockResolvedValueOnce(null).mockResolvedValueOnce(link);
  const v = mount(AssistantLink, { props: { check: "verified" } });
  await flushPromises();
  expect(invoke).toHaveBeenCalledTimes(1);
  await v.get("select").setValue("grok");
  for (const [label, enable] of [["选择开发仓库", true], ["关闭手机开发授权", false]] as const) {
    await v.findAll("button").find(b => b.text() === label)!.trigger("click");
    await flushPromises();
    expect(invoke).toHaveBeenCalledWith("mobile_development", {device:"fixture",enable,agent:"grok"});
    expect(v.text().includes("demo.git")).toBe(enable);
  }
  v.unmount();
});
it.each([
  ["repository", "Git 仓库根目录"],
  ["branch", "远程跟踪分支"],
  ["access", "项目执行权限"],
  ["tool_login", "工具登录"],
  ["private diagnostic", "重新检查设备连接"],
])("shows a scoped development error for %s without granting or retrying", async (code, hint) => {
  deviceOnly = true;
  const link = { projects: 1, device: "fixture", phase: "online", model: "" };
  invoke.mockReset().mockResolvedValueOnce(link).mockRejectedValueOnce(code);
  const v = mount(AssistantLink, { props: { check: "verified" } });
  await flushPromises();
  await v.findAll("button").find(b => b.text() === "选择开发仓库")!.trigger("click");
  await flushPromises();
  expect(v.text()).toContain(hint);
  expect(v.text()).not.toMatch(/private diagnostic|关闭手机开发授权/);
  expect(invoke).toHaveBeenCalledTimes(2);
  v.unmount();
});
it("offers an explicit project link and requires a second confirmation to relink", async () => {
  deviceOnly = true;
  const link = { projects: 1, device: "fixture", phase: "online", model: "" };
  const project = "11111111-1111-4111-8111-111111111111";
  const choice = Array.from({ length: 16 }, (_, i) => i + 1);
  invoke
    .mockReset()
    .mockResolvedValueOnce(link)
    .mockResolvedValueOnce({
      choice,
      link: {
        status: "candidates",
        next: "wumode init --project-id <uuid>",
        candidates: [
          {
            project_id: project,
            origin: "https://hub.test",
            repository: "example/demo",
          },
        ],
      },
    })
    .mockResolvedValueOnce({
      status: "binding_exists",
      project_id: "22222222-2222-4222-8222-222222222222",
      next: "wumode init --project-id 11111111-1111-4111-8111-111111111111 --relink",
    })
    .mockResolvedValueOnce({
      status: "ready",
      project_id: project,
      slug: "demo",
      next: "wumode next",
    });
  const v = mount(AssistantLink, { props: { check: "verified" } });
  await flushPromises();
  await v.get("[data-link-project]").trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenCalledWith("link_project_choose");
  const select = v.get('select[aria-label="选择 Hub 项目"]');
  await select.setValue(project);
  await v
    .findAll("button")
    .find((b) => b.text() === "关联此目录")!
    .trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith("link_project_apply", {
    choice,
    projectId: project,
    relink: false,
  });
  expect(v.text()).toContain("确认改绑");
  expect(v.text()).toContain("已绑定另一个 Hub 项目");
  await v
    .findAll("button")
    .find((b) => b.text() === "确认改绑")!
    .trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith("link_project_apply", {
    choice,
    projectId: project,
    relink: true,
  });
  expect(v.text()).toContain("已把此目录关联到 demo");
  v.unmount();
});
it("distinguishes a live pairing awaiting registration from a first connection", async () => {
  invoke.mockResolvedValueOnce({
    projects: 0,
    phase: "recovering",
    code: "fixture",
  });
  const v = mount(AssistantLink, { props: { check: "verified" } });
  await flushPromises();
  expect(v.text()).toContain("正在恢复任务接收");
  expect(v.text()).not.toContain("打开 Hub 核对");
  expect(v.text()).not.toContain("fixture");
  v.unmount();
});
it("discovers a single Hub but waits for its confirmation", async () => {
  const url =
    "https://example.test/app/#board?project=00000000-0000-0000-0000-000000000001";
  invoke
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce([url])
    .mockResolvedValueOnce({
      projects: 0,
      origin: "https://example.test",
      code: "fixture",
    });
  const v = mount(AssistantLink, { props: { check: "verified" } });
  await flushPromises();
  expect(v.find("input").exists()).toBe(false);
  await v.get(".primary").trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith("assistant_connection", {
    start: null,
    open: true,
    forget: null,
  });
  expect(invoke).toHaveBeenCalledWith("assistant_connection", {
    start: url,
    open: false,
    forget: null,
  });
  expect(v.text()).toContain("fixture");
  expect(v.text()).toContain("打开 Hub 核对");
  expect(v.text()).toContain("Qwen");
  expect(v.text()).not.toContain("可以接收任务");
  v.unmount();
});
it("reopens the same pending connection after browser launch failure", async () => {
  const url =
    "https://hub.test/app/#board?project=00000000-0000-0000-0000-000000000001";
  const pending = {
    projects: 0,
    origin: "https://hub.test",
    code: "1234",
    phase: "checking",
  };
  invoke
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce([url])
    .mockResolvedValueOnce(pending)
    .mockRejectedValueOnce(new Error())
    .mockResolvedValueOnce(pending);
  const v = mount(AssistantLink, { props: { check: "verified" } });
  await flushPromises();
  await v.get(".primary").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("未能打开浏览器");
  expect(v.text()).toContain("1234");
  await v.get(".primary").trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith("assistant_connection", {
    start: null,
    forget: null,
    open: true,
  });
  expect(v.find('[role="alert"]').exists()).toBe(false);
  v.unmount();
});
it("never guesses between two workspaces", async () => {
  invoke
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce(["https://a.test/", "https://b.test/"]);
  const v = mount(AssistantLink, { props: { check: "verified" } });
  await flushPromises();
  await v.get(".primary").trigger("click");
  await flushPromises();
  expect(v.findAll("option")).toHaveLength(3);
  expect(invoke).toHaveBeenLastCalledWith("assistant_boards");
  v.unmount();
});
it("uses the current revision when selecting a saved model for review", async () => {
  deviceOnly = false;
  const preference = {
    model: "local",
    endpoint: "http://127.0.0.1:8080/v1",
    credential: "anonymous",
  };
  invoke.mockImplementation(async (op: string) =>
    op === "ai_catalog" ? [preference] :
      op === "model_settings_update" ? { revision: 4, preference } : { revision: 3, preference: null },
  );
  const v = mount(AiPage);
  await flushPromises();
  await v.get('[aria-label="工单审核"]').setValue("0");
  await flushPromises();
  expect(invoke).toHaveBeenCalledWith("model_settings_update", {
    purpose: "ticket_review",
    expected: 3,
    edit: { action: "save", preference },
  });
  const feedback = v.get('[data-purpose-feedback="ticket_review"]').text();
  expect(v.get(".model-lead").text()).toContain("更改配置可能使未完成的结果失效");
  expect(feedback).toContain("尚未验证连接");
  v.unmount();
});

it("offers verified native Codex as a real default without changing anything on discovery", async () => {
  deviceOnly = false;
  invoke
    .mockReset()
    .mockImplementation(async (op: string) =>
      op === "codex_available"
        ? true
        : op === "ai_catalog"
          ? []
          : { revision: 7, preference: null },
    );
  const v = mount(AiPage);
  await flushPromises();
  expect(invoke.mock.calls.some(([op]) => op === "model_settings_update")).toBe(
    false,
  );
  await v.get('[aria-label="将本机 Codex 设为默认 AI"]').setValue(true);
  await flushPromises();
  expect(invoke).toHaveBeenCalledWith("model_settings_update", {
    purpose: "default",
    expected: 7,
    edit: {
      action: "save",
      preference: {
        protocol: "codex",
        endpoint: "codex://local",
        model: "Codex (OpenAI)",
        credential: "anonymous",
        timeout_seconds: 90,
      },
    },
  });
  expect(v.get('[aria-label="工单审核"]').text()).toContain("Codex (OpenAI)");
  v.unmount();
});

it("shows inherited DSH and separate Antigravity consent without launching a model", async () => {
  deviceOnly = false;
  const profiles: Record<string, unknown> = {
    default: { protocol: "dsh", model: "DeepSeek Harness (DeepSeek)", credential: "anonymous", endpoint: "dsh://local" },
    ticket_review: { protocol: "agy", model: "Antigravity (Google)", credential: "anonymous", endpoint: "agy://local" },
  };
  invoke.mockReset().mockImplementation(async (op: string, args) => {
    if (op === "model_settings_read") return { revision: 1, preference: profiles[args.purpose] ?? null };
    if (op === "ai_catalog") return [];
    return op === "agy_available" || op === "dsh_available";
  });
  const v = mount(AiPage);
  await flushPromises();
  const explain = v.get('[data-purpose="explain"]').text();
  const review = v.get('[data-purpose="ticket_review"]').text();
  expect(explain).toContain("deepseek-flash");
  expect(explain).toContain("不自动切换 API Key");
  expect(review).toContain("Google");
  expect(review).toContain("在 Hub 确认后发送");
  expect(review).not.toContain("DeepSeek");
  expect(invoke.mock.calls.every(([op]) =>
    op.endsWith("_available") || ["ai_catalog", "model_settings_read"].includes(op),
  )).toBe(true);
  v.unmount();
});

it("shows only matching per-purpose call history and hides it if the tool becomes unavailable", async () => {
  deviceOnly = false;
  let installed = true;
  const last = {
    protocol: "agy", version: "1.5.26", model: null, recorded_at: 1700000000,
    revision: 3, outcome: "success",
  };
  invoke.mockReset().mockImplementation(async (op: string, args) => {
    if (op === "model_settings_read") {
      if (args.purpose === "default")
        return { revision: 3, preference: { protocol: "agy", model: "Antigravity (Google)", credential: "anonymous", endpoint: "agy://local" } };
      return { revision: 0, preference: null, last_call: args.purpose === "explain" ? last : { ...last, revision: 2 } };
    }
    if (op === "ai_catalog") return [];
    return op === "agy_available" && installed;
  });
  const v = mount(AiPage);
  await flushPromises();
  const history = v.get('[data-last-call="explain"]').text();
  expect(history).toContain("上次调用成功");
  expect(history).toContain("CLI 1.5.26");
  expect(history).toContain("具体型号未上报");
  expect(v.find('[data-last-call="ticket_review"]').exists()).toBe(false);
  installed = false;
  await v.findAll("button").find((b) => b.text() === "重新检查")!.trigger("click");
  await flushPromises();
  expect(v.find("[data-last-call]").exists()).toBe(false);
  v.unmount();
});

it("shows a sanitized review failure separately from the Hub connection", async () => {
  deviceOnly = true;
  invoke.mockReset().mockResolvedValue({
    projects: 1,
    device: "fixture",
    phase: "online",
    model: "API · CLI · DeepSeek Harness (DeepSeek) · deepseek-flash",
    reviewProblem: "login",
  });
  const v = mount(AssistantLink, { props: { check: "verified" } });
  await flushPromises();
  expect(v.text()).toContain("这台电脑可以接收任务");
  expect(v.text()).toContain("请在所选命令行工具中重新登录");
  v.unmount();
});

it("offers DeepSeek Harness as a selectable default like Codex", async () => {
  deviceOnly = false;
  invoke
    .mockReset()
    .mockImplementation(async (op: string) =>
      op === "dsh_available"
        ? true
        : op === "ai_catalog"
          ? []
          : { revision: 7, preference: null },
    );
  const v = mount(AiPage);
  await flushPromises();
  await v
    .get('[aria-label="将本机 DeepSeek Harness 设为默认 AI"]')
    .setValue(true);
  await flushPromises();
  expect(invoke).toHaveBeenCalledWith("model_settings_update", {
    purpose: "default",
    expected: 7,
    edit: {
      action: "save",
      preference: {
        protocol: "dsh",
        endpoint: "dsh://local",
        model: "DeepSeek Harness (DeepSeek)",
        credential: "anonymous",
        timeout_seconds: 90,
      },
    },
  });
  expect(v.get('[aria-label="工单审核"]').text()).toContain(
    "DeepSeek Harness (DeepSeek)",
  );
  v.unmount();
});

it("offers Antigravity as a selectable default like Codex", async () => {
  deviceOnly = false;
  invoke
    .mockReset()
    .mockImplementation(async (op: string) =>
      op === "agy_available"
        ? true
        : op === "ai_catalog"
          ? []
          : { revision: 8, preference: null },
    );
  const v = mount(AiPage);
  await flushPromises();
  await v
    .get('[aria-label="将本机 Antigravity 设为默认 AI"]')
    .setValue(true);
  await flushPromises();
  expect(invoke).toHaveBeenCalledWith("model_settings_update", {
    purpose: "default",
    expected: 8,
    edit: {
      action: "save",
      preference: {
        protocol: "agy",
        endpoint: "agy://local",
        model: "Antigravity (Google)",
        credential: "anonymous",
        timeout_seconds: 90,
      },
    },
  });
  expect(v.get('[aria-label="工单审核"]').text()).toContain(
    "Antigravity (Google)",
  );
  v.unmount();
});

it("offers Grok as a selectable default like Codex", async () => {
  deviceOnly = false;
  invoke
    .mockReset()
    .mockImplementation(async (op: string) =>
      op === "grok_available"
        ? true
        : op === "ai_catalog"
          ? []
          : { revision: 8, preference: null },
    );
  const v = mount(AiPage);
  await flushPromises();
  await v.get('[aria-label="将本机 Grok 设为默认 AI"]').setValue(true);
  await flushPromises();
  expect(invoke).toHaveBeenCalledWith("model_settings_update", {
    purpose: "default",
    expected: 8,
    edit: {
      action: "save",
      preference: {
        protocol: "grok",
        endpoint: "grok://local",
        model: "Grok (xAI)",
        credential: "anonymous",
        timeout_seconds: 90,
      },
    },
  });
  expect(v.get('[aria-label="工单审核"]').text()).toContain("Grok (xAI)");
  v.unmount();
});

it("offers CodeBuddy as a selectable default like Codex", async () => {
  deviceOnly = false;
  invoke
    .mockReset()
    .mockImplementation(async (op: string) =>
      op === "codebuddy_available"
        ? true
        : op === "ai_catalog"
          ? []
          : { revision: 9, preference: null },
    );
  const v = mount(AiPage);
  await flushPromises();
  await v.get('[aria-label="将本机 CodeBuddy 设为默认 AI"]').setValue(true);
  await flushPromises();
  expect(invoke).toHaveBeenCalledWith("model_settings_update", {
    purpose: "default",
    expected: 9,
    edit: {
      action: "save",
      preference: {
        protocol: "codebuddy",
        endpoint: "codebuddy://local",
        model: "CodeBuddy (Tencent)",
        credential: "anonymous",
        timeout_seconds: 90,
      },
    },
  });
  expect(v.get('[aria-label="工单审核"]').text()).toContain("CodeBuddy (Tencent)");
  v.unmount();
});

it("does not offer pairing when the Hub cannot be reached", async () => {
  invoke.mockResolvedValueOnce({
    projects: 0,
    phase: "unavailable",
    code: "fixture",
  });
  const v = mount(AssistantLink, { props: { check: "verified" } });
  await flushPromises();
  expect(v.text()).toContain("恢复后会自动重试");
  expect(v.text()).not.toContain("打开 Hub 核对");
  expect(v.text()).not.toContain("fixture");
  v.unmount();
});

it("keeps an uncertain model save local to its purpose and reads back without rewriting", async () => {
  deviceOnly = false;
  invoke.mockReset().mockImplementation(async (op: string) => {
    if (op === "ai_catalog") return [{ model: "local", endpoint: "http://127.0.0.1:8080/v1", credential: "anonymous" }];
    if (op === "model_settings_update") return new Promise(() => {});
    if (op === "model_settings_read") return { revision: 3, preference: null, invalid: false };
    return false;
  });
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const v = mount(AiPage);
  try {
    await flushPromises();
    const select = v.get('[aria-label="工单审核"]');
    await select.setValue("0");
    await flushPromises();
    const result = '[data-purpose-feedback="ticket_review"]';
    expect(v.get(result).text()).toContain("正在保存");
    await vi.advanceTimersByTimeAsync(6100);
    expect(v.get(result).text()).toContain("尚未确认");
    expect(select.attributes("disabled")).toBeDefined();
    await v.get(result + " button").trigger("click");
    await flushPromises();
    expect(v.get(result).text()).toContain("当前设置");
    expect(select.attributes("disabled")).toBeUndefined();
    expect(invoke.mock.calls.filter(([op]) => op === "model_settings_update")).toHaveLength(1);
    expect(invoke).toHaveBeenLastCalledWith("model_settings_read", { purpose: "ticket_review" });
  } finally {
    v.unmount();
    vi.useRealTimers();
  }
});

it("keeps an uncertain removal beside the model and only reads the catalog on retry", async () => {
  deviceOnly = false;
  const model = { model: "offline-model", endpoint: "http://127.0.0.1:8080/v1", credential: "anonymous" };
  let writes = 0;
  invoke.mockReset().mockImplementation(async (op: string, args: any) => {
    if (op === "ai_catalog") {
      if (args.remove) {
        writes++;
        throw new Error("offline");
      }
      return [model];
    }
    if (op === "model_settings_read") return { revision: 3, preference: null, invalid: false };
    return false;
  });
  const v = mount(AiPage);
  await flushPromises();
  const button = v.findAll("button").find(b => b.text() === "移除")!;
  await button.trigger("click");
  await flushPromises();
  expect(v.get(".removal-error").text()).toContain("尚未确认");
  expect(button.attributes("disabled")).toBeDefined();
  await v.get(".removal-error button").trigger("click");
  await flushPromises();
  expect(writes).toBe(1);
  expect(v.find(".removal-error").exists()).toBe(false);
  v.unmount();
});
