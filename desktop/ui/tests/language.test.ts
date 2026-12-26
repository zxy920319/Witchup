// @vitest-environment jsdom
import { tr, displayMessage } from "../src/messages";
import { shallowMount } from "@vue/test-utils";
import { afterEach, expect, it, vi } from "vitest";
import { nextTick } from "vue";
import AccessSettings from "../src/AccessSettings.vue";
import WorkspaceOverview from "../src/WorkspaceOverview.vue";
import { languageKey, syncLanguage, locale, setLanguage, ui } from "../src/i18n";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => ({})) }));

afterEach(() => {
  vi.restoreAllMocks();
  setLanguage("zh-CN");
  localStorage.clear();
});

it("switches the open settings and workspace without remounting", async () => {
  const settings = shallowMount(AccessSettings, { props: { startTab: 0 } });
  const workspace = shallowMount(WorkspaceOverview, { props: { active: false } });
  try {
    const select = settings.get("#deck-language");
    expect(settings.get("h1").text()).toBe("设置");
    await select.setValue("en-US");
    expect(settings.get("h1").text()).toBe("Settings");
    expect(settings.get('[aria-pressed="true"]').text()).toBe("General");
    expect(workspace.get("nav").text()).toContain("Recent changes");
    expect(document.documentElement.lang).toBe("en-US");
    expect(localStorage.getItem(languageKey)).toBe("en-US");
    expect(settings.get("#deck-language").element).toBe(select.element);
    await select.setValue("zh-CN");
    expect(workspace.get("nav").text()).toContain("最近变化");
  } finally {
    settings.unmount();
    workspace.unmount();
  }
});

it("keeps complete labels and the same placeholders in both languages", () => {
  const chinese = ui.value;
  setLanguage("en-US");
  for (const key of Object.keys(chinese) as Array<keyof typeof chinese>) {
    const english = ui.value[key];
    expect(english.trim(), key).not.toBe("");
    expect(english, key).not.toMatch(/\p{Script=Han}/u);
    expect(english.match(/\{\w+\}/g)?.sort(), key).toEqual(chinese[key].match(/\{\w+\}/g)?.sort());
  }
  expect(ui.value.back.replace("{page}", ui.value.journal)).toBe(ui.value.backJournal);
  expect(ui.value.refresh.replace("{page}", ui.value.trees)).toBe("Refresh Worktrees");
});

it("restores a preference and follows storage changes without echoing them", () => {
  localStorage.setItem(languageKey, "en-US");
  const stop = syncLanguage();
  try {
    expect(ui.value.settings).toBe("Settings");
    localStorage.setItem(languageKey, "unknown");
    const spy = vi.spyOn(Storage.prototype, "setItem");
    window.dispatchEvent(new StorageEvent("storage", { key: languageKey }));
    expect(locale.value).toBe("zh-CN");
    expect(spy).not.toHaveBeenCalled();
  } finally {
    stop();
  }
});

it("still works with blocked storage and explains the limitation", async () => {
  vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw Error(); });
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw Error(); });
  const stop = syncLanguage();
  const settings = shallowMount(AccessSettings, { props: { startTab: 0 } });
  try {
    expect(locale.value).toBe("zh-CN");
    setLanguage("en-US");
    await nextTick();
    expect(settings.text()).toContain("Could not save your language");
  } finally {
    settings.unmount();
    stop();
  }
});


it("substitutes once and preserves opaque input and unknown messages", () => {
  setLanguage("en-US");
  expect(tr("第 {0} 轮 · {1}", 2, "删除 $& {0}")).toBe("Turn 2 · 删除 $& {0}");
  expect(displayMessage("永久删除这 2 个目录？")).toBe("Permanently delete these 2 directories?");
  expect(displayMessage("D:/测试/{1}")).toBe("D:/测试/{1}");
});

it("keeps all message arguments in the English catalogs", () => {
  const catalogs = import.meta.glob<Record<string, string>>("../src/locales/*.json", { eager: true, import: "default" });
  const slots = (s: string) => (s.match(/\{[\w:]*\}/g) ?? []).sort();
  expect(Object.keys(catalogs).length).toBeGreaterThan(0);
  for (const dict of Object.values(catalogs))
    for (const [source, value] of Object.entries(dict))
      expect(slots(value), source).toEqual(slots(source));
});
