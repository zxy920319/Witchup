# Witchup

Witchup Desktop is a Windows desktop project for monitoring local services, understanding storage use and coordinating explicitly delegated tasks.

## Project status

The [development preview](desktop/README.md) supports local, read-only inventory on Windows x64. The [validation suite](validation/README.md) contains isolated architecture experiments. A [Windows installer rehearsal](desktop/installer/README.md) is available for testing. No signed release is published.

## Design goals

- Keep local monitoring and storage tools usable without an AI provider.
- Distinguish observed activity from tasks the user asks Witchup to run.
- Keep model configuration, execution permissions and local data under user control.
