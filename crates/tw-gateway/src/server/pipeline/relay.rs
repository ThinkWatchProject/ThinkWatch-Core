//! 管线第 5 步的后半：把选中那一家的响应交给客户端。
//!
//! 流式：**不缓冲**。整块缓冲会把 SSE 变成一次性交付，客户端那边看起来
//! 就是「卡住很久然后一下全出来」。每一块依次经过：留档与嗅探 → 回显
//! 还原 → 格式转换 → 模型名换回客户端用的名称 → 回答钩子 → 回答正文的内容过滤 → 工具调用
//! 审查，然后才写给客户端。
//!
//! 这些步骤要不要做、怎么做，在响应头到手的那一刻就全定了（[`Plan`]）；
//! 流里每一块怎么处理在 [`Relay`] 上，`respond` 里的流只剩一个循环。
//!
//! 那个循环还看着三件事：上游多久没有内容（无响应超时，见 [`super::idle`]），生成得够不够快
//! （这一家设了最低生成速度时，见 [`crate::slow`]），和这个请求有没有被手动中止（见
//! [`crate::abort`]）。哪一件到了都丢掉上游的流，按客户端的格式补一条错误收尾。

use axum::body::Body;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use futures::StreamExt;

use super::Inbound;
use super::hop::Served;
use crate::error::GatewayError;
use crate::failure::Cause;
use crate::forward;
use crate::server::{because, flagged};
use crate::state::{AppState, Runtime};
use tw_dialect::ir::Dialect;

use tw_types::msg;

