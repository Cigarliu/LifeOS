//! Strictly separate secrets and endpoints. There is no URL, tool, callback,
//! system state or role selected by the observations or generated answers.
use crate::decision_lab::{Failure, Provider, INSTRUCTIONS, RUBRIC};
use reqwest::{
    header::{self, HeaderValue},
    redirect::Policy,
    Client, Url,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const MAX_BODY: usize = 64 * 1024;
const JEV: &str = "https://api.typesafe.ai/v1/systemone";
const JEV_MODEL: &str = "jev-latest";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Protocol {
    Chat,
    SystemOne,
}
pub struct Config {
    kind: Protocol,
    url: Url,
    key: Option<HeaderValue>,
    model: String,
}

fn auth(key: String) -> Result<Option<HeaderValue>, &'static str> {
    let key = key.trim();
    if key.is_empty() {
        return Ok(None);
    }
    if key.len() > 2048 || !key.bytes().all(|s| s.is_ascii_graphic()) {
        return Err("密钥格式无效");
    }
    let mut header = HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| "密钥格式无效")?;
    header.set_sensitive(true);
    Ok(Some(header))
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

impl Config {
    pub fn small_env() -> Result<Self, &'static str> {
        Self::small(
            env("LIFEOS_LAB_URL"),
            env("LIFEOS_LAB_MODEL"),
            env("LIFEOS_LAB_KEY"),
        )
    }
    pub fn jev_env() -> Result<Self, &'static str> {
        Self::jev(env("TYPESAFE_API_KEY"))
    }
    pub fn small(base: String, model: String, key: String) -> Result<Self, &'static str> {
        let mut url = Url::parse(base.trim())
            .map_err(|_| "请输入小模型的 OpenAI 兼容 API 根地址，如 http://127.0.0.1:8000/v1")?;
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.has_host()
            || base.len() > 512
        {
            return Err("地址不得含账号、密钥、查询参数或片段");
        }
        let ip = url
            .host_str()
            .unwrap_or("")
            .parse::<std::net::Ipv4Addr>()
            .ok();
        let loopback = matches!(url.host_str(), Some("localhost" | "[::1]"))
            || ip.is_some_and(|v| v.is_loopback());
        let lan = ip.is_some_and(|v| v.is_private());
        let key = auth(key)?;
        if !(url.scheme() == "https"
            || url.scheme() == "http" && (loopback || lan && key.is_none()))
        {
            return Err("使用 HTTPS，或使用回环地址。内网 IPv4 明文仅允许无密钥的合成测试。");
        }
        let model = model.trim();
        if model.is_empty()
            || model.len() > 180
            || model.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err("小模型 ID 无效");
        }
        let path = url.path().trim_end_matches('/');
        if !path.ends_with("/chat/completions") {
            url.set_path(&format!("{path}/chat/completions"))
        }
        Ok(Self {
            kind: Protocol::Chat,
            url,
            model: model.to_owned(),
            key,
        })
    }
    pub fn jev(secret: String) -> Result<Self, &'static str> {
        let key = auth(secret)?.ok_or("未配置 Jev 密钥")?;
        Ok(Self {
            kind: Protocol::SystemOne,
            url: Url::parse(JEV).unwrap(),
            key: Some(key),
            model: JEV_MODEL.into(),
        })
    }
    pub fn origin(&self) -> String {
        self.url.origin().ascii_serialization()
    }
    fn body(&self, input: &Value) -> Value {
        match self.kind {
            Protocol::Chat => {
                // Constrain only the wire format, with no label or rule hints.
                let verdict = json!({"anyOf":[{"type":"boolean"},{"type":"null"}]});
                json!({"model":self.model,"temperature":0,"max_tokens":192,"stream":false,
              "response_format":{"type":"json_schema","json_schema":{
              "name":"activity_decision","strict":true,"schema":{
              "type":"object","additionalProperties":false,"required":["boundary","memory","wake"],
              "properties":{"boundary":verdict,"memory":verdict,"wake":verdict}}}},
              "messages":[{"role":"system","content":INSTRUCTIONS},{"role":"user","content":input.to_string()}]})
            }
            Protocol::SystemOne => {
                let mut qs = json!({});
                for key in ["boundary", "memory", "wake"] {
                    qs[key] = json!({"type":"choice","instructions":format!("{RUBRIC}\n请仅判断 {key}。"),
                        "criteria":{"yes":"是，证据支持","no":"否，证据不支持","unknown":"缺少关键证据，无法判断"}});
                }
                json!({"model":self.model,"state":input.to_string(),"questions":qs})
            }
        }
    }
}

