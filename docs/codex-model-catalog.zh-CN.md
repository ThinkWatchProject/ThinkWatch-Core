# Codex 远程模型发现

[English](codex-model-catalog.md)

Core 在 `GET /codex/models?client_version=<major.minor.patch>` 提供 Codex 原生模型目录，
复用推理请求的网关密钥、来源地址限制、模型目录、别名和密钥 `allow` 范围。
标准的 `/v1/models` 保持 OpenAI 响应格式。

ThinkWatch Lite 接管 Codex 时会配置这个地址。手动连接的例子：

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

地址改成网关的实际地址，环境变量 `THINKWATCH_GATEWAY_KEY` 设为已启用的网关密钥。
移除生效的 `model_catalog_json`：本地目录文件会覆盖远程发现。选中的 profile 也可能覆盖
provider、本地目录或发现开关。Lite 会处理默认选中的 profile，断开接管时恢复原字段。
显式选择其他 profile 或传入命令行覆盖项仍会改变 Codex 使用的 provider。

连接只需配置一次。此后，上游模型、别名、启用范围、手动模型规格和密钥权限的变更，
都会在下一次目录请求里体现。Lite 和控制 API 的修改走正常热重载，无需向 Codex 配置
写入模型列表。首次连接需要重启 Codex。Codex 自己也有模型缓存，已经打开的模型选择器
可能在客户端刷新或重启之后才显示新列表；此接口不会向客户端推送更新。

## 原生元数据和普通上游

Core 向 Responses、Chat Completions 和 ChatGPT 上游获取元数据时，传入请求者的
Codex `client_version`，使用该上游的凭据和代理，不转发入站网关密钥。ChatGPT 使用原生
模型地址，直连 OpenAI API 时使用其文档指定的原生 Codex 接口，其他上游使用各自的模型接口。
当上游设置为 `balance: thinkwatch` 并使用 Responses 或未指定协议时，Core 会向
企业版的 `/codex/models` 请求原生目录。网关根地址和以 `/v1` 结尾的地址均可使用。
完整的原生 `models` 条目会保留指令、工具和版本特有的未知字段。标准 OpenAI
`data` 列表只提供能力信息，Core 不会从中复制指令或工具。

只暴露网关已授权的模型，别名作为对外的 slug。多个候选仅在网关重新计算的字段
（展示顺序、上下文及输出上限、推理档位等）上有差异时，仍保留原生定义。
如果上游原生目录不可用，或旧版 ThinkWatch 返回通用描述，Core 会检查所有候选的实际目标。
只有走 Responses 直通、目标完全相同且匹配 [Codex 官方目录](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/models-manager/models.json)
的 GPT 才能使用公开模板。优先使用客户端对应版本，无法获取时检查当前快照与最低客户端版本。
显式关闭 Responses Lite 或存在不兼容的工具设置时，不强制启用。其他情况使用通用描述。
手动规格优先于上游，公开模板只补缺失值。图片输入要求所有候选都支持。

### 其他 Agent 的模型能力