/// `asked_model` 是客户端请求里写的模型名：发出去的不是它、上游答的又是发出去的那个
/// 模型时，回答里的模型名写回它（见 [`crate::answer_model`]）。`live` 和 `pass` 是这个
/// 请求在服务中的那一笔和这把密钥的通行证：都跟着响应体走，回答交完或者客户端走掉才还。
#[allow(clippy::too_many_arguments)]
pub(super) fn respond(
    state: &AppState,
    rt: &Runtime,
    req: &Inbound,
    generates: bool,
    asked_model: &str,
    served: Served<'_>,
    id: u64,
    (live, pass): (crate::live::Pass, crate::limits::Pass),
    mut ending: crate::ending::Ending,
    plugins: Option<crate::plugin::reply::Chain>,
) -> Response {
    let Served {
        upstream,
        provider,
        model: sent_model,
        ledger,
        session,
        refusal,
        slot,
        sent_at,
        unconfirmed,
        replayed_error,
        stream_trial,
        attempt,
        ..
    } = served;
    let status =
        StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    // 响应头到手就发一次。**这个事件单独存在是有意的**：流式请求从这里
    // 到结束可能还有好几分钟，UI 要能在这个点就把行画出来并标「进行中」，
    // 而不是等它结束才出现。
    let ttfb_ms = req.started.elapsed().as_millis() as u64;
    state.bus.emit(tw_api::Event::RequestHeaders {
        id,
        status: status.as_u16(),
        ttfb_ms,
    });
    if !replayed_error {
        // 订阅额度。**零成本** —— 这些头本来就在响应里，读一下
        // 就有了。按量付费的账号没有它们，那时什么都不发。
        state.note_quota(id, &provider.name, upstream.headers());
        // GLM Coding Plan 的额度不在响应头里：有请求的时候隔一阵去问一次
        state.glm_traffic(provider);
        // 上游收不收我们的凭据、经过的代理通不通：**都是状态变化，各只报一次**
        state.note_auth(&provider.name, status.as_u16());
        state.note_proxy_ok(&provider.proxy);
    }

    let mut out_headers = forward::response_headers(upstream.headers());
    if req.dialect != tw_dialect::ir::Dialect::Responses {
        out_headers.remove(crate::turn_state::HEADER);
    }
    // **哪一家服务的，写在头上。**错误契约要求上游的错误原样透传、不加
    // `[ThinkWatch]` 前缀 —— 那确实是它说的话。可上游的 401 说的是
    // 「invalid x-api-key」，而用户手里有两把 key（网关的和上游的），
    // 他会去查错的那一把。改 body 是越界，加一个头不是。
    if let Ok(v) = axum::http::HeaderValue::from_str(&provider.name) {
        out_headers.insert("x-thinkwatch-upstream", v);
    }
    // 回答里的模型名写成客户端用的名称：**只改成功的回答**，上游的错误是它的原话。
    // 请求记录和上游体检看的是上游原话（`ending.feed` 在改写之前），不受影响
    let rename =
        crate::answer_model::Rename::new(asked_model, &sent_model).filter(|_| status.is_success());
    if let Some(r) = &rename {
        r.headers(&mut out_headers);
    }
    // 回答正文的内容过滤（见 `tw_guard::content::answer`）：生成回答的、成功的才有
    let answer = crate::guard::AnswerFilter::of(rt).filter(|_| generates && status.is_success());
    // 报文记录（见 `crate::content`）：从这里起喂进结局的是这一跳的回答。客户端收到的和它的
    // 原话是一回事时（同格式、没有回答钩子、回答过滤不改字），客户端那一边不另攒。**只差模型名
    // 不算**：为它另存一整份回答不值，模型名在尝试链上
    let transforms = session.is_some()
        || plugins.is_some()
        || answer
            .as_ref()
            .is_some_and(crate::guard::AnswerFilter::changes_text);
    ending.serving(attempt as u32 + 1, !transforms);

    // **Bedrock 的流不是 SSE**，是 AWS eventstream 的二进制帧。在字节进门的地方就转成
    // SSE（`event:` 是事件名，`data:` 是载荷），后面的一切 —— 用量、首 token、留档、
    // 回显还原、转换、工具审查 —— 读的都是 SSE，不需要知道 Bedrock 有什么不同。
    // 请求记录里留的也是转好的这一份：二进制帧存下来没人看得懂
    let eventstream = provider.is_bedrock()
        && status.is_success()
        && out_headers
            .get(axum::http::header::CONTENT_TYPE)
            .is_some_and(|v| {
                v.as_bytes()
                    .starts_with(tw_bedrock::eventstream::CONTENT_TYPE.as_bytes())
            });
    if eventstream {
        out_headers.insert(
            axum::http::header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("text/event-stream"),
        );
    }
    let mut unframe = eventstream.then(tw_bedrock::eventstream::Transcoder::new);
    let upstream_name = provider.name.clone();

    // 流结束时才知道总字节数和真实耗时 —— 对一个跑了六分钟的任务，
    // 这两个数字在响应头那一刻都还不存在。
    //
    // **结局跟着流走，而不是只写在流的末尾。**客户端中途走掉时，末尾的
    // 代码一行都不会执行，而上游已经为这次请求计了费（见 `crate::ending`）。
    ending.responded(status.as_u16());
    let plan = Plan::new(
        req,
        generates,
        provider,
        status,
        &mut out_headers,
        session.as_ref(),
    );
    let upstream_dialect = upstream_dialect(req, session.as_ref());
    let mut history = (status.is_success()
        && req.dialect == upstream_dialect
        && matches!(upstream_dialect, Dialect::Responses | Dialect::Anthropic))
    .then(|| {
        crate::route_switch::Capture::new(
            state,
            rt,
            &req.client_name,
            &provider.name,
            upstream_dialect,
            plan.is_sse,
        )
    })
    .flatten();
    let mut mode_completion = (stream_trial.is_some() && plan.is_sse)
        .then(|| crate::stream_mode::Completion::new(upstream_dialect));
    let stream_modes = rt.stream_modes.clone();
    // 成功的流才有「第一个 token」：整包的一起到，错误不是回答
    if generates && plan.is_sse && status.is_success() {
        ending.streaming(upstream_dialect, &provider.name, &state.pace);
        // `url-test` 和按快慢分的 `load-balance` 的判据：从这一跳发出去到第一个 token（见
        // `crate::latency`）。**只有成功的流有**：一个 500 在十毫秒内返回，会让最坏的上游
        // 看起来最快；整包的回答分不出排队和说话
        ending.timed(crate::ending::Lap {
            latency: state.latency.clone(),
            provider: provider.name.clone(),
            sent: sent_at,
        });
    }
    // 最低生成速度（见 `crate::slow`）：这一家设了、回的是成功的流、客户端收的也是流才看。
    // 客户端要整包的（上游的流收齐了再交）不管：它在结束之前什么都收不到，谈不上快慢
    let slow = provider
        .min_speed
        .filter(|_| generates && plan.is_sse && status.is_success() && !plan.collect)
        .map(|m| crate::slow::Watch::of(&m, state.speed_tick));
    if let Some(w) = &slow {
        ending.gauge(w.gauge());
    }
    // 回的不是 2xx：原样交给客户端，**这个请求照样是失败的** —— 客户端拿到的是上游的
    // 错误，不是回答。原因在错误正文里，交完时读（见 `Ending::refused`）
    if !status.is_success() {
        ending.refused(upstream_dialect, &provider.name, refusal);
    }
    let mut relay = Relay::new(
        state,
        rt,
        plan,
        &ledger,
        session,
        provider,
        id,
        upstream_dialect,
        plugins,
        rename,
        answer,
    );
    let chunks = upstream.bytes_stream();
    let dialect = req.dialect;
    // 上游静默时补心跳：**只给 Anthropic Messages 的流**。那是客户端按字节计时、
    // 认得 `ping` 事件的格式；别的格式没有这个事件，塞进去就是一帧解析不了的东西
    let ping_every = (req.api == Some(crate::client_api::ClientApi::AnthropicMessages)
        && plan.client_sse
        && status.is_success())
    .then_some(state.ping_every);
    let ping_for = state.ping_for;
    // 无响应超时：从这一跳发出去算起，每来一段真内容重新计时（见 `super::idle`）。真内容按
    // 上游的格式认；不是流的回答，有一个不是空白的字节就算
    let quiet = super::idle::Quiet::of(state, rt);
    let mut pulse = crate::pulse::Pulse::new(plan.is_sse.then_some(upstream_dialect));
    let abort = req.abort.clone();
    let (bus, health) = (state.bus.clone(), state.health.clone());
    // 上游在流里报了限流（答到一半的也算）：这一家暂停（见 `crate::throttle`）。最近一次 429 之后
    // 发出去的才算连续的又一次，按这一跳发出去的那一刻比
    let throttles = state.throttles.clone();
    // 这个请求结束时记一笔，到了时候重读这一家的余额（见 `crate::balances`）
    let passing = state.balance_passing(&upstream_name);
    let state = state.clone();
    let stream = async_stream::stream! {
        // **通行证跟着响应体走。**这个流被丢掉的时候它才还回去：正常
        // 发完是一种，客户端中途断开、hyper 丢掉响应体是另一种 —— 两种
        // 都算这个请求结束了。
        let _live = live;
        // 这把密钥的通行证（见 `crate::limits`）、在这家占着的位置（见 `crate::slots`）也一样：
        // 回答交完、客户端走掉，才轮到下一个
        let _pass = pass;
        let _slot = slot;
        let _passing = passing;
        // 结局也一样：流被丢掉的时候，它替流报「客户端取消」。
        let mut ending = ending;
        // 上游的流。**装箱是为了结束读的那一刻就能丢掉**：收尾、发错误帧还要一会儿，那段时间
        // 里上游不该接着生成
        let mut chunks = Box::pin(chunks);
        let mut broke: Option<GatewayError> = None;
        // 因为生成太慢结束的：结束那一刻的速度。这一家记失败、结局带上速度，**等结局定了再做**
        // —— 收尾时回答过滤或工具调用审查也可能把它换成别的错误（见下面的 `denied`）
        let mut too_slow: Option<u32> = None;
        // 客户端上一次收到字节的时刻。**心跳看的是客户端那一边的静默**，不是上游的：
        // 上游在排队时发的 SSE 注释（DeepSeek 的 `: keep-alive`、OpenRouter 的
        // `: OPENROUTER PROCESSING`）转换时被丢掉，上游不算静默，客户端却什么都没收到
        let mut quiet_since = tokio::time::Instant::now();
        // 上游上一次发来任何字节（注释也算）的时刻。**上游整个没了声音太久就不再补**：
        // 半开的连接永远等不到下一个字节，一直补心跳的话客户端也永远不会放弃，这个
        // 请求就挂在那儿了。停下之后由客户端自己的静默计时来断
        let mut upstream_since = tokio::time::Instant::now();
        // 到这一刻还没有真内容就不再等（见 `super::idle`）
        let mut quiet_by = quiet.after(sent_at);
        // 上游给过真内容了没有：没给过的超时还是这一家的失败，给过的是答到一半停住了
        let mut said = false;
        // 被手动中止了（结局报手动中止，不说「流断了」）
        let mut aborted = false;
        // 这一家的成败还没记（最后一家不压开头时，见 `hop`）：第一段真内容到了记成功
        let mut unconfirmed = unconfirmed;
        // 下一次看生成速度的时刻（这一家没设最低生成速度时用不到）
        let mut pace_at = tokio::time::Instant::now() + pace_every(slow);
        loop {
            // 每秒看一次生成速度：到点了就看（上游一直在发、计时那一支轮不上的时候也看得到）。
            // 回答的最后一帧已经交出去的不再看：上游说完了过一阵才关连接，不是慢
            if let Some(w) = slow
                && !relay.said_all
                && tokio::time::Instant::now() >= pace_at
            {
                pace_at = tokio::time::Instant::now() + w.tick;
                // 同时被手动中止了的：按中止算
                if abort.thrown() {
                    aborted = true;
                    broke = Some(GatewayError::aborted().in_dialect(dialect));
                    break;
                }
                if let Some(rate) = w.judge(ending.pace_at(std::time::Instant::now())) {
                    tracing::warn!(
                        provider = %upstream_name, rate, min = w.min, secs = w.secs,
                        "ended the response: the upstream generated below its minimum speed"
                    );
                    too_slow = Some(rate);
                    broke = Some(
                        GatewayError::slow(crate::slow::too_slow(
                            &upstream_name,
                            rate,
                            w.min,
                            w.secs,
                        ))
                        .in_dialect(dialect),
                    );
                    break;
                }
            }
            // 补心跳的那一刻。不补的格式给一个不会用到的时刻，那一支不参与
            let ping_at = ping_every.map_or(quiet_by, |every| quiet_since + every);
            let next = tokio::select! {
                // 先看上游：已经到了的那一块不因为同时到点而丢掉
                biased;
                next = chunks.next() => next,
                _ = abort.wait() => {
                    aborted = true;
                    broke = Some(GatewayError::aborted().in_dialect(dialect));
                    break;
                }
                _ = tokio::time::sleep_until(quiet_by) => {
                    let why = if said {
                        super::idle::stalled(&upstream_name, quiet.secs)
                    } else {
                        // 一个字都没给：和压着开头时超时一样，这一家记一次失败
                        crate::server::note_health(
                            &bus,
                            &health,
                            &upstream_name,
                            health.record_failure(&upstream_name),
                        );
                        super::idle::said(&upstream_name, quiet.secs)
                    };
                    ending.went_quiet();
                    broke = Some(GatewayError::timeout(why).in_dialect(dialect));
                    break;
                }
                // 到了看生成速度的时候：回到开头去看
                _ = tokio::time::sleep_until(pace_at), if slow.is_some() => continue,
                _ = tokio::time::sleep_until(ping_at), if ping_every.is_some() => {
                    // 停在一帧中间时这一轮不补，也要重新计时，否则会原地空转
                    quiet_since = tokio::time::Instant::now();
                    // **不经过留档、计量和审查**：心跳不是上游说的话，不进请求记录，
                    // 也不算输出。**只在帧的边界上插**，上游停在一帧中间时插进去
                    // 会把那一帧拆坏 —— 那时宁可不补
                    if relay.between_frames() && upstream_since.elapsed() < ping_for {
                        yield Ok::<Bytes, std::io::Error>(Bytes::from_static(PING));
                    }
                    continue;
                }
            };
            let Some(item) = next else { break };
            // eventstream 拆成 SSE。一帧没收齐时这一块什么都转不出来，等下一块
            let item = match (item, unframe.as_mut()) {
                (Ok(raw), Some(t)) => {
                    upstream_since = tokio::time::Instant::now();
                    match t.feed(&raw) {
                        Ok(sse) if sse.is_empty() => continue,
                        Ok(sse) => Ok(Bytes::from(sse)),
                        Err(e) => {
                            broke = Some(stream_error(&upstream_name, e).in_dialect(dialect));
                            break;
                        }
                    }
                }
                (item, _) => item,
            };
            match item {
                Ok(chunk) => {
                    upstream_since = tokio::time::Instant::now();
                    // **旁路嗅探和留档，不缓冲**：看的是上游原话（带占位符的那一版），
                    // usage 和请求记录不受后面的还原、转换影响。先认错误，再记这一家的成败。
                    ending.feed(&chunk);
                    if let Some(capture) = history.as_mut() {
                        capture.feed(&chunk);
                    }
                    if let Some(proof) = mode_completion.as_mut() {
                        proof.feed(&chunk);
                    }
                    // 真内容才重新计时：心跳、开头的例行事件不算
                    if pulse.feed(&chunk) {
                        said = true;
                        quiet_by = quiet.after(std::time::Instant::now());
                        // 错误帧也算上游有动静（不能报静默超时），却不是答上了。
                        // 同一块里已经有内容再报错的，保留开头成功的那一笔。
                        if unconfirmed
                            && (ending.has_content() || ending.upstream_fault().is_none())
                        {
                            unconfirmed = false;
                            crate::server::note_health(
                                &bus,
                                &health,
                                &upstream_name,
                                health.record_success(&upstream_name),
                            );
                        }
                    }
                    let (out, cut) = relay.chunk(&chunk).await;
                    relay.sent(&out);
                    if !out.is_empty() {
                        quiet_since = tokio::time::Instant::now();
                        yield Ok::<Bytes, std::io::Error>(Bytes::from(out));
                        // 回答的最后一帧交出去了：客户端这之后再走，是收完了才走的（见
                        // `Ending::delivered`）。上游的流还没走到末尾，结局照旧在那时报
                        if relay.said_all {
                            ending.delivered();
                        }
                    }
                    if let Some(err) = cut {
                        broke = Some(err.in_dialect(dialect));
                        break;
                    }
                }
                Err(e) => {
                    broke = Some(forward::map_reqwest_error(e).in_dialect(dialect));
                    break;
                }
            }
        }
        // 断在半路的（中止、超时、生成太慢、切断）：上游的连接现在就断，在这家占着的位置也空出来
        // —— 收尾、发错误帧还要一会儿，那段时间里上游不该接着生成。正常走完的照旧跟着响应体走
        let (_chunks, _slot) = if broke.is_some() {
            drop(chunks);
            drop(_slot);
            (None, None)
        } else {
            (Some(chunks), Some(_slot))
        };
        if let Some(capture) = history.as_mut() {
            capture.finish();
        }
        let mode_complete = stream_trial.is_some() && match mode_completion {
            Some(proof) => proof.finish(),
            None => crate::stream_mode::whole_answer(upstream_dialect, &relay.whole),
        };
        let (tail, denied) = relay.finish(broke.is_some()).await;
        // 回答里的命中这时报：一次回答一条规则一条
        relay.report_answer();
        // 扣下整份 body 和流断在半路，对结局来说是同一件事
        if let Some(err) = denied {
            broke = Some(err.in_dialect(dialect));
        }
        // 结局还是生成太慢：这是用户给这一家定的「不达标」，记一次失败（重发的请求先去别家，
        // 连着几次停用），这段对话这一轮不再留在它那儿，结局带着速度
        if let Some(rate) = too_slow
            && broke
                .as_ref()
                .is_some_and(|e| e.source == crate::error::Source::Slow)
        {
            crate::server::note_health(
                &bus,
                &health,
                &upstream_name,
                health.record_failure(&upstream_name),
            );
            ending.too_slow(rate);
        }
        // 尾帧没带空行的也先认出来：健康记录和请求结局看的是同一个错误。
        ending.flush_stream_error();
        let fault = ending
            .upstream_fault()
            .and_then(|data| super::hop::stream_fault(&state, &upstream_name, upstream_dialect, data));
        // 答到一半才报的限流也暂停；客户端已经收到了东西，这一轮不重放。
        if let Some(Cause::RateLimited { retry_after }) = fault {
            throttles.limited(&upstream_name, sent_at, retry_after);
        }
        // 响应体留档和结束事件都在 `ending` 里：三种结局要交出去的是同一份
        // 东西，分开写就会有一种漏掉
        // 还没有记过成败：正常 EOF 不代表成功，流里报的错和压着开头时按同一个原因记。
        if unconfirmed && broke.is_none() {
            let changed = match fault {
                // 限流由上面暂停，不进健康的成功率和熔断。
                Some(Cause::RateLimited { .. }) => None,
                Some(cause) => {
                    if matches!(cause, Cause::NoBalance | Cause::QuotaUsedUp { .. }) {
                        throttles.released(&upstream_name, sent_at);
                    }
                    health.record_cause(&upstream_name, cause)
                }
                None => health.record_success(&upstream_name),
            };
            crate::server::note_health(&bus, &health, &upstream_name, changed);
        }
        match broke {
            None => {
                if mode_complete && ending.upstream_fault().is_none()
                    && let Some((key, mode)) = stream_trial
                {
                    stream_modes.accepted(key, mode, crate::server::now_ms());
                }
                if !tail.is_empty() {
                    yield Ok::<Bytes, std::io::Error>(Bytes::from(tail));
                }
                ending.finished(status.as_u16());
            }
            Some(err) => {
                // 少了这个事件，UI 上那一行会永远停在「进行中」——
                // 而「一直转圈」比「明确失败」更让人怀疑是我们卡住了。
                //
                // **先报再发错误帧**：客户端恰好在最后这一帧上走掉的话，
                // 结局已经报过了，不会再被记成一次取消。扣着的尾巴也一样在报了之后才发：
                // 记录、这一家的成败和客户端看到的是同一个结局
                //
                // `source` 用这个错误自己的：上游断了是 `upstream`，被
                // 防火墙切断是 `denied` —— 后者不是上游坏了，是策略拦的。
                // 码保持不变，只在句子前面点明它断在流里 —— 界面认的是码
                // 手动中止的不是流断了：原句照报，记录里是那个码
                // 生成太慢也一样：流没断，是网关按设定结束的
                let mut why = err.detail.clone();
                if !aborted && err.source != crate::error::Source::Slow {
                    why.text = format!("the response stream broke: {}", why.text);
                }
                ending.failed(err.source.into(), why);
                let frame = relay.error_tail(&err).map(|f| relay.plugins_tail(&f));
                if !tail.is_empty() {
                    yield Ok::<Bytes, std::io::Error>(Bytes::from(tail));
                }
                if let Some(frame) = frame {
                    yield Ok(Bytes::from(frame));
                }
            }
        }
    };
    let mut resp = Response::new(Body::from_stream(stream));
    *resp.status_mut() = status;
    *resp.headers_mut() = out_headers;
    resp
}

