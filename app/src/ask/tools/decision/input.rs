use super::*;

pub(super) struct Request<'a> {
    pub ids: Vec<usize>,
    pub questions: Vec<&'a str>,
    pub image: bool,
}

const BAD: &str = "请只指定不重复的本轮来源 id 和简短命题。";
fn bad() -> HostError {
    HostError(BAD.into())
}

// Model-authored predicates are sent to a second provider. Refuse obvious
// credentials before binding any sources, including in otherwise valid batches.
fn unsafe_predicate(text: &str) -> bool {
    let q: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{feff}'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if [
        "data:", "base64,", "http://", "https://", "bearer", "sk-", "api_key", "api-key", "apikey",
    ]
    .iter()
    .any(|k| q.contains(k))
    {
        return true;
    }
    [
        "密码",
        "口令",
        "验证码",
        "密钥",
        "令牌",
        "password",
        "passcode",
        "token",
        "otp",
        "verificationcode",
    ]
    .iter()
    .any(|key| {
        q.match_indices(key).any(|(i, _)| {
            let tail = &q[i + key.len()..];
            tail.starts_with([':', '：', '=', '为'])
                || (tail.starts_with('是') && !tail.starts_with("是否"))
                || tail.starts_with("is")
                || q.chars().filter(|c| c.is_numeric()).take(4).count() == 4
                || tail
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
        })
    })
}

impl Tool {
    pub(super) fn schema(&self) -> Value {
        let mut properties = json!({});
        let id = json!({"type":"integer","minimum":1,"maximum":crate::ask::SOURCE_IDS});
        let short = json!({"type":"string","minLength":1,"maxLength":160});
        let ids = if self.0 == Mode::Evaluate {
            properties["id"] = id;
            "id"
        } else {
            let max = if self.0 == Mode::Locate { 3 } else { 6 };
            properties["ids"] =
                json!({"type":"array","items":id,"uniqueItems":true,"minItems":1,"maxItems":max});
            "ids"
        };
        let predicate = if self.0 == Mode::Rank {
            properties["question"] = short;
            "question"
        } else {
            properties["questions"] =
                json!({"type":"array","items":short,"uniqueItems":true,"minItems":1,"maxItems":10});
            "questions"
        };
        if self.0 != Mode::Locate && self.1.service.images {
            properties["image"] = json!({"type":"boolean","description":"为每个来源附上一张原帧，最多 3 个来源。默认只用文字。"});
        }
        json!({"type":"object","properties":properties,"required":[ids,predicate],"additionalProperties":false})
    }
    pub(super) fn parse<'a>(&self, args: &'a Value) -> Result<Request<'a>, HostError> {
        let fields = args.as_object().ok_or_else(bad)?;
        if fields.keys().any(|k| match k.as_str() {
            "id" => self.0 != Mode::Evaluate,
            "ids" => self.0 == Mode::Evaluate,
            "question" => self.0 != Mode::Rank,
            "questions" => self.0 == Mode::Rank,
            "image" => self.0 == Mode::Locate || !self.1.service.images || !args[k].is_boolean(),
            _ => true,
        }) {
            return Err(bad());
        }
        let image = self.0 == Mode::Locate || args["image"] == true;
        if image && !self.1.service.images {
            return Err(bad());
        }
        let list = if self.0 == Mode::Evaluate {
            std::slice::from_ref(&args["id"])
        } else {
            args["ids"].as_array().ok_or_else(bad)?.as_slice()
        };
        let mut ids = vec![];
        if list.is_empty() || list.len() > if image { 3 } else { 6 } {
            return Err(bad());
        }
        for item in list {
            let id = item
                .as_u64()
                .filter(|n| (1..=crate::ask::SOURCE_IDS as u64).contains(n))
                .ok_or_else(bad)? as usize;
            if ids.contains(&id) {
                return Err(bad());
            }
            ids.push(id);
        }
        let list = if self.0 == Mode::Rank {
            std::slice::from_ref(&args["question"])
        } else {
            args["questions"].as_array().ok_or_else(bad)?.as_slice()
        };
        let mut questions = vec![];
        if !(1..=10).contains(&list.len()) {
            return Err(bad());
        }
        for item in list {
            let text = item.as_str().ok_or_else(bad)?.trim();
            if text.is_empty()
                || text.chars().count() > 160
                || text.chars().any(char::is_control)
                || questions.contains(&text)
                || unsafe_predicate(text)
            {
                return Err(bad());
            }
            questions.push(text);
        }
        Ok(Request {
            ids,
            questions,
            image,
        })
    }
}

#[test]
fn predicates_reject_secrets_without_blocking_login_ui_checks() {
    for q in [
        "密钥是 APIKEY_EXAMPLE 吗？",
        "管理员密码是 TEST_ONLY 吗？",
        "登录验证码是 112233 吗？",
        "112233 是验证码吗？",
        "token: example",
        "PassWord = example",
        "Api KEY is example",
    ] {
        assert!(unsafe_predicate(q), "{q}");
    }
    for q in [
        "画面中有找回密码的链接吗？",
        "密码是否可见？",
        "是否显示验证码输入框？",
    ] {
        assert!(!unsafe_predicate(q), "{q}");
    }
}
