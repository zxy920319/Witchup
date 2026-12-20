# Witchup

Witchup Desktop is a Windows desktop project for monitoring local services, understanding storage use and coordinating explicitly delegated tasks.

## Project status

The [Windows x64 desktop](desktop/README.md) has a signed, per-user [local release candidate](desktop/local-release.md). Public distribution is pending. The [validation suite](validation/README.md) contains isolated architecture experiments.

A [Windows installer rehearsal](desktop/installer/README.md) is available for testing.

## Design goals

- Keep local monitoring and storage tools usable without an AI provider.
- Distinguish observed activity from tasks the user asks Witchup to run.
- Keep model configuration, execution permissions and local data under user control.
