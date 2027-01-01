# Codex remote model discovery

[中文](codex-model-catalog.zh-CN.md)

Core serves a native Codex catalog at
`GET /codex/models?client_version=<major.minor.patch>`. It uses the same gateway
keys, allowed source addresses, model directory, aliases and key `allow` rules
as inference. The standard `/v1/models` endpoint keeps its OpenAI response shape.

ThinkWatch Lite configures this connection when adopting Codex. For a manual
connection, use a provider like this in Codex's `config.toml`:

```toml
model_provider = "thinkwatch"

[features]
api_key_model_discovery = true

[model_providers.thinkwatch]
name = "ThinkWatch"
base_url = "http://127.0.0.1:8788/v1"
model_catalog_url = "http://127.0.0.1:8788/codex/models"
wire_api = "responses"
env_key = "THINKWATCH_GATEWAY_KEY"
requires_openai_auth = false
supports_websockets = false
```

Use your gateway's actual address and set `THINKWATCH_GATEWAY_KEY` to an enabled
gateway key. Remove any effective `model_catalog_json` setting: that local file
takes precedence over the remote catalog. A selected profile can also override
the provider, local catalog or discovery feature. Lite handles the selected
default profile and restores its original fields when disconnected. Explicitly
selecting a different profile or passing command-line overrides can still change
which provider Codex uses.

The connection is configured once. After that, changes to upstream models,
aliases, enabled ranges, manual model capabilities or key permissions are
projected on the next catalog request. Changes made through Lite or the control
API use the normal hot reload path; no model list is written to the Codex config.
The initial connection requires restarting Codex. Codex also maintains its own
model cache, so an already open picker may show its previous list until the
client refreshes it or restarts. This endpoint does not push updates to clients.

## Native metadata and ordinary upstreams

For Responses, Chat Completions and ChatGPT providers, Core requests metadata
with the requesting Codex `client_version`, using that provider's credentials
and configured proxy. The inbound gateway key is never forwarded. ChatGPT uses
its native models URL. Direct OpenAI API providers use OpenAI's documented native
Codex endpoint. A ThinkWatch relay with `balance: thinkwatch` and either
Responses or no explicit protocol uses the enterprise `/codex/models` endpoint.
Both a gateway root and a base URL ending in `/v1` are supported. Other
providers use their own models endpoint. A full native
`models` entry retains its instructions, tools and unknown version-specific
fields. A standard OpenAI `data` list supplies capabilities only. Its entries
cannot supply instructions or tools.

Only models already authorized in the gateway directory are exposed. Alias
names become the exposed slugs. Differences in fields Core recalculates, such as
priority, context and output limits, or reasoning levels, preserve the native
profile. When a native definition is missing or an older ThinkWatch relay
serves a generic profile, Core checks the actual targets of every route.
Only identical GPT targets using Responses passthrough can use a matching
[official Codex template](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/models-manager/models.json).
Core prefers the client release, falling back to the current snapshot subject
to the declared minimum client version. It respects explicit Responses Lite
opt-outs and incompatible tool settings. Other models use a generic profile.
Manual specifications override upstream metadata. Public templates fill gaps.
Image input requires affirmative support from every candidate.

### Other agent capabilities