// Typed deserialization rejects repeated fields. A Value map by itself would
// silently keep only the last verdict for a task.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Triple<T> {
    boundary: T,
    memory: T,
    wake: T,
}

#[derive(Deserialize)]
struct CloudAnswer {
    #[serde(rename = "type")]
    kind: String,
    choice: String,
}
#[derive(Deserialize)]
struct CloudReply {
    answers: Triple<CloudAnswer>,
}

fn parse(kind: Protocol, bytes: &[u8]) -> Result<Value, Failure> {
    match kind {
        Protocol::Chat => {
            #[derive(Deserialize)]
            struct Message {
                content: String,
            }
            #[derive(Deserialize)]
            struct Choice {
                message: Message,
                finish_reason: Option<String>,
            }
            #[derive(Deserialize)]
            struct ChatReply {
                choices: Vec<Choice>,
            }
            let reply: ChatReply = serde_json::from_slice(bytes).map_err(|_| Failure::Invalid)?;
            let [choice] = reply.choices.as_slice() else {
                return Err(Failure::Invalid);
            };
            if choice.finish_reason.as_deref().is_some_and(|s| s != "stop") {
                return Err(Failure::Invalid);
            }
            let text = choice.message.content.trim();
            let text = text
                .strip_prefix("```json")
                .and_then(|s| s.strip_suffix("```"))
                .unwrap_or(text);
            let a: Triple<Value> =
                serde_json::from_str(text.trim()).map_err(|_| Failure::Invalid)?;
            Ok(json!({"boundary":a.boundary,"memory":a.memory,"wake":a.wake}))
        }
        Protocol::SystemOne => {
            let a = serde_json::from_slice::<CloudReply>(bytes)
                .map_err(|_| Failure::Invalid)?
                .answers;
            let value = |q: CloudAnswer| {
                if q.kind != "choice" {
                    return Err(Failure::Invalid);
                }
                match q.choice.as_str() {
                    "yes" => Ok(json!(true)),
                    "no" => Ok(json!(false)),
                    "unknown" => Ok(Value::Null),
                    _ => Err(Failure::Invalid),
                }
            };
            Ok(
                json!({"boundary":value(a.boundary)?,"memory":value(a.memory)?,"wake":value(a.wake)?}),
            )
        }
    }
}

pub struct Remote {
    runtime: tokio::runtime::Runtime,
    config: Config,
    client: Client,
    started: Option<Instant>,
    attempts: usize,
    sent: usize,
    received: usize,
    consecutive_errors: usize,
    refused: bool,
    input_tokens: u64,
    output_tokens: u64,
    metered: usize,
}

impl Remote {
    pub fn new(config: Config) -> Result<Self, &'static str> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "测试运行时初始化失败")?;
        let client = Client::builder()
            .redirect(Policy::none())
            .no_proxy()
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(45))
            .build()
            .map_err(|_| "网络初始化失败")?;
        Ok(Self {
            runtime,
            config,
            client,
            started: None,
            attempts: 0,
            sent: 0,
            received: 0,
            consecutive_errors: 0,
            refused: false,
            input_tokens: 0,
            output_tokens: 0,
            metered: 0,
        })
    }
    pub fn stats(&self) -> Value {
        // No provider strings in the report, including endpoint, alias and model name.
        json!({"requests":self.attempts,"request_body_bytes":self.sent,"response_body_bytes":self.received,
            "metered":self.metered,"input_tokens":(self.metered>0).then_some(self.input_tokens),
            "output_tokens":(self.metered>0).then_some(self.output_tokens)})
    }
}