/// 看生成速度的间隔：一「秒」。没设最低生成速度的给一个不会用到的数
fn pace_every(slow: Option<crate::slow::Watch>) -> std::time::Duration {
    slow.map_or(std::time::Duration::from_secs(3600), |w| w.tick)
}

/// 上游说的是哪种格式。转换过的看会话，直通的就是客户端那一种。
fn upstream_dialect(
    req: &Inbound,
    session: Option<&tw_dialect::convert::Session>,
) -> tw_dialect::ir::Dialect {
    session
        .map(|s| s.upstream)
        .or_else(|| req.api.map(|a| a.dialect()))
        .unwrap_or(tw_dialect::ir::Dialect::Anthropic)
}

/// Anthropic 的心跳帧，和它自己的 API 发的一样。报文记录认得它，不记（见 [`crate::content`]）
pub(crate) const PING: &[u8] = b"event: ping\ndata: {\"type\": \"ping\"}\n\n";

/// 响应头到手时就定下的处理方式。
#[derive(Clone, Copy)]
struct Plan {
    status: StatusCode,
    /// 上游回的是 SSE
    is_sse: bool,
    /// 客户端要整包、上游给的是流：**收齐之后写一个客户端格式的整包。**以前
    /// 这种情况把转换出来的流标成 `application/json` 发过去，客户端解析不了
    collect: bool,
    /// 流式成功的边收边转
    convert_stream: bool,
    /// 整包、以及上游返回的错误，整个到手再转 —— 上游的错误体要换成客户端
    /// 认得的错误格式，否则客户端连原因都解析不出来
    convert_whole: bool,
    /// 客户端收到的是不是 SSE。Gemini 客户端不带 `alt=sse` 时是一个 JSON 数组
    client_sse: bool,
    /// 客户端收到的是不是那个 JSON 数组流。**它也是边收边发的**：以前工具调用
    /// 审查只认 SSE，不带 `alt=sse` 的 Gemini 客户端收到的工具调用一个都没查过
    client_json_stream: bool,
}