逐字段按手动规格、上游明确声明、官方 Agent 默认值、LiteLLM、[models.dev](https://models.dev/api.json)
的顺序解析。按实际路由目标的完整 ID 查找，多个候选取共有档位和最小已知上限，任一候选的上限
未知就省略该上限。公开目录不会授予访问权限、改写价格或注入其他 Agent 的提示词。

| 来源 | 读取范围 |
| --- | --- |
| Gemini CLI | 官方常量和明确列出的模型分支，区分 Gemini、Gemma，不推测动态别名 |
| Qwen Code | 官方生成的模型注册表中 Qwen、QwQ 条目的窗口、输出、图片能力 |
| DeepSeek Harness | 默认模型的实际 ID、上下文和输入类型 |
| ZCode | 标准智谱 API 列出的 ID 及可识别的 GLM 通用规则，不执行站点表达式 |
| MiniMax Code | 首次启动目录的默认窗口、输出、推理档位和图片输入，不选付费扩展窗口 |
| Grok Build | xAI 默认模型、窗口、推理档位和默认值 |
| Claude、Kimi、Mistral、MiMo | Claude 模型 API 的嵌套能力、Kimi 两种目录、Vibe 的自托管模型列表、MiMo 使用的 models.dev |

六个开源仓库使用默认分支，只解析数据和已知源码常量。上游调整文件结构可能需要更新解析器。
仅 Codex 按客户端版本查找。各账号的实时限制仍以上游声明为准，模型列表不探测推理结果。

普通模型列表读取 `data[].context_window`、`data[].input_modalities`、
`data[].effort.supported_levels` 和 `data[].effort.default_level`。例如 DeepSeek 的
[模型接口文档](https://api-docs.deepseek.com/api/list-models)已定义这些字段。档位列表转为
Codex 的 `supported_reasoning_levels`，报告的默认值在列表内时保留。上游未报告档位时，
若内置或联网更新的 LiteLLM 价目表中明确声明了该模型的 `reasoning_effort_levels` 或
`supports_*_reasoning_effort` 开关，Core 会以此作为兜底档位（仍不仅凭 `reasoning: true`
猜测，使用公开 GPT 模板时先读取其明确声明的档位）；缺失或需要定制时可在模型规格中手动声明。

别名继承实际路由目标报告的能力。推理档位独立于完整原生定义取交集，不会因为指令或
工具不同而丢掉共有档位，默认值必须在交集内。手动 `model_specs.reasoning: false`
移除档位选项。任一候选需要协议转换时，只保留 Core 能表达的档位；Responses 和
ChatGPT 直通可以保留 `ultra` 等更新的原生档位。

## 自动获取与手动覆盖

默认读取上游实际报告的能力，未报告时按官方目录和价目表中明确声明的档位兜底。后台模型清单保留同样的规格信息，
供 Lite 和标准模型发现使用；Codex 的版本化目录优先使用对应客户端版本的元数据。上游、官方目录和价目表均无
档位声明的模型保持未知，不仅凭价目表中的 `reasoning: true` 开关猜测档位。

上游缺少模型列表时，先在 `models` 中手动添加真实模型 ID；缺少或错误的推理档位则按
该上游、该模型填写覆盖值：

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

`reasoning_effort` 整组替换上游档位，非空列表自动表示支持推理，不必另写 `reasoning: true`。
不写这一项是自动；`supported_levels: []` 明确表示不可调。`default_level` 可省略，
Core 在最终可用集合中优先选择 `medium`，否则选择最低档；手写默认值必须属于所列档位。
档位不能重复，`reasoning: false` 不能与非空手动档位并存。恢复自动时移除整项覆盖，
上游元数据和其默认值重新生效。别名交集与协议转换限制同样作用于手动档位。

控制 API 的模型行分别提供上游报告、手动原值、保存后的生效结果及协议过滤掉的档位。
`PUT /provider-model-spec` 的 `reasoning_effort` 以 `mode: keep`（省略时亦如此）、
`mode: auto`、`mode: set` 加 `value` 区分保留、清除和整组替换；编辑其他规格不会误删档位。

## 缓存和限制

上游元数据缓存按上游、解析后的凭据及请求头、地址、客户端版本和代理配置
隔离，最多 32 项，同时最多四次元数据请求，获取期限为八秒。成功响应最多缓存五分钟，
扣除 `Age`，遵守 `no-cache` 和 `no-store`。获取失败或内容过大时按上述规则兜底，30 秒后重试。

内置 Codex `rust-v0.180.0`、六家 Agent 及 models.dev 的快照。默认启动时检查 Codex
稳定版并刷新各来源，均成功后每 6 小时检查，失败后 30 分钟重试。各来源独立校验，
失败保留内存中的上次成功结果，重启从内置版本开始。安全模式不启动这项后台任务。
按需查找客户端版本只向官方 GitHub 地址发送数字版本号，不携带网关密钥、模型名或对话。
最多缓存 8 个版本，每分钟最多尝试 6 次，成功缓存 24 小时，失败 1 小时后重试。
`pricing.auto_update: false` 同时关闭公开目录的定时和按需下载，仍可读取上游原生目录。

即使带条件请求头，网关也会重新生成名称、权限和能力，并在返回 `304` 前鉴权。获取元数据
期间发生配置重载，会先丢弃旧配置的原生定义，再根据当前配置生成目录。响应使用私有缓存，
30 秒后重新验证，携带 ETag。推理接口独立检查当前密钥和模型权限，不依赖 Codex 的缓存。

最终目录限制为 Codex 要求的 1 MiB。超过时返回 `413`，不会静默漏掉部分模型；可缩小该
网关密钥的模型范围。缺失、重复或格式错误的 `client_version` 返回 `400`。

远程目录和通用描述已用 Codex CLI 0.166.0 验证。客户端配置和版本化格式参见
OpenAI 的[模型目录接口契约](https://developers.openai.com/codex/enterprise/roll-out-a-gateway#implement-the-catalog-endpoint)。