fn transport(e: reqwest::Error) -> Failure {
    if e.is_timeout() {
        Failure::Timeout
    } else {
        Failure::Transport
    }
}
impl Provider for Remote {
    fn decide(&mut self, input: &Value) -> Result<Value, Failure> {
        if self.refused || self.attempts >= 40 || self.consecutive_errors >= 3 {
            return Err(Failure::Budget);
        }
        let remaining = Duration::from_secs(600)
            .checked_sub(self.started.get_or_insert_with(Instant::now).elapsed())
            .filter(|v| v.as_secs() > 0)
            .ok_or(Failure::Budget)?;
        let payload = self.config.body(input).to_string();
        if payload.len() > 16384 {
            return Err(Failure::Budget);
        }
        eprintln!(
            "{}  {}/40",
            if self.config.kind == Protocol::Chat {
                "B"
            } else {
                "C"
            },
            self.attempts + 1
        );
        self.attempts += 1;
        self.sent += payload.len();
        let mut req = self
            .client
            .post(self.config.url.clone())
            .header(header::CONTENT_TYPE, "application/json")
            .timeout(remaining.min(Duration::from_secs(45)))
            .body(payload);
        if let Some(key) = &self.config.key {
            req = req.header(header::AUTHORIZATION, key.clone())
        }
        let result = self.runtime.block_on(async {
            let mut r = req.send().await.map_err(transport)?;
            if !r.status().is_success() {
                self.refused = r.status().is_client_error() || r.status().is_redirection();
                return Err(Failure::Rejected);
            }
            if r.content_length().is_some_and(|n| n > MAX_BODY as u64) {
                return Err(Failure::Invalid);
            }
            let mut bytes = Vec::new();
            while let Some(part) = r.chunk().await.map_err(transport)? {
                self.received += part.len();
                if bytes.len() + part.len() > MAX_BODY {
                    return Err(Failure::Invalid);
                }
                bytes.extend_from_slice(&part);
            }
            let v: Value = serde_json::from_slice(&bytes).map_err(|_| Failure::Invalid)?;
            let u = &v["usage"];
            let count = |a: &str, b: &str| {
                u[a].as_u64()
                    .or_else(|| u[b].as_u64())
                    .filter(|n| *n < 10_000_000)
            };
            if let (Some(i), Some(o)) = (
                count("input_tokens", "prompt_tokens"),
                count("output_tokens", "completion_tokens"),
            ) {
                self.metered += 1;
                self.input_tokens += i;
                self.output_tokens += o;
            }
            let answer = parse(self.config.kind, &bytes)?;
            crate::decision_lab::validate(answer.clone())?;
            Ok(answer)
        });
        match result {
            Err(_) => self.consecutive_errors += 1,
            _ => self.consecutive_errors = 0,
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;
    fn serve(
        status: &'static str,
        content: String,
        headers: &'static str,
    ) -> (Url, thread::JoinHandle<Value>) {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/v1/test", socket.local_addr().unwrap())).unwrap();
        (
            url,
            thread::spawn(move || {
                let (mut s, _) = socket.accept().unwrap();
                s.set_read_timeout(Some(Duration::from_secs(7))).unwrap();
                let mut r = BufReader::new(&mut s);
                let mut header = String::new();
                while !header.ends_with("\r\n\r\n") {
                    assert!(r.read_line(&mut header).unwrap() > 0);
                }
                assert!(header.starts_with("POST /v1/test "));
                let header = header.to_ascii_lowercase();
                assert!(header.contains("authorization: bearer synthetic-lab"));
                let len = header
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .unwrap()
                    .parse::<usize>()
                    .unwrap();
                let mut buf = vec![0; len];
                r.read_exact(&mut buf).unwrap();
                let body: Value = serde_json::from_slice(&buf).unwrap();
                let _=write!(s,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{headers}Connection: close\r\nContent-Length: {}\r\n\r\n{content}",content.len());
                body
            }),
        )
    }
    #[test]
    fn isolated_http_clients_match_on_all_three_decisions() {
        let expected = json!({"boundary":false,"memory":null,"wake":true});
        let state = json!({"before":{"app":1},"after":{"app":2}});
        for mut cfg in [
            Config::small(
                "http://127.0.0.1:80/v1".into(),
                "lab".into(),
                "synthetic-lab".into(),
            )
            .unwrap(),
            Config::jev("synthetic-lab".into()).unwrap(),
        ] {
            let kind = cfg.kind;
            let reply = match kind {
                Protocol::Chat => {
                    json!({"choices":[{"message":{"content":expected.to_string()},"finish_reason":"stop"}],"usage":{"prompt_tokens":80,"completion_tokens":12}})
                }
                Protocol::SystemOne => {
                    json!({"answers":{"boundary":{"type":"choice","choice":"no"},"memory":{"type":"choice","choice":"unknown"},"wake":{"type":"choice","choice":"yes"}},"usage":{"input_tokens":80,"output_tokens":12}})
                }
            };
            let (url, worker) = serve("200 OK", reply.to_string(), "");
            cfg.url = url;
            let mut remote = Remote::new(cfg).unwrap();
            assert_eq!(remote.decide(&state).unwrap(), expected);
            let request = worker.join().unwrap();
            if kind == Protocol::Chat {
                let format = &request["response_format"];
                assert_eq!(format["type"], "json_schema");
                let schema = &format["json_schema"]["schema"];
                assert_eq!(schema["additionalProperties"], false);
                assert_eq!(schema["required"], json!(["boundary", "memory", "wake"]));
                assert_eq!(request["messages"][1]["content"], state.to_string());
            } else {
                assert_eq!(request["state"], state.to_string());
                assert_eq!(request["questions"].as_object().unwrap().len(), 3);
                assert_eq!(request["questions"]["boundary"]["type"], "choice");
                assert_eq!(
                    request["questions"]["wake"]["criteria"]
                        .as_object()
                        .unwrap()
                        .len(),
                    3
                );
            }
            assert_eq!(remote.stats()["input_tokens"], 80);
            assert_eq!(remote.stats()["output_tokens"], 12);
            assert!(!request.to_string().contains("synthetic-lab"));
            assert!(!request.to_string().contains("expected"));
        }
    }
    #[test]
    fn no_redirects_or_endless_retries_on_auth_refusals() {
        for status in ["302 Found", "401 Unauthorized", "429 Too Many Requests"] {
            let (url, worker) = serve(
                status,
                "private".into(),
                "Location: http://127.0.0.1:1/private\r\n",
            );
            let mut cfg = Config::jev("synthetic-lab".into()).unwrap();
            cfg.url = url;
            let mut remote = Remote::new(cfg).unwrap();
            assert_eq!(remote.decide(&json!({})), Err(Failure::Rejected));
            assert_eq!(remote.decide(&json!({})), Err(Failure::Budget));
            worker.join().unwrap();
            assert_eq!(remote.stats()["requests"], 1);
            assert!(!remote.stats().to_string().contains("private"));
        }
    }
    #[test]
    fn repeated_or_missing_verdict_is_an_error() {
        for text in [
            r#"{"boundary":true,"memory":false,"memory":true,"wake":null}"#,
            r#"{"memory":false,"wake":null}"#,
        ] {
            let v = json!({"choices":[{"message":{"content":text}}]});
            assert_eq!(
                parse(Protocol::Chat, v.to_string().as_bytes()),
                Err(Failure::Invalid)
            );
        }
        let more=br#"{"answers":{"boundary":{"type":"choice","choice":"no"},"memory":{"type":"choice","choice":"no","choice":"yes"},"wake":{"type":"choice","choice":"unknown"}}}"#;
        assert_eq!(parse(Protocol::SystemOne, more), Err(Failure::Invalid));
    }
    #[test]
    fn failed_output_not_an_abstention_and_no_key_via_plain_lan() {
        for base in [
            "http://example.invalid/v1",
            "https://example.invalid/v1?key=bad",
            "https://x:y@example.invalid/v1",
            "file:///path",
            "http://10.22.10.1:9999/v1",
        ] {
            assert!(Config::small(base.into(), "lab".into(), "token".into()).is_err())
        }
        assert!(Config::jev(" ".into()).is_err());
        assert_eq!(Config::jev("fake".into()).unwrap().url.as_str(), JEV);
        assert!(Config::small(
            "http://192.168.0.5:8000/v1".into(),
            "x".into(),
            String::new()
        )
        .is_ok());
        assert_eq!(
            parse(
                Protocol::Chat,
                br#"{"choices":[{"message":{"content":"{}"},"finish_reason":"length"}]}"#
            ),
            Err(Failure::Invalid)
        );
        assert_eq!(
            parse(Protocol::SystemOne, br#"{"answers":{}}"#),
            Err(Failure::Invalid)
        );
        let (url, worker) = serve("200 OK", "z".repeat(MAX_BODY + 1), "");
        let mut cfg = Config::jev("synthetic-lab".into()).unwrap();
        cfg.url = url;
        let mut remote = Remote::new(cfg).unwrap();
        assert_eq!(remote.decide(&json!({})), Err(Failure::Invalid));
        worker.join().unwrap();
    }
}