impl Plan {
    /// 顺带把响应头上的 Content-Type 改成客户端将要收到的样子。
    fn new(
        req: &Inbound,
        generates: bool,
        provider: &tw_config::Provider,
        status: StatusCode,
        out_headers: &mut HeaderMap,
        session: Option<&tw_dialect::convert::Session>,
    ) -> Self {
        // **中途断掉不能只是让流消失。**首字节已经发出去了，状态码和响应头
        // 都改不了，而一个戛然而止的 SSE 流和一个正常结束的流在客户端看来
        // 长得一模一样 —— 用户会以为模型就答了这么多。唯一还能说话的地方
        // 是流本身，所以补一个 `event: error` 帧。
        //
        // **Codex 后端的流式响应没有 Content-Type**（实测）。发给它的请求一定是流式的，所以
        // 成功的响应就是 SSE；不补上的话，转换、回显还原和工具调用审查都会当成整包处理。
        if generates
            && provider.effective_protocol() == Some(tw_config::Protocol::Chatgpt)
            && status.is_success()
            && !out_headers.contains_key(axum::http::header::CONTENT_TYPE)
        {
            out_headers.insert(
                axum::http::header::CONTENT_TYPE,
                axum::http::HeaderValue::from_static("text/event-stream"),
            );
        }
        let is_sse = out_headers
            .get(axum::http::header::CONTENT_TYPE)
            .is_some_and(|v| v.as_bytes().starts_with(b"text/event-stream"));
        let collect = session.is_some_and(|s| !s.stream) && is_sse && status.is_success();
        let convert_stream = session.is_some() && is_sse && status.is_success() && !collect;
        let convert_whole = session.is_some() && !convert_stream && !collect;
        if let Some(s) = session {
            // 客户端要流而上游给了整包时，整包会被写成客户端格式的流
            let writes_stream = convert_stream || (status.is_success() && s.stream);
            let ct = if writes_stream {
                s.content_type()
            } else {
                "application/json"
            };
            out_headers.insert(
                axum::http::header::CONTENT_TYPE,
                axum::http::HeaderValue::from_static(ct),
            );
        }
        let client_sse = session.map_or(is_sse, |s| convert_stream && s.client_sse());
        let client_json_stream = status.is_success()
            && match session {
                Some(s) => convert_stream && !s.client_sse(),
                None => {
                    !is_sse
                        && req.api == Some(crate::client_api::ClientApi::Gemini)
                        && req
                            .uri
                            .path()
                            .trim_end_matches('/')
                            .ends_with(":streamGenerateContent")
                }
            };
        Self {
            status,
            is_sse,
            collect,
            convert_stream,
            convert_whole,
            client_sse,
            client_json_stream,
        }
    }

    /// 客户端要的是一整份 body（不是流）
    fn whole_body(&self) -> bool {
        !self.client_sse && !self.client_json_stream
    }
}

