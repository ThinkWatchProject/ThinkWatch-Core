//! ChatGPT HTTP turn continuity. A native caller echoes an opaque header. Messages
//! callers echo the tool calls instead. Never use a session/cache key alone to
//! select a turn: sibling requests can share both.
use futures::StreamExt;
use http::{HeaderMap, HeaderValue};
use http_body_util::BodyExt;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tw_dialect::ir::Dialect;

pub const HEADER: &str = "x-codex-turn-state";
pub const TTL_SECS: u32 = 600;
const MAX_CALLS: usize = 128;

fn digest(fields: &[&str]) -> String {
    let mut h = blake3::Hasher::new();
    for v in fields {
        h.update(&(v.len() as u64).to_le_bytes());
        h.update(v.as_bytes());
    }
    h.finalize().to_hex().to_string()
}

fn valid(v: &str) -> bool {
    !v.trim().is_empty() && v.len() <= 4096 && v.bytes().all(|b| (32..127).contains(&b))
}

pub fn header(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(HEADER).iter();
    let v = values.next()?.to_str().ok()?;
    (values.next().is_none() && valid(v)).then_some(v)
}

fn calls(mut ids: Vec<&str>) -> Option<String> {
    if ids.is_empty() || ids.len() > MAX_CALLS || ids.iter().any(|id| !valid(id)) {
        return None;
    }
    ids.sort_unstable();
    if ids.windows(2).any(|w| w[0] == w[1]) {
        return None;
    }
    Some(digest(&ids))
}

// Only a pure result message completing the immediately preceding assistant
// batch is a continuation. Missing, duplicate, or unrelated calls fail closed.
fn results(body: &Value) -> Option<String> {
    let [.., a, u] = body["messages"].as_array()?.as_slice() else {
        return None;
    };
    if a["role"] != "assistant" || u["role"] != "user" {
        return None;
    }
    let issued = calls(
        a["content"]
            .as_array()?
            .iter()
            .filter(|p| p["type"] == "tool_use")
            .map(|p| p["id"].as_str())
            .collect::<Option<_>>()?,
    )?;
    let returned = calls(
        u["content"]
            .as_array()?
            .iter()
            .map(|p| {
                if p["type"] != "tool_result" {
                    return None;
                }
                p["tool_use_id"].as_str()
            })
            .collect::<Option<_>>()?,
    )?;
    (issued == returned).then_some(issued)
}

#[derive(Clone)]
pub struct Turn {
    scope: String,
    native: bool,
    prior: Option<String>,
}

impl std::fmt::Debug for Turn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Turn")
            .field("native", &self.native)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Binding {
    pub provider: String,
    owner: String,
    // Native state remains with the client. Only translated calls need escrow.
    token: Option<String>,
}

pub trait Store: Clone + Send + Sync + 'static {
    fn load(&self, key: &str) -> impl Future<Output = Option<Binding>> + Send;
    fn save(&self, key: String, binding: Binding) -> impl Future<Output = ()> + Send;
}

type Entries = HashMap<String, (Instant, Binding)>;

#[derive(Clone, Default)]
pub(crate) struct Memory(Arc<Mutex<Entries>>);

impl Store for Memory {
    async fn load(&self, key: &str) -> Option<Binding> {
        let mut map = self.0.lock().ok()?;
        let (expires, b) = map.get(key)?;
        if Instant::now() < *expires {
            return Some(b.clone());
        }
        map.remove(key);
        None
    }
    async fn save(&self, key: String, binding: Binding) {
        let Ok(mut map) = self.0.lock() else { return };
        let now = Instant::now();
        if map.len() >= 4096 {
            map.retain(|_, (until, _)| *until > now);
            if map.len() >= 4096
                && let Some(first) = map.keys().next().cloned()
            {
                map.remove(&first);
            }
        }
        map.insert(key, (now + Duration::from_secs(TTL_SECS.into()), binding));
    }
}

fn owner(headers: &[(String, String)]) -> Option<String> {
    // A provider can be re-authorized in place. Without an account id bind to
    // the access token itself, losing continuity harmlessly on rotation.
    for key in [crate::chatgpt::ACCOUNT_HEADER, "authorization"] {
        if let Some((_, v)) = headers
            .iter()
            .find(|(k, v)| k.eq_ignore_ascii_case(key) && !v.is_empty())
        {
            return Some(digest(&[key, v]));
        }
    }
    None
}

