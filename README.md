## PrismGate

[简体中文](./README-CN.md)

PrismGate (formerly ModelBridge) is a desktop model gateway for Grok Build (Cursor). It runs a local service that connects Grok Build IDE and Agents Window (Molten) to custom model APIs and local multi-account gateways, providing native Agent loop adaptation, protocol translation, quota pooling, official model pricing, and request diagnostics.

This repository is an independently maintained fork of [leookun/cursor-byok](https://github.com/leookun/cursor-byok). The original implementation and its contributors remain credited to the upstream project. PrismGate is the name of this fork's desktop application, not a claim of original authorship of the upstream code.

- Repository: [tlkppm/ModelBridge](https://github.com/tlkppm/ModelBridge)
- Release assets: [Releases](https://github.com/tlkppm/ModelBridge/releases)
- Build execution records: [GitHub Actions](https://github.com/tlkppm/ModelBridge/actions)
- Mainland China community: QQ group **Plus/Pro 分享群**, group number `554549065`.
- Source license: [MIT](./LICENSE)

## Scope of this fork

- Rebranded as **PrismGate** with an independently maintained Fabric Kit desktop interface, standalone model configuration storage, and its own release versions.
- Supports both Grok Build IDE and Grok Build Agents Window (Molten), synchronizing Enterprise plan status, separated quota bars, model usage pricing, About details, and update checks through reversible local UI patches (automatically backed up and restored when takeover is disabled).
- Focuses desktop navigation on the overview dashboard (including live provider quota pools and monthly model cost breakdown), call history and request details, Grok Build model and provider connection management, system settings, and a dedicated About page.
- Removes the built-in tutorial and plugin management UI pages from the desktop console while preserving backend compatibility.
- Uses this repository's release feeds and a dedicated public key for automatic-update signature verification.
- Retains the upstream protocol adaptation, provider integration, and local conversation-processing foundation.

This fork is maintained separately from the upstream project. Its releases, changes, and support should be evaluated against this repository rather than the upstream release page. PrismGate is not affiliated with or endorsed by Cursor, xAI, or their developers.

## Core capabilities

- Native Grok Build Agent loop (`RunInference`) and legacy chat (`StreamUnifiedChat`) takeover with HTTP/1.1 + SSE compatibility, preserving user Rules, Plugins, MCP servers, Skills, Subagents, Commands, and Hooks.
- Reusable provider connections and custom models for OpenAI Responses API, OpenAI Chat Completions API, and Anthropic Messages API, with custom headers, model descriptions, and connectivity testing.
- Automatic detection and registration of locally running **Magpie** and **CPAMC (CLIProxyAPI)** gateways, with native provider logos plus automatic online SVG logo completion and local caching (`Lobe Icons` / `models.dev`).
- Cross-gateway quota pool aggregation that merges accounts under the same provider while separating `5h`, `7d`, and `Credits` windows into independent quota bars, synchronized across PrismGate Console, Grok Build IDE, Glass, and Agents Window.
- Dynamic upstream official model pricing synchronized from `models.dev` (with LiteLLM fallback and configurable fallback unit prices) powering both PrismGate Console and Grok Build Personal Usage breakdowns.
- Grok Build About dialog and Check for Updates integration across IDE, Glass, and Agents Window, appending PrismGate runtime and gateway details to copied version info and checking PrismGate updates alongside official updates.
- Dedicated routing for Git commit message generation, image generation and description, local TTS, call log compression, token/cache/latency observability, and signed desktop auto-updates.

Compatibility depends on the Grok Build / Cursor version, the selected provider, the model's capabilities, and the API protocol. Support for a protocol does not guarantee that every provider implements every feature consistently.

## Desktop releases

The release workflow is configured for these targets:

- Windows x86_64.
- Linux x86_64.
- macOS Apple Silicon, using aarch64.
- macOS Intel, using x86_64.

Check this repository's [release assets](https://github.com/tlkppm/ModelBridge/releases) for the packages that have actually been built and published. A source archive, version tag, or workflow file alone is not a completed application package.

The release pipeline builds platform packages into a draft release and publishes the release only after all configured platform jobs succeed. Build progress and failures belong to the [Actions execution records](https://github.com/tlkppm/ModelBridge/actions), not the existence of a tag.

Automatic-update signatures verify update packages against this fork's configured public key. They are separate from Windows executable signing and Apple Developer signing or notarization; an update signature does not establish operating-system signing or notarization.

## Local data and external services

The gateway runs on your machine. Runtime API credentials, standalone model configurations, application settings, cached official pricing, cached logos, UI patch backups, and conversation records are stored locally.

Model requests still send the required conversation context and tool results to the configured provider. Optional features such as official pricing sync, online logo completion, and update checks access their respective public endpoints. Running a local gateway does not make a remote model run offline.

Provider billing and privacy policies remain the provider's responsibility. The open-source application does not include model API credits or guarantee access to official paid services. Keep credentials, private keys, local databases, and unredacted request logs out of public commits and feedback.

## Development

The desktop frontend uses React, TypeScript, Tailwind CSS v4, and Tauri 2. The local service is implemented in Rust and uses SQLite for observability and settings alongside a standalone model configuration file.

The frontend and desktop commands are defined in [`apps/desktop/package.json`](./apps/desktop/package.json). From that directory, `npm run check` runs frontend type checks, static i18n verification, and the production frontend build, while `npm run tauri:build` builds the native desktop application with the current platform's build dependencies.

The Rust workspace is defined in [`Cargo.toml`](./Cargo.toml). Formatting, lint, and test jobs are described in the [CI workflow](./.github/workflows/ci.yml). Platform dependencies, release targets, signing inputs, and publication stages are defined in the [release workflow](./.github/workflows/release.yml).

A successful frontend build is not a native application build. A successful platform build also does not replace runtime testing on that operating system.

## Community and contributions

The QQ group **Plus/Pro 分享群** is a community discussion channel for users in mainland China. It welcomes discussion of PrismGate model integration, application usage, and release feedback.

- QQ group number: `554549065`.
- Joining: search for the group number in QQ; admission is subject to the group's settings and approval process.
- Technical feedback: include the application version, operating system, provider protocol, reproduction steps, and sanitized errors.

This is a community channel, separate from official Cursor, xAI, OpenAI, or upstream project support. Keep API keys, passwords, login verification codes, session credentials, and private conversation data out of shared messages and logs.

Code changes and reviews should target this fork's [pull requests](https://github.com/tlkppm/ModelBridge/pulls).

## Attribution and license

PrismGate is derived from [cursor-byok](https://github.com/leookun/cursor-byok) by leookun and its contributors. The original copyright notice and MIT license are retained in [`LICENSE`](./LICENSE).

Additional provenance for the Semble-derived search implementation is recorded in [`UPSTREAM.md`](./UPSTREAM.md).