/// 流里每一块经过的那几道工序，和它们攒着的状态。
struct Relay {
    plan: Plan,
    session: Option<tw_dialect::convert::Session>,
    /// 回显还原。
    ///
    /// **SSE 和非流式走两套**：前者的占位符散落在几十帧里（模型按 token
    /// 吐字，一个 `<<TW_SECRET_1>>` 会被切成五到八段），后者整个躺在一份
    /// JSON 里。
    ///
    /// **没脱敏过就是个空壳**，`process` 直接把字节原样递出去 —— 绝大多数
    /// 请求走的是这条路，它不该为这个功能付任何延迟。
    restorer: tw_guard::redact::sse::Body,
    /// 流式转换器。**同格式时是 None，整段零成本。**
    ///
    /// 位置在还原**之后**：占位符是我们在出站时塞进去的，先换回真值再
    /// 转换，转换器看到的就和上游原话一样了。
    back: Option<tw_dialect::convert::StreamConverter>,
    /// 客户端要整包、上游给流时的收集器
    collector: Option<tw_dialect::convert::Collector>,
    /// 工具调用防火墙。
    ///
    /// **流式和非流式走两套，但两套都跑。**流式是边流边扫、命中就切，
    /// 立足点是「不完整的工具调用执行不了」；非流式没有这个立足点，
    /// 却有一个更强的条件 —— 整份 body 到手时一个字节都还没发出去，
    /// 所以整份看完再决定发不发。
    ///
    /// 以前非流式这一支根本不建审查器。代价有两条：观察档对非流式
    /// 客户端一条都不记（而界面上写的是「照常检测、照常记录」），
    /// 拦截档更是被整个绕过去。
    /// **对所有上游一样**：切不切只看档位和规则的处置，不看上游是不是官方的
    wall: Option<tw_guard::tools::wall::Wall>,
    /// 审查的规则。上游给了整包、客户端要流时，转出来的那条流要按流的形状另看一遍
    tools: std::sync::Arc<tw_guard::tools::rules::Rules>,
    inspect: tw_config::SecurityMode,
    /// 非流式要拦得住，body 就不能边收边发 —— 发出去了就收不回来。
    ///
    /// **这不是把流变成一次性交付**：客户端要的本来就是一整份 JSON，
    /// 它无论如何都得等完整 —— 它那边的 HTTP 栈同样要收齐才交给调用者。
    /// 整包转换（`convert_whole`）和整包收集（`collect`）本来就在攒，
    /// 只有剩下那条直通的路需要这一下。
    ///
    /// **不设大小上限。**设了就是一条绕过去的路：往响应里塞几 MB 无害
    /// 内容把体积顶过阈值，后面的工具调用就再也不会被看到了。而一次
    /// 非流式回答的体积由 `max_tokens` 封顶，十几万输出 token 也就几百
    /// KB —— 真正的风险不在这儿。整包转换那条路本来也是不封顶的。
    hold: bool,
    /// 整包那几条路攒着的 body
    whole: Vec<u8>,
    /// 工具调用命中的片段报出去之前怎么打码：和留档同一套（这个请求的规则和账本）。
    /// 命中的那一段是还原过占位符的，里面可能就是一把真的密钥
    redaction: crate::bodies::Redaction,
    /// 直通的 JSON 数组流发到哪儿了：开头的 `[` 发了没有、之后有没有发过元素。
    /// **切断时要把数组收好**（见 [`Relay::error_tail`]）
    array_opened: bool,
    array_element: bool,
    /// 发给客户端的最后一段停在帧的边界上（或者还什么都没发）。心跳只能插在这里
    at_boundary: bool,
    /// 认回答的最后一帧（见 `tw_dialect::convert::ends_answer`）：客户端收到的是成功的流时
    /// 按它收到的格式拆帧。认出来就扔掉
    last: Option<(tw_dialect::ir::Dialect, tw_dialect::frame::Decoder)>,
    /// 回答的最后一帧已经在发给客户端的字节里了
    said_all: bool,
    bus: tw_observe::EventBus,
    id: u64,
    provider: String,
    /// 回答钩子（见 [`crate::plugin::reply`]）。**排在转换之后、工具调用审查之前**：审查
    /// 看的是插件改过的那一版。范围内没有插件时是 None，整段零成本
    plugins: Option<ReplyStage>,
    /// 回答里的模型名换回客户端用的名称（见 [`crate::answer_model`]）。**排在转换之后、
    /// 回答钩子之前**：改的是客户端那种格式的字段，插件补出来的帧抄到的已经是换过的。
    /// 发出去的就是客户端要的那个名称（绝大多数请求）时是 None，整段零成本
    rename: Option<crate::answer_model::Body>,
    /// 回答正文的内容过滤（见 [`tw_guard::content::answer`]）。**排在回答钩子之后、工具调用
    /// 审查之前**：查的是插件改过、客户端将要看到的那一版。没有查回答的规则时是 None，整段
    /// 零成本
    answer: Option<Answering>,
    /// 客户端收到的格式
    client: tw_dialect::ir::Dialect,
}

/// 回答正文的过滤在这条中继上怎么跑，和攒着的命中。
///
/// **命中在回答结束时报**（[`Relay::report_answer`]）；客户端中途走掉、流被丢掉时，丢掉的
/// 那一刻报（`Drop`）—— 命中了就要留下记录，哪怕回答没交完。
struct Answering {
    filter: crate::guard::AnswerFilter,
    /// 流着的回答边流边改；整包的、上游给整包客户端要流的是 None，收尾时一次处理。被工具调用
    /// 审查切断之后也是 None：切断之后一个字都不再发
    stream: Option<tw_guard::content::answer::Body>,
    /// 攒着、还没报的命中
    hits: Vec<tw_guard::content::answer::AnswerHit>,
    bus: tw_observe::EventBus,
    id: u64,
    provider: String,
    redaction: crate::bodies::Redaction,
}

impl Answering {
    /// 流里的命中收进来
    fn harvest(&mut self) {
        if let Some(b) = self.stream.as_mut() {
            self.hits.extend(b.take_hits());
        }
    }

    fn report(&mut self) {
        self.harvest();
        let hits = std::mem::take(&mut self.hits);
        crate::guard::report_answer(&self.bus, self.id, &self.provider, hits, &self.redaction);
    }
}

impl Drop for Answering {
    fn drop(&mut self) {
        self.report();
    }
}

/// 回答钩子在这条中继上怎么跑。
enum ReplyStage {
    /// 边流边改
    Stream(crate::plugin::reply::Stream),
    /// 整包：收齐了改那一份
    Whole(crate::plugin::reply::Chain),
    /// 上游给了整包、客户端要流：收尾时转出来的整条流过一遍
    AtFinish(crate::plugin::reply::Stream),
}

impl Relay {
    #[allow(clippy::too_many_arguments)]
    fn new(
        state: &AppState,
        rt: &Runtime,
        plan: Plan,
        ledger: &tw_guard::redact::replace::Ledger,
        session: Option<tw_dialect::convert::Session>,
        provider: &tw_config::Provider,
        id: u64,
        upstream_dialect: tw_dialect::ir::Dialect,
        plugins: Option<crate::plugin::reply::Chain>,
        rename: Option<crate::answer_model::Rename>,
        answer: Option<crate::guard::AnswerFilter>,
    ) -> Self {
        // 还原看的是**上游的原话**（转换之前），所以按上游的格式认帧
        let restorer = tw_guard::redact::sse::Body::new(ledger, plan.is_sse, upstream_dialect);
        let back = if plan.convert_stream {
            session.as_ref().map(|s| s.stream())
        } else {
            None
        };
        let collector = if plan.collect {
            session.as_ref().map(|s| s.collector())
        } else {
            None
        };
        let inspect = rt.config.security.inspect_tools.mode;
        // 档位切不了（监控）时，所有规则等调用收完再查：记下的是完整的参数
        let wall = if !inspect.detects() {
            None
        } else if plan.client_sse {
            Some(tw_guard::tools::wall::Wall::new(rt.tools.clone()).cut_early(inspect.acts()))
        } else if plan.client_json_stream {
            Some(
                tw_guard::tools::wall::Wall::json_array(rt.tools.clone()).cut_early(inspect.acts()),
            )
        } else {
            Some(tw_guard::tools::wall::Wall::json_body(rt.tools.clone()))
        };
        // 回答钩子按客户端收到的样子分：流的边流边改，整包的收齐了再改
        use crate::plugin::reply::{Framing, Stream};
        let plugins = plugins.map(|chain| {
            let framing = |sse: bool| {
                if sse {
                    Framing::Sse
                } else {
                    Framing::JsonArray
                }
            };
            if plan.convert_stream
                || (session.is_none() && (plan.is_sse || plan.client_json_stream))
            {
                ReplyStage::Stream(Stream::new(chain, framing(plan.client_sse)))
            } else if let (true, Some(s)) = (plan.convert_whole, session.as_ref())
                && s.stream
                && plan.status.is_success()
            {
                ReplyStage::AtFinish(Stream::new(chain, framing(s.client_sse())))
            } else {
                ReplyStage::Whole(chain)
            }
        });
        // 客户端收到的格式：转换过的是会话里客户端那一种，直通的就是上游那一种
        let client = session.as_ref().map_or(upstream_dialect, |s| s.client);
        // 回答过滤按客户端收到的样子分：流的边流边改，整包的收齐了再改
        let answer = answer.map(|filter| Answering {
            stream: (plan.client_sse || plan.client_json_stream).then(|| {
                tw_guard::content::answer::Body::new(
                    filter.answer.clone(),
                    filter.acts,
                    client,
                    plan.client_sse,
                )
            }),
            filter,
            hits: Vec::new(),
            bus: state.bus.clone(),
            id,
            provider: provider.name.clone(),
            redaction: crate::bodies::Redaction {
                rules: rt.redact.clone(),
                ledger: ledger.clone(),
            },
        });
        // 整包要看完才发得出去：工具调用在整份里，看完之前一个字节都不能发。插件要改整包、
        // 回答过滤要查整包也一样，查完、改完了才知道发什么
        let hold =
            (wall.is_some() || matches!(plugins, Some(ReplyStage::Whole(_))) || answer.is_some())
                && plan.whole_body()
                && !plan.convert_whole
                && !plan.collect;
        let last =
            (plan.client_sse && plan.status.is_success()).then(|| (client, Default::default()));
        Self {
            plan,
            session,
            restorer,
            back,
            collector,
            wall,
            tools: rt.tools.clone(),
            inspect,
            hold,
            whole: Vec::new(),
            redaction: crate::bodies::Redaction {
                rules: rt.redact.clone(),
                ledger: ledger.clone(),
            },
            array_opened: false,
            array_element: false,
            at_boundary: true,
            last,
            said_all: false,
            bus: state.bus.clone(),
            id,
            provider: provider.name.clone(),
            plugins,
            rename: rename.map(crate::answer_model::Rename::body),
            answer,
            client,
        }
    }