impl Turn {
    pub fn new(
        dialect: Dialect,
        caller: &str,
        session: &str,
        headers: &HeaderMap,
        body: &Value,
    ) -> Option<Self> {
        let model = body.get("model")?.as_str()?;
        if caller.is_empty() || session.is_empty() {
            return None;
        }
        let (kind, prior) = match dialect {
            Dialect::Responses => ("responses", header(headers).map(|v| digest(&[v]))),
            Dialect::Anthropic => ("messages", results(body)),
            _ => return None,
        };
        Some(Self {
            scope: digest(&[kind, caller, session, model]),
            native: dialect == Dialect::Responses,
            prior,
        })
    }

    fn key(&self, id: &str) -> String {
        digest(&[&self.scope, id])
    }

    pub async fn previous(&self, store: &impl Store) -> Option<Binding> {
        store.load(&self.key(self.prior.as_deref()?)).await
    }

    pub fn resume(
        &self,
        previous: &Binding,
        provider: &str,
        auth: &[(String, String)],
        headers: &HeaderMap,
    ) -> Option<HeaderValue> {
        if previous.provider != provider || previous.owner != owner(auth)? {
            return None;
        }
        let v = if self.native {
            let v = header(headers)?;
            if self.prior.as_ref() != Some(&digest(&[v])) {
                return None;
            }
            v
        } else {
            previous.token.as_deref()?
        };
        if !valid(v) {
            return None;
        }
        let mut value = HeaderValue::from_str(v).ok()?;
        value.set_sensitive(true);
        Some(value)
    }

    /// Observe the successful upstream SSE before dialect conversion. Save
    /// before yielding the terminal frame: clients need not read through EOF.
    pub async fn observe(
        &self,
        store: impl Store,
        provider: &str,
        auth: &[(String, String)],
        mut response: reqwest::Response,
    ) -> reqwest::Response {
        let state = header(response.headers()).map(str::to_owned);
        response.headers_mut().remove(HEADER);
        let (Some(token), Some(owner)) = (state, owner(auth)) else {
            return response;
        };
        if !response.status().is_success() {
            return response;
        }
        let mut binding = Binding {
            provider: provider.into(),
            owner,
            token: None,
        };
        if self.native {
            store.save(self.key(&digest(&[&token])), binding).await;
            if let Ok(mut h) = HeaderValue::from_str(&token) {
                h.set_sensitive(true);
                response.headers_mut().insert(HEADER, h);
            }
            return response;
        }
        binding.token = Some(token);
        let turn = self.clone();
        let r: http::Response<reqwest::Body> = response.into();
        let (parts, body) = r.into_parts();
        let mut source = body.into_data_stream();
        let stream = async_stream::stream! {
            let mut scan=Some(Batch::default());
            while let Some(chunk)=source.next().await{
                if let (Some(batch),Ok(data))=(&mut scan,&chunk){
                    match batch.feed(data){
                        Ok(Some(id))=>{
                            store.save(turn.key(&id),binding.clone()).await;
                            scan=None;
                        }
                        Err(())=>scan=None,
                        Ok(None)=>{}
                    }
                }
                yield chunk;
            }
        };
        reqwest::Response::from(http::Response::from_parts(
            parts,
            reqwest::Body::wrap_stream(stream),
        ))
    }
}

