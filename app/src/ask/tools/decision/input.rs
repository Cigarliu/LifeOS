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
            let lower = text.to_ascii_lowercase();
            if text.is_empty()
                || text.chars().count() > 160
                || text.chars().any(char::is_control)
                || questions.contains(&text)
                || [
                    "data:", "base64,", "http://", "https://", "bearer ", "sk-", "api_key",
                    "api-key",
                ]
                .iter()
                .any(|k| lower.contains(k))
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