    /// 处理上游的一块：返回现在该写给客户端的字节，以及插件出错、工具调用审查切断时的
    /// 那个错误。
    async fn chunk(&mut self, chunk: &[u8]) -> (Vec<u8>, Option<GatewayError>) {
        let out = self.restorer.process(chunk);
        // 翻译在还原之后、审查之前：**审查看的必须是客户端
        // 将要拿到的那一版**，而那一版是翻译过的
        let out = match self.back.as_mut() {
            Some(c) => c.process(&out),
            None => out,
        };
        // 整包那一条整个攒起来，最后转一次。**这不是缓冲流** ——
        // 整包响应本来就是一整个 body，客户端无论如何都要等它完整
        // （说的是别把 SSE 变成一次性交付，这里没有 SSE）
        if self.plan.convert_whole || self.hold {
            self.whole.extend_from_slice(&out);
            return (Vec::new(), None);
        }
        if let Some(c) = self.collector.as_mut() {
            c.process(&out);
            return (Vec::new(), None);
        }
        // 模型名换回客户端用的名称：只扣住读到一半的那个名字，别的照发
        let out = match self.rename.as_mut() {
            Some(r) => r.feed(&out),
            None => out,
        };
        // 回答钩子：插件改过的才是客户端将要看到的那一版
        let (out, failed) = match self.plugins.as_mut() {
            Some(ReplyStage::Stream(s)) => s.feed(&out).await,
            _ => (out, None),
        };
        // 回答正文的过滤：扣住可能还会长成一处命中的那一截，命中的字不发
        let out = match self.answer.as_mut().and_then(|a| a.stream.as_mut()) {
            Some(b) => b.process(&out),
            None => out,
        };
        let (out, cut) = self.guard(out);
        (out, cut.or(failed))
    }

    /// 回答过滤的收尾：流的补上扣着的尾巴，整包的这时才查、才改。`tail` 是回答钩子之后的
    /// 那一段，返回客户端将要收到的
    fn answer_tail(&mut self, tail: Vec<u8>, broke: bool) -> Vec<u8> {
        let Some(a) = self.answer.as_mut() else {
            return tail;
        };
        if let Some(b) = a.stream.as_mut() {
            // 断了也补：扣着的是模型说过的字
            let mut out = b.process(&tail);
            out.extend(b.flush());
            a.harvest();
            return out;
        }
        if broke || tail.is_empty() || !self.plan.status.is_success() {
            return tail;
        }
        // 上游给了整包、客户端要流：写给客户端的是转出来的流，按流的形状查
        let streamed = self
            .session
            .as_ref()
            .filter(|s| self.plan.convert_whole && s.stream)
            .map(|s| s.client_sse());
        match streamed {
            Some(sse) => {
                let mut b = tw_guard::content::answer::Body::new(
                    a.filter.answer.clone(),
                    a.filter.acts,
                    self.client,
                    sse,
                );
                let mut out = b.process(&tail);
                out.extend(b.flush());
                a.hits.extend(b.take_hits());
                out
            }
            None => {
                let (changed, hits) = tw_guard::content::answer::whole(
                    &a.filter.answer,
                    a.filter.acts,
                    self.client,
                    &tail,
                );
                a.hits.extend(hits);
                changed.unwrap_or(tail)
            }
        }
    }

    /// 回答里的命中报出去（见 [`Answering`]）
    fn report_answer(&mut self) {
        if let Some(a) = self.answer.as_mut() {
            a.report();
        }
    }

    /// 工具调用审查：看的是客户端将要收到的这一段
    fn guard(&mut self, out: Vec<u8>) -> (Vec<u8>, Option<GatewayError>) {
        // **审查的是客户端将要看到的那一版**（还原之后的），
        // 因为那才是它真正会去执行的东西
        if let Some(cut) = self.wall_cut(&out) {
            return cut;
        }
        (out, None)
    }

    /// 工具调用审查这一块。切断的话返回该发的前缀和那个错误
    fn wall_cut(&mut self, out: &[u8]) -> Option<(Vec<u8>, Option<GatewayError>)> {
        let hits = self.wall.as_mut()?.feed(out);
        for v in hits {
            if let Some(err) = self.hit(&v) {
                // **命中那一帧之前的内容照常发。**模型在动手之前
                // 通常先说了几句正常的话，一起吞掉的话用户看到的
                // 是「什么都没发生然后报错了」。而从那一帧起一个
                // 字节都不发 —— 「尽力阻断」的要点是客户端拼不出
                // 完整的工具调用
                let safe = v.safe_prefix.min(out.len());
                return Some((out[..safe].to_vec(), Some(err)));
            }
        }
        None
    }

    /// 流好好走完了：Chat 的调用这时才算收完（没写 `finish_reason`、也没发 `[DONE]` 的
    /// 上游，见 [`tw_guard::tools::wall::Wall::finish`]）。切断的话交回那个错误
    fn wall_finish(&mut self) -> Option<GatewayError> {
        let hits = self.wall.as_mut()?.finish();
        hits.iter().find_map(|v| self.hit(v))
    }

    /// 流上的一处命中：报出去。规则是切断、档位是拦截的话，交回告诉客户端的那个错误
    fn hit(&mut self, v: &tw_guard::tools::wall::Verdict) -> Option<GatewayError> {
        // 规则是切断 + 拦截档 = 切断
        let blocked = v.cut && self.inspect.acts();
        // **句子不说这个调用出自谁。**审查看的是最后交给客户端的那一份回答，
        // 里面的工具调用不一定是上游给的 —— 有工具调用权限的插件也能造、能改。
        // 上游照样在 `upstream` 参数和事件里，只是不当成调用的出处
        let err = blocked.then(|| {
            GatewayError::denied(msg!(
                "gw.toolcall.response_cut",
                upstream = self.provider.clone(), tool = v.tool.clone(),
                rule = v.rule.clone(), name = v.name.clone(), why = v.why.clone() =>
                "The answer contained a {tool} call that matched rule “{name}”{}, \
                 so the response was cut off.",
                because(&v.why)
            ))
        });
        self.bus.emit(flagged(
            self.id,
            &self.provider,
            v,
            blocked,
            &self.redaction,
            err.as_ref().map(|e| &e.detail),
        ));
        if let Some(err) = err {
            tracing::warn!(
                provider = %self.provider, tool = %v.tool, rule = %v.rule,
                "cut the response stream: a tool call in the answer matched a cut rule"
            );
            // 切断之后回答过滤不再补任何字：攒着的命中留着报
            if let Some(a) = self.answer.as_mut() {
                a.harvest();
                a.stream = None;
            }
            return Some(err);
        }
        None
    }

