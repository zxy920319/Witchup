// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { it, expect, vi, beforeEach } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import ModelSettings from "../src/ModelSettings.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const profile = {
  protocol: "open_ai_compatible",
  model: "model-1",
  endpoint: "https://model.invalid/v1",
  credential: "protected_slot",
  timeout_seconds: 40,
};
const empty = { revision: 0, preference: null };
beforeEach(() => {
  call.mockReset();
});
it("reads on demand and saves only typed preferences for the selected purpose", async () => {
  call
    .mockResolvedValueOnce(empty)
    .mockResolvedValueOnce({ revision: 1, preference: profile })
    .mockResolvedValueOnce(empty);
  const v = mount(ModelSettings);
  expect(call).not.toHaveBeenCalled();
  await v.get("[data-model-settings]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("model_settings_read", {
    purpose: "explain",
  });
  for (const [name, value] of Object.entries({
    protocol: profile.protocol,
    model: profile.model,
    endpoint: profile.endpoint,
    credential: profile.credential,
    timeout: 40,
  })) {
    await v.get("[data-" + name + "]").setValue(value);
  }
  await v.get("[data-save-profile]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("model_settings_update", {
    purpose: "explain",
    expected: 0,
    edit: { action: "save", preference: profile },
  });
  expect(v.text()).toContain("尚未验证连接");
  await v.get("[data-purpose]").setValue("ticket_review");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("model_settings_read", {
    purpose: "ticket_review",
  });
  expect((v.get("[data-endpoint]").element as HTMLInputElement).value).toBe("");
  expect(v.find("[data-clear-profile]").exists()).toBe(false);
  expect(call).toHaveBeenCalledTimes(3);
  v.unmount();
});
it("rejects inline secrets before IPC and never echoes host errors or retries a write", async () => {
  call
    .mockResolvedValueOnce({ revision: 4, preference: profile })
    .mockRejectedValueOnce("sensitive diagnostic");
  const v = mount(ModelSettings);
  await v.get("[data-model-settings]").trigger("click");
  await flushPromises();
  await v.get("[data-endpoint]").setValue("https://a:b@model.invalid");
  await v.get("[data-save-profile]").trigger("click");
  expect(call).toHaveBeenCalledTimes(1);
  await v.get("[data-clear-profile]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("model_settings_update", {
    purpose: "explain",
    expected: 4,
    edit: { action: "clear" },
  });
  expect(v.text()).toContain("未确认更改");
  expect(v.text()).not.toContain("sensitive diagnostic");
  expect(call).toHaveBeenCalledTimes(2);
  v.unmount();
});
