# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Windows users of WuMode who monitor local storage, model files and services, and who explicitly choose an AI for local analysis and ticket review. Model connection settings are configured locally, usually for a personal or single-workstation setup.

## Product Purpose

WuMode makes local system activity, storage and delegated work visible and keeps sensitive actions under explicit user control. Model settings let a person choose, per purpose, which local runtime, compatible API service or installed command-line tool should answer. Success is a clear, local-first configuration flow that does not hide what will change or where content may go.

## Positioning

A local-first Windows desktop workbench: it combines read-only local evidence with explicit, reversible configuration choices. Model settings are stored locally and never imply that a connection, credential or data flow has been verified.

## Operating Context

The Vue 3 interface runs inside the Windows desktop WebView. The settings page is in Chinese and separates the default model from the “本机分析” and “工单审核” purposes. A default choice can be overridden per purpose. Local presets use Ollama on port 11434, llama.cpp on 8080 and LM Studio on 1234. Other HTTP endpoints require HTTPS, or HTTP on a loopback host. Command-line choices (Codex, DeepSeek Harness, Antigravity, Grok and CodeBuddy) use the installed tool's own login and are managed from the command-line tools dialog.

## Capabilities and Constraints

- Saving replaces only the selected purpose's own configuration; clearing a purpose override returns it to the default model.
- Saving stores a local preference. It does not test the service or prove that a connection works.
- Endpoints are canonical and limited to supported paths. Inline secrets are rejected; a protected credential slot is a separate opt-in and only works with HTTPS.
- The model configuration flow must preserve revision-checked writes, timeout handling and lost-reply recovery.
- Command-line preferences cannot be rewritten as HTTP preferences from this component.
- Existing Windows credentials remain managed by Windows Credential Manager.

## Brand Commitments

The product name is WuMode. The desktop interface uses a deep purple navigation rail, a restrained purple accent, light work surfaces, system UI type and the existing Lucide icon language. The tone is calm, direct and Chinese-first.

## Evidence on Hand

- `desktop/README.md` documents local monitoring, inventory and model boundaries.
- `desktop/ui/src/AiPage.vue` contains the existing model dialog and AI settings page.
- `desktop/ui/src/ModelSettings.vue` contains the existing model editor.
- `desktop/core/src/model_settings.rs` contains validation, persistence and revision rules.
- `desktop/ui/tests/model-settings.test.ts` covers the safety-critical write behavior.

## Product Principles

1. Local first: configuration stays on this computer, and content flow is never implied to be safe without user confirmation.
2. Explicit scope: every action names the purpose it changes.
3. Calm control: primary actions are obvious, destructive actions are separated, and no status is conveyed by color alone.
4. Truthful states: unverified connections, saved revisions, invalid stored data and command-line-managed choices are distinguishable.

## Accessibility & Inclusion

Controls keep visible labels, keyboard focus and semantic form elements. Validation is not announced before interaction. The interface respects reduced-motion preferences.