    /// 流走完了（或者断了）：吐出扣住的尾巴，**在结束事件之前** —— 否则最后
    /// 几个字节会掉在流的外面。整包的那几条路在这里转换、收齐、审查。
    ///
    /// 返回要写给客户端的尾巴，和非流式审查扣下整份 body 时的那个错误。
    async fn finish(&mut self, broke: bool) -> (Vec<u8>, Option<GatewayError>) {
        let status = self.plan.status;
        // 边收边发的那几条路（`chunk` 里一块一块过审查的）。整包、收齐再写的不算
        let streamed_through = !(self.plan.convert_whole || self.hold) && self.collector.is_none();
        let tail = self.restorer.flush();
        let tail = match (&self.session, self.back.as_mut()) {
            (Some(s), None) if self.plan.convert_whole => {
                if broke {
                    // 半截的整包转不出任何有意义的东西，由下面的错误收尾
                    Vec::new()
                } else {
                    self.whole.extend_from_slice(&tail);
                    // Some compatible APIs put an error inside HTTP 200. A
                    // mode conversion must not turn it into an empty answer.
                    if status.is_success()
                        && let Some(message) =
                            tw_dialect::convert::error_message(s.upstream, &self.whole)
                    {
                        let message: String = message.chars().take(500).collect();
                        return (
                            Vec::new(),
                            Some(GatewayError::upstream(msg!(
                                "gw.upstream.response_error", upstream = self.provider.clone(), message = message =>
                                "Upstream `{upstream}` returned an error in the response: {message}"
                            ))),
                        );
                    }
                    if !status.is_success() {
                        s.error(status.as_u16(), &self.whole)
                    } else if s.stream {
                        s.stream_from_whole(&self.whole)
                            .unwrap_or_else(|| self.whole.clone())
                    } else {
                        // 转不动就原样交给客户端 —— 那是上游的原话，比我们编的任何
                        // 东西都有用
                        s.response(&self.whole)
                            .unwrap_or_else(|| self.whole.clone())
                    }
                }
            }
            (Some(s), None) if self.plan.collect => match self.collector.take() {
                Some(mut c) if !broke => {
                    c.process(&tail);
                    match c.finish() {
                        Ok(body) => body,
                        // 上游在流里报了错：按客户端的格式说出来
                        Err(why) => tw_dialect::convert::error_body(s.client, 502, &why),
                    }
                }
                // 半截的流收不出完整的回答，由下面的错误收尾
                _ => Vec::new(),
            },
            // 攒着等整份看完的那条直通路：尾巴接上，整份交给下面
            _ if self.hold => {
                if broke {
                    // 半截的整包交不出去，由下面的错误收尾
                    Vec::new()
                } else {
                    self.whole.extend_from_slice(&tail);
                    std::mem::take(&mut self.whole)
                }
            }
            (_, Some(c)) => {
                let mut t = c.process(&tail);
                // **收尾必须补上**：客户端等着结束帧（Anthropic 的 message_stop、
                // Chat 的 [DONE]），少了会一直等。中途断了的由下面按错误收尾
                if !broke {
                    t.extend(c.finish());
                }
                t
            }
            _ => tail,
        };
        // 模型名：整包的这时才见到，流的补上扣着的那半个名字
        let tail = self.renamed(tail);
        // 回答钩子的收尾：流的补上扣着的，整包的这时才改
        let (tail, failed, hooked) = match self.plugins.as_mut() {
            None => (tail, None, false),
            Some(ReplyStage::Stream(s)) => {
                let (mut out, failed) = s.feed(&tail).await;
                let failed = match failed {
                    Some(e) => Some(e),
                    None => {
                        let (more, failed) = s.finish(broke).await;
                        out.extend(more);
                        failed
                    }
                };
                (out, failed, true)
            }
            Some(ReplyStage::AtFinish(s)) if !broke && status.is_success() => {
                let (mut out, failed) = s.feed(&tail).await;
                let failed = match failed {
                    Some(e) => Some(e),
                    None => {
                        let (more, failed) = s.finish(false).await;
                        out.extend(more);
                        failed
                    }
                };
                if let Some(e) = failed {
                    // 出错之前插件交出来的，照样过一遍回答过滤
                    return (self.answer_tail(out, false), Some(e));
                }
                (out, None, false)
            }
            Some(ReplyStage::Whole(c)) if !broke && status.is_success() && !tail.is_empty() => {
                match crate::plugin::reply::whole(c, &tail).await {
                    Ok(b) => (b, None, false),
                    // 整份还一个字节都没发：换成错误
                    Err(e) => return (Vec::new(), Some(e)),
                }
            }
            Some(ReplyStage::Whole(c)) => {
                c.finish();
                (tail, None, false)
            }
            Some(ReplyStage::AtFinish(s)) => {
                let _ = s.finish(true).await;
                (tail, None, false)
            }
        };
        // 回答正文的过滤：插件改过的才是客户端将要看到的；审查看的是过滤之后的
        let tail = self.answer_tail(tail, broke);
        // 插件在收尾时补出来的（扣着的文字、攒着的工具调用）也要过审查。插件出错的，出错
        // 之前能发的过一遍审查，再报这个错。**流的尾巴也一样**：还原器扣着的那几个字节、
        // 转换器补的收尾帧（`content_block_stop`、`[DONE]`）—— 工具调用收完就在这一刻
        let tail = if hooked || streamed_through {
            let (out, cut) = self.guard(tail);
            if let Some(e) = cut.or(failed) {
                return (out, Some(e));
            }
            out
        } else {
            tail
        };
        // 流好好走完：没等到结束帧的 Chat 调用这时才算收完。要切断的话尾巴不发 ——
        // 客户端是在流结束时拿去执行的
        if streamed_through
            && !broke
            && let Some(e) = self.wall_finish()
        {
            return (Vec::new(), Some(e));
        }
        /*
          非流式：**整份到手了才看得见工具调用，而它一个字节都还没发出去。**

          流式那条路只能「尽力阻断」—— 首字节早发了，能做的是从命中的
          那一帧起不再发。这里不一样：要么整份发出去，要么一份都不发，
          所以拦得干净。代价是状态码已经随响应头走了，改不动 —— body
          里换成错误体，和 `sse_frame` 在流上扮演的是同一个角色。
        */
        // 上游给了整包、客户端要流：写给客户端的是转出来的流，按流的形状看。**一个字节都
        // 还没发**，命中了整份不发 —— 以前这条路按整包去解析一条流，什么都看不见
        let streamed = self
            .session
            .as_ref()
            .filter(|s| self.plan.convert_whole && s.stream)
            .map(|s| s.client_sse());
        if let (Some(sse), true, true, true) =
            (streamed, self.wall.is_some(), !broke, status.is_success())
        {
            let w = if sse {
                tw_guard::tools::wall::Wall::new(self.tools.clone())
            } else {
                tw_guard::tools::wall::Wall::json_array(self.tools.clone())
            };
            // 一个字节都还没发：所有规则等调用收完按全文查，记下的是完整的参数
            let mut w = w.cut_early(false);
            let mut hits = w.feed(&tail);
            hits.extend(w.finish());
            for v in hits {
                if let Some(err) = self.flag(&v) {
                    return (Vec::new(), Some(err));
                }
            }
        } else if self.plan.whole_body()
            && !broke
            && status.is_success()
            && let Some(w) = self.wall.as_mut()
        {
            for v in w.whole(&tail) {
                if let Some(err) = self.flag(&v) {
                    return (Vec::new(), Some(err));
                }
            }
        }
        (tail, None)
    }