For each field, Core checks manual settings, upstream metadata, official agent
defaults, LiteLLM and [models.dev](https://models.dev/api.json) in that order.
Lookups use the full routed ID. Multiple candidates share only intersecting
efforts and the smallest common limits. An unknown limit on any candidate
omits that limit. Public catalogs cannot add models, change pricing or
inject instructions into another client.

| Source | Data used |
| --- | --- |
| Gemini CLI | Constants and explicit Gemini and Gemma cases, excluding dynamic aliases |
| Qwen Code | Qwen and QwQ context, output and image support in the generated registry |
| DeepSeek Harness | Default model IDs, context and input modalities |
| ZCode | Standard Z.ai model IDs and recognized GLM rules, excluding site expressions |
| MiniMax Code | First-run context, output, effort and images, excluding optional extended windows |
| Grok Build | xAI default models, context, effort choices and defaults |
| Claude, Kimi, Mistral, MiMo | Nested Claude API capabilities, both Kimi list formats, Vibe self-hosted lists, and the models.dev source used by MiMo |

The six public repositories use their default branches. Only data and known
literal declarations are parsed. Source layout changes can require parser
updates. Only Codex uses client-version tags. Live account limits still take
precedence. Model discovery does not send inference requests.

For ordinary upstream model lists, Core reads `data[].context_window`,
`data[].input_modalities`, `data[].effort.supported_levels`, and
`data[].effort.default_level`. For example, DeepSeek documents these fields in
its [models endpoint](https://api-docs.deepseek.com/api/list-models). The effort
list becomes Codex's `supported_reasoning_levels`; the reported default is kept
when it is in the list. When an upstream omits effort metadata, Core falls back
to explicit `reasoning_effort_levels` or `supports_*_reasoning_effort`
declarations in the bundled/updated LiteLLM price table (after checking any applicable
public GPT template), without guessing levels from
`reasoning: true` alone. Missing or incorrect effort profiles can also be
overridden manually.

Aliases inherit the actual routing targets' reported capabilities. Effort
choices are intersected separately from full native definitions, so differences
in prompts or tools do not discard shared levels. Defaults must belong to the
intersection. Manual `model_specs.reasoning: false` removes choices. When any
candidate requires protocol translation, choices are also limited to efforts
Core can translate; Responses and ChatGPT passthrough can retain newer native
efforts such as `ultra`.

## Automatic discovery and manual overrides

Core uses reported capabilities automatically. Background inventory retains the same specifications
for Lite and standard model discovery; the Codex catalog prefers metadata for the requesting client
version. Missing effort metadata remains unknown. Model names and price-table reasoning flags
do not generate effort choices.

If the upstream has no model list, first add its actual model ID to `models`. Supply missing or
incorrect effort metadata for that exact model and provider:

```yaml
providers:
  - name: relay
    base_url: https://relay.example.com/v1
    protocol: openai-chat
    models: [private-model]
    model_specs:
      private-model:
        reasoning_effort:
          supported_levels: [low, high, max]
          default_level: high
```

The entire manual profile replaces the upstream profile. Nonempty levels imply reasoning support;
`reasoning: true` is unnecessary. Omitting `reasoning_effort` restores automatic discovery, while
`supported_levels: []` explicitly declares no adjustable effort. `default_level` is optional: Core
prefers `medium` in the final available set, otherwise its lowest level. An explicit default must
belong to the declared set. Duplicate levels and `reasoning: false` with nonempty manual levels
are rejected. Alias intersections and protocol restrictions apply to manual profiles as well.

Control API model rows expose reported, manual and effective efforts separately, together with
levels excluded by protocol conversion. In `PUT /provider-model-spec`, `reasoning_effort` uses
`mode: keep` (also the omitted default), `mode: auto`, or `mode: set` with `value` to retain,
remove or replace the override. Editing other specifications preserves the effort override.

## Cache and limits

Upstream metadata entries are isolated by the provider,
resolved credentials and headers, URL, client version and proxy configuration.
There are at most 32 cache entries and four concurrent metadata fetches. Fetches
have an eight-second deadline. Successful upstream cache lifetimes are capped at
five minutes, subtract `Age`, and honor `no-cache` and `no-store`; failed or oversized
fetches use the fallback above and are retried after 30 seconds.

Core bundles Codex `rust-v0.180.0`, six agent snapshots and reduced models.dev data.
By default it checks the stable Codex release on GitHub and refreshes all sources
at startup, then every six hours on success or after 30 minutes on failure.
Each source keeps its last successful snapshot in memory. Restarts begin with
the bundled data. Safe mode skips this background task. On-demand GitHub
lookups use only the numeric client release, without provider credentials,
model IDs or conversation content. Core caches up to eight releases, attempts
up to six lookups per minute, and retries after 24 hours on success or one hour
on failure. Setting `pricing.auto_update: false` disables both background and
on-demand public downloads. Native upstream discovery remains available.

Gateway names, permissions and capabilities are rebuilt even on conditional
requests. Authentication happens before an ETag can yield `304`. A configuration
reload during a metadata fetch discards that fetch's native definitions before
projecting the current configuration. Responses are private, revalidate after
30 seconds and carry an ETag. Inference continues enforcing the current key and
model permissions independently of anything cached by Codex.

The final native response is limited to 1 MiB, as required by Codex. A catalog
larger than that returns `413` instead of silently omitting models. Restrict the
models available to the gateway key to reduce its size. Missing, duplicate or
invalid `client_version` parameters return `400`.

The remote catalog and generic profile have been checked with Codex CLI
0.166.0. See OpenAI's [catalog endpoint contract](https://developers.openai.com/codex/enterprise/roll-out-a-gateway#implement-the-catalog-endpoint)
for the client configuration and versioned schema requirements.
