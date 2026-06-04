# API Connection Method and Local Run Script

This document records how the local `codex-rs` fork was changed to support an OpenAI Chat Completions-compatible provider and how the repo-local run script was built for this checkout at `/Users/hallc/mycc_1/codex_1`.

It intentionally does not include the real API key. Any token examples are redacted.

## Goal

The original `codex-rs` provider path was built around the OpenAI Responses API. A custom provider that only exposes an OpenAI-compatible Chat Completions API needs a different wire protocol:

- Responses API: `/v1/responses`
- Chat Completions API: `/v1/chat/completions`

The change adds a configurable `wire_api = "chat"` mode so a custom provider can connect without OpenAI account login, while preserving the existing Responses API behavior for default OpenAI-compatible Responses providers.

## Provider Configuration Change

The provider model now supports two wire protocols:

- `responses`
- `chat`

The implementation lives in `codex-rs/core/src/model_provider_info.rs`.

The important change is the `WireApi` enum:

```rust
pub enum WireApi {
    Responses,
    Chat,
}
```

The deserializer accepts:

```toml
wire_api = "responses"
```

or:

```toml
wire_api = "chat"
```

This matters because the provider config can now choose the HTTP endpoint shape instead of assuming every provider is Responses-compatible.

## Custom Provider Auth Model

The custom provider should not use the built-in `openai` provider if the goal is to avoid OpenAI account login.

Instead, define a custom provider with:

```toml
model = "qwen3-coder-480b-a35b-instruct"
model_provider = "yunwu-chat"

[model_providers.yunwu-chat]
name = "Yunwu Chat"
base_url = "https://yunwu.ai/v1"
env_key = "LLM_API_KEY"
wire_api = "chat"
requires_openai_auth = false
```

For local testing, this repo uses the same shape but stores the credential directly in the repo-local Codex home:

```toml
experimental_bearer_token = "<redacted>"
```

The safer long-term setup is to use `env_key = "LLM_API_KEY"` and export the key in the shell instead of storing it on disk.

## Chat Completions Endpoint Client

The new Chat Completions endpoint client is implemented in:

- `codex-rs/codex-api/src/endpoint/chat_completions.rs`
- `codex-rs/codex-api/src/sse/chat_completions.rs`

The endpoint client:

- posts to `chat/completions`
- uses the provider base URL, so `https://yunwu.ai/v1` becomes `https://yunwu.ai/v1/chat/completions`
- sets `Accept: text/event-stream`
- disables request compression for streaming
- returns the same internal `ResponseStream` abstraction used elsewhere in Codex

Keeping the output as `ResponseStream` is the key design choice. It lets the rest of `codex-core` keep consuming `ResponseEvent` values even when the upstream provider is Chat Completions instead of Responses.

## Chat Request Construction

The Chat Completions request body is built in `codex-rs/core/src/client.rs`.

The request builder maps the existing Codex prompt into Chat Completions fields:

```json
{
  "model": "qwen3-coder-480b-a35b-instruct",
  "messages": [],
  "stream": true,
  "stream_options": {
    "include_usage": true
  }
}
```

The `messages` array is built from:

- base instructions
- formatted user input
- prior turn context already represented by Codex prompt formatting

Tool definitions are also converted when possible.

## Tool Mapping

Chat Completions uses a different tool schema than Responses. The adapter for that lives in:

- `codex-rs/core/src/tools/spec.rs`

The function `create_tools_json_for_chat_completions_api(...)` maps supported Codex tools to Chat Completions function tools.

Supported in chat mode:

- normal function tools
- `shell` through a function-shaped shell tool
- `apply_patch` through a function-shaped JSON tool

Skipped or reduced in chat mode:

- web search
- image generation
- tool search
- unsupported freeform tools

This is intentional. Chat mode is an MVP compatibility path, not full Responses API parity.

## Runtime Routing

The main model client chooses the streaming method based on `provider.wire_api`.

In `codex-rs/core/src/client.rs`, the routing is:

- `WireApi::Responses` uses the existing Responses API path
- `WireApi::Chat` uses `stream_chat_completions_api(...)`

For Chat Completions mode, Responses-only features are not used:

- Responses WebSocket streaming
- `/responses/compact`
- Responses-native reasoning summary behavior
- Responses-specific event shapes

This avoids sending Chat-compatible providers endpoints or payloads they do not implement.

## SSE Stream Adapter

The most important compatibility layer is:

- `codex-rs/codex-api/src/sse/chat_completions.rs`

It converts Chat Completions SSE chunks into Codex's internal `ResponseEvent` stream.

The adapter does the following:

- emits `ResponseEvent::Created` when it first sees a chat completion id
- emits `ResponseEvent::OutputItemAdded` when assistant output starts
- emits `ResponseEvent::OutputTextDelta` for streamed text deltas
- accumulates assistant text until the message is complete
- accumulates tool-call deltas by tool-call index
- emits `ResponseEvent::OutputItemDone` for completed messages and function calls
- emits `ResponseEvent::Completed` on `[DONE]`
- carries token usage into the final `Completed` event

The adapter also handles provider-specific stream behavior observed during testing:

- Some chunks contain `"usage": {}`.
- Some providers send token usage after `finish_reason`.
- The stream should not emit `Completed` immediately on `finish_reason`; it should wait for `[DONE]`.

That is why the adapter flushes message/tool items on `finish_reason` but waits until `[DONE]` to emit the final `Completed` event.

## Local Run Script

The repo-local launcher is:

- `scripts/run-codex-local.sh`

The script is intentionally small:

```bash
#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"

export CODEX_HOME="${repo_root}/.codex-home"

cd "${repo_root}/codex-rs"
exec cargo run -p codex-cli -- "$@"
```

The important behavior is:

- resolves the repo root relative to the script location
- sets `CODEX_HOME` to `<repo>/.codex-home`
- runs the Rust CLI from `<repo>/codex-rs`
- forwards all arguments to `codex-cli`

Because `CODEX_HOME` is forced inside the repository, this launcher does not depend on the user's global `~/.codex/config.toml`.

## Repo-Local Config

The local config lives in:

- `.codex-home/config.toml`

It is ignored by git through `.git/info/exclude`, so the local credential-bearing config is not committed.

The effective local config shape is:

```toml
model = "qwen3-coder-480b-a35b-instruct"
model_provider = "yunwu-chat"
personality = "pragmatic"

[model_providers.yunwu-chat]
name = "Yunwu Chat"
base_url = "https://yunwu.ai/v1"
experimental_bearer_token = "<redacted>"
wire_api = "chat"
requires_openai_auth = false
```

If this checkout should be trusted under its new path, the config should include:

```toml
[projects."/Users/hallc/mycc_1/codex_1"]
trust_level = "trusted"
```

The previous config may still contain the old checkout path. The launcher still uses the repo-local config because it sets `CODEX_HOME`, but project trust should match the current checkout path when running interactive workflows.

## How To Run

From `/Users/hallc/mycc_1/codex_1`:

```bash
bash scripts/run-codex-local.sh --help
```

For a one-shot smoke test:

```bash
bash scripts/run-codex-local.sh exec 'Say only ok'
```

For the interactive TUI:

```bash
bash scripts/run-codex-local.sh
```

## Why This Works

The local runner and chat provider support solve two different problems:

- `wire_api = "chat"` changes the API protocol used by `codex-rs`
- `CODEX_HOME=<repo>/.codex-home` changes where Codex reads config and credentials

Together they let this checkout run against a Chat Completions-compatible custom provider without requiring OpenAI account login and without touching the global Codex config.

## Known Limitations

Chat Completions mode is intentionally reduced compared with Responses mode.

Current limitations:

- no Responses WebSocket transport
- no `/responses/compact`
- no full parity for Responses-native reasoning events
- reduced tool support
- provider must support OpenAI-style streaming Chat Completions chunks

These limitations are acceptable for using a Chat Completions-compatible coding model, but they should be documented clearly when adding more provider features.

## Files Involved

API connection changes:

- `codex-rs/core/src/model_provider_info.rs`
- `codex-rs/core/src/model_provider_info_tests.rs`
- `codex-rs/core/src/client.rs`
- `codex-rs/core/src/tools/spec.rs`
- `codex-rs/core/src/tools/spec_tests.rs`
- `codex-rs/codex-api/src/endpoint/chat_completions.rs`
- `codex-rs/codex-api/src/sse/chat_completions.rs`
- `codex-rs/codex-api/src/endpoint/mod.rs`
- `codex-rs/codex-api/src/lib.rs`

Local run/config changes:

- `scripts/run-codex-local.sh`
- `.codex-home/config.toml`
- `.git/info/exclude`

Related docs:

- `docs/config.md`
- `docs/authentication.md`
- `codex-rs/codex-api/README.md`