#[derive(Default)]
struct Batch {
    decoder: tw_dialect::frame::Decoder,
    bytes: usize,
    ids: Vec<String>,
}
impl Batch {
    fn feed(&mut self, data: &[u8]) -> Result<Option<String>, ()> {
        // Bound the extra observer even on malformed or unterminated SSE.
        self.bytes += data.len();
        if self.bytes > 4 * 1024 * 1024 {
            return Err(());
        }
        for frame in self.decoder.feed(data) {
            let Ok(v) = serde_json::from_str::<Value>(&frame.data) else {
                continue;
            };
            match v["type"].as_str() {
                Some("response.output_item.done") if v["item"]["type"] == "function_call" => {
                    if self.ids.len() >= MAX_CALLS {
                        return Err(());
                    }
                    self.ids
                        .push(v["item"]["call_id"].as_str().ok_or(())?.into());
                }
                Some("response.completed") => {
                    let response = &v["response"];
                    if response["status"]
                        .as_str()
                        .is_some_and(|s| s != "completed")
                    {
                        return Err(());
                    }
                    let seen = calls(self.ids.iter().map(String::as_str).collect());
                    if let Some(items) = response["output"].as_array() {
                        let final_ids = calls(
                            items
                                .iter()
                                .filter(|p| p["type"] == "function_call")
                                .map(|p| p["call_id"].as_str())
                                .collect::<Option<_>>()
                                .ok_or(())?,
                        );
                        if seen.is_some() && seen != final_ids {
                            return Err(());
                        }
                        return final_ids.map(Some).ok_or(());
                    }
                    return seen.map(Some).ok_or(());
                }
                Some("response.failed" | "response.incomplete" | "error") => return Err(()),
                _ => {}
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn messages(ids: &[&str]) -> Value {
        let tools = ids
            .iter()
            .map(|id| json!({"type":"tool_use","id":id}))
            .collect::<Vec<_>>();
        let results = ids
            .iter()
            .rev()
            .map(|id| json!({"type":"tool_result","tool_use_id":id}))
            .collect::<Vec<_>>();
        json!({"model":"gpt","messages":[{"role":"assistant","content":tools},{"role":"user","content":results}]})
    }
    #[test]
    fn require_an_exact_batch_and_no_new_user_text() {
        assert_eq!(results(&messages(&["a", "b"])), calls(vec!["b", "a"]));
        assert!(results(&messages(&["a", "a"])).is_none());
        let mut v = messages(&["a", "b"]);
        v["messages"][1]["content"][0] = json!({"type":"text","text":"new turn"});
        assert!(results(&v).is_none());
        v["messages"][1]["content"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        assert!(results(&v).is_none());
        let mut h = HeaderMap::new();
        h.append(HEADER, "a".parse().unwrap());
        h.append(HEADER, "b".parse().unwrap());
        assert!(header(&h).is_none());
    }
    #[tokio::test]
    async fn siblings_accounts_and_callers_do_not_inherit_state() {
        let store = Memory::default();
        let h = HeaderMap::new();
        let turn = |c, s, v: &Value| Turn::new(Dialect::Anthropic, c, s, &h, v).unwrap();
        let auth = vec![("chatgpt-account-id".to_string(), "a".to_string())];
        let response=http::Response::builder().header(HEADER,"opaque")
            .body(reqwest::Body::from("data: {\"type\":\"response.completed\",\"response\":{\"output\":[{\"type\":\"function_call\",\"call_id\":\"x\"},{\"type\":\"function_call\",\"call_id\":\"y\"}]}}\n\n")).unwrap();
        let first = turn("c", "s", &json!({"model":"gpt"}));
        let r = first
            .observe(store.clone(), "p", &auth, response.into())
            .await;
        assert!(header(r.headers()).is_none());
        r.bytes().await.unwrap();
        let v = messages(&["y", "x"]);
        let t = turn("c", "s", &v);
        let b = t.previous(&store).await.unwrap();
        assert_eq!(t.resume(&b, "p", &auth, &h).unwrap(), "opaque");
        assert!(t.resume(&b, "q", &auth, &h).is_none());
        assert!(
            t.resume(&b, "p", &[("chatgpt-account-id".into(), "b".into())], &h)
                .is_none()
        );
        for other in [
            turn("c", "s", &messages(&["x"])),
            turn("d", "s", &v),
            turn("c", "other", &v),
        ] {
            assert!(other.previous(&store).await.is_none());
        }
        store.0.lock().unwrap().values_mut().next().unwrap().0 = Instant::now();
        assert!(t.previous(&store).await.is_none());
    }
    #[test]
    fn fragmented_events_commit_only_on_success() {
        let mut b = Batch::default();
        for byte in b"data: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"function_call\",\"call_id\":\"a\"}}\n\n" {
            assert_eq!(b.feed(&[*byte]),Ok(None));
        }
        assert_eq!(
            b.feed(b"data: {\"type\":\"response.completed\"}\n\n"),
            Ok(calls(vec!["a"]))
        );
        assert!(
            Batch::default()
                .feed(b"data: {\"type\":\"response.failed\"}\n\n")
                .is_err()
        );
    }
}