    /// 整份扣着的回答里一个命中规则的工具调用：报出去，要切断的话交回告诉客户端的那个错误
    /// （整份不发，见 [`withheld`]）
    fn flag(&self, v: &tw_guard::tools::wall::Verdict) -> Option<GatewayError> {
        let blocked = v.cut && self.inspect.acts();
        let err = blocked.then(|| withheld(&self.provider, v));
        self.bus.emit(flagged(
            self.id,
            &self.provider,
            v,
            blocked,
            &self.redaction,
            err.as_ref().map(|e| &e.detail),
        ));
        if err.is_some() {
            tracing::warn!(
                provider = %self.provider, tool = %v.tool, rule = %v.rule,
                "withheld the response: a tool call in the answer matched a cut rule"
            );
        }
        err
    }

    /// 切断之后的收尾经过回答钩子那一层：不再交给插件，但 JSON 数组要按那一层发过的
    /// 重新接好
    fn plugins_tail(&mut self, frame: &[u8]) -> Vec<u8> {
        match self.plugins.as_mut() {
            Some(ReplyStage::Stream(s)) | Some(ReplyStage::AtFinish(s)) => s.tail(frame),
            _ => frame.to_vec(),
        }
    }

    /// 记下发给客户端的这一段：停没停在帧的边界上（心跳要看），回答的最后一帧在不在里面
    /// （结局要看，见 `Ending::delivered`）。直通的 JSON 数组流还要记数组发到哪儿了：切断的
    /// 位置总在元素边界上（分隔符算在后面那个元素上），所以只要知道 `[` 之后有没有过 `{`
    fn sent(&mut self, out: &[u8]) {
        if !out.is_empty() {
            self.at_boundary = out.ends_with(b"\n\n") || out.ends_with(b"\r\n\r\n");
        }
        if let Some((client, frames)) = self.last.as_mut()
            && frames
                .feed(out)
                .iter()
                .any(|f| tw_dialect::convert::ends_answer(*client, f))
        {
            self.last = None;
            self.said_all = true;
        }
        if !self.plan.client_json_stream || self.session.is_some() {
            return;
        }
        for b in out {
            match b {
                b'[' if !self.array_opened => self.array_opened = true,
                b'{' if self.array_opened => {
                    self.array_element = true;
                    return;
                }
                _ => {}
            }
        }
    }

    /// 现在插一帧会不会拆坏客户端正在收的那一帧。
    fn between_frames(&self) -> bool {
        self.at_boundary
    }

    /// 收尾的一段过一遍模型名的改写，扣着的一起交出去
    fn renamed(&mut self, tail: Vec<u8>) -> Vec<u8> {
        match self.rename.as_mut() {
            Some(r) => {
                let mut out = r.feed(&tail);
                out.extend(r.flush());
                out
            }
            None => tail,
        }
    }

    /// 流断了之后还能对客户端说的最后一句：按它收到的格式收尾。转换过的流收尾时写的
    /// 外壳（Responses 的 `response.failed`）带着模型名，和前面的帧一样换过
    fn error_tail(&mut self, err: &GatewayError) -> Option<Vec<u8>> {
        let frame = self.error_frame(err)?;
        Some(self.renamed(frame))
    }

    fn error_frame(&mut self, err: &GatewayError) -> Option<Vec<u8>> {
        if let Some(c) = self.back.as_mut() {
            // 转换过的流按客户端的格式收尾。生成太慢的按它的状态码写（503：客户端认作过载、会
            // 重试）；别的照旧
            let said = format!("[ThinkWatch] {}", err.message());
            Some(match err.source {
                crate::error::Source::Slow => c.fail_with(err.status().as_u16(), &said),
                _ => c.fail(&said),
            })
        } else if let (true, Some(s)) = (self.plan.collect, self.session.as_ref()) {
            // 要收齐的整包一个字节都还没发：按客户端的格式回一个错误体
            Some(tw_dialect::convert::error_body(
                s.client,
                502,
                &format!("[ThinkWatch] {}", err.message()),
            ))
        } else if let (true, Some(s)) = (self.plan.convert_whole, self.session.as_ref()) {
            // 整包转换那条路一个字节都还没发：客户端要流就写一个错误帧，要整包就写错误体
            Some(if s.stream && self.plan.status.is_success() {
                err.sse_frame().into_bytes()
            } else {
                err.body_bytes()
            })
        } else if self.plan.is_sse && self.session.is_none() {
            Some(err.sse_frame().into_bytes())
        } else if self.plan.client_json_stream && self.session.is_none() {
            // 直通的 Gemini JSON 数组：**补一个错误元素再把数组收上**，客户端拿到的
            // 是一个完整的数组、最后一个元素是错误，而不是半截 JSON
            let mut out = Vec::new();
            if !self.array_opened {
                out.push(b'[');
            } else if self.array_element {
                out.extend_from_slice(b",\r\n");
            }
            out.extend(err.body_bytes());
            out.push(b']');
            Some(out)
        } else if self.hold {
            // 整份攒着的那条路：body 还没发，整个换成错误体
            Some(err.body_bytes())
        } else {
            None
        }
    }
}

/// 整份扣下的回答报给客户端的那一句。和流式那句一样**不说调用出自谁**（见
/// [`Relay::wall_cut`]）：有工具调用权限的插件也能造、能改回答里的调用
fn withheld(provider: &str, v: &tw_guard::tools::wall::Verdict) -> GatewayError {
    GatewayError::denied(msg!(
        "gw.toolcall.response_withheld",
        upstream = provider, tool = v.tool.clone(),
        rule = v.rule.clone(), name = v.name.clone(), why = v.why.clone() =>
        "The answer contained a {tool} call that matched rule “{name}”{}, \
         so the response was withheld.",
        because(&v.why)
    ))
}

/// Bedrock 的流断在半路：帧坏了，或者上游在流里报了异常（半路被限流之类）。
///
/// 异常名决定这是哪一种错：限流按限流报，客户端才知道该退避而不是换一家；其余的按
/// 上游出错报。**流里的异常不带账号信息**（限流、校验、服务不可用这些），原话照说，
/// 太长的截断。
fn stream_error(upstream: &str, e: tw_bedrock::eventstream::StreamError) -> GatewayError {
    use tw_bedrock::eventstream::StreamError;
    match e {
        StreamError::Malformed(detail) => GatewayError::upstream(msg!(
            "gw.upstream.eventstream_broken", upstream = upstream, detail = detail =>
            "Upstream `{upstream}` sent a damaged AWS eventstream frame: {detail}"
        )),
        StreamError::Upstream { kind, message } => {
            let message: String = message.chars().take(500).collect();
            let detail = msg!(
                "gw.upstream.stream_exception",
                upstream = upstream, kind = kind.clone(), message = message =>
                "Upstream `{upstream}` ended the stream with {kind}: {message}"
            );
            if tw_bedrock::error::status_of(&kind) == 429 {
                GatewayError::rate_limited(detail)
            } else {
                GatewayError::upstream(detail)
            }
        }
    }
}
