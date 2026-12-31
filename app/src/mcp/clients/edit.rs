//! Preserve unknown metadata, large numbers, comments in TOML, and credentials
//! byte-for-byte. Only change a complete, unmodified LifeOS registration.
use super::*;
use std::ops::Range;

// A portable installation may have moved. A matching executable name alone
// isn't ownership: the args, environment, grant shape and all other keys must
// also match exactly.
fn ours(exe: &Path, id: &str, v: &Value) -> bool {
    let Some(old) = v["command"].as_str().map(Path::new) else {
        return false;
    };
    let Some(grant) = v["env"]["LIFEOS_MCP_GRANT"].as_str() else {
        return false;
    };
    let Ok(mut expected) = entry(old, id, grant) else {
        return false;
    };
    // WorkBuddy normalizes every existing entry when another server is added.
    if id == "workbuddy" && v.get("type").is_some() {
        expected["type"] = json!("stdio");
    }
    old.file_name() == exe.file_name() && expected == *v
}

// Match the representation written by "codex mcp add". The CLI rewrites
// existing tables on unrelated edits, strips comments and uses literal
// strings for Windows paths. A comment alone must never establish ownership.
const HEADER: &str = "[mcp_servers.lifeos]";
const ENV: &str = "[mcp_servers.lifeos.env]";
const ARGS: &str = r#"args = ["--mcp", "--client", "codex"]"#;
const GRANT: &str = "LIFEOS_MCP_GRANT = ";
fn block(v: &Value) -> String {
    format!(
        "{HEADER}\ncommand = {}\n{ARGS}\n\n{ENV}\n{GRANT}{}\n",
        v["command"], v["env"]["LIFEOS_MCP_GRANT"]
    )
}
fn owned_block(part: &str, exe: &Path) -> Res<usize> {
    let mut lines = part.lines();
    if lines.next() != Some(HEADER) {
        return Err(CONFLICT.into());
    }
    let cmd = lines
        .next()
        .and_then(|x| x.strip_prefix("command = "))
        .ok_or(CONFLICT)?;
    let p: String = if let Some(literal) = cmd.strip_prefix('\'').and_then(|s| s.strip_suffix('\''))
    {
        if literal.contains('\'') {
            return Err(CONFLICT.into());
        }
        literal.into()
    } else {
        serde_json::from_str(cmd).map_err(|_| CONFLICT)?
    };
    if lines.next() != Some(ARGS) || lines.next() != Some("") || lines.next() != Some(ENV) {
        return Err(CONFLICT.into());
    }
    let grant = lines
        .next()
        .and_then(|x| x.strip_prefix(GRANT))
        .ok_or(CONFLICT)?;
    let grant: String = serde_json::from_str(grant).map_err(|_| CONFLICT)?;
    let v = entry(Path::new(&p), "codex", &grant).map_err(|_| CONFLICT)?;
    if !ours(exe, "codex", &v) {
        return Err(CONFLICT.into());
    }
    // An unrecognized setting below .env would be silently reassigned to a
    // different section if we removed these six lines. Refuse the whole edit.
    if lines
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .is_some_and(|l| !l.starts_with('['))
    {
        return Err(CONFLICT.into());
    }
    Ok(part.split_inclusive('\n').take(6).map(str::len).sum())
}

// This is deliberately not a TOML writer. Never rewrite hand-authored TOML.
// Ambiguous owners and unsupported table spellings require a manual review.
fn conflict(text: &str) -> bool {
    let mut root = true;
    let mut in_mcp = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if line.contains("\"\"\"") || line.contains("'''") {
            return true;
        }
        let head = line.split(['#', '=']).next().unwrap_or("");
        let key = head
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '\'' && *c != '"')
            .collect::<String>()
            .to_ascii_lowercase();
        if key.starts_with('[') {
            root = false;
            let name = key.trim_matches(['[', ']']);
            in_mcp = name == "mcp_servers";
            // Normal Windows profiles contain [projects.'C:\...']. Only
            // ambiguous encodings of an MCP table name can collide here.
            if name.split('.').next().is_some_and(|s| s.contains('\\'))
                || name.starts_with("mcp_servers.") && name.contains('\\')
                || name == "mcp_servers.lifeos"
                || name.starts_with("mcp_servers.lifeos.")
            {
                return true;
            }
        } else if (in_mcp && (key == "lifeos" || key.starts_with("lifeos.") || key.contains('\\')))
            || (root
                && (key == "mcp_servers" || key.starts_with("mcp_servers.") || key.contains('\\')))
        {
            return true;
        }
    }
    false
}

pub(super) fn toml(input: &str, exe: &Path, new: Option<&Value>) -> Res<String> {
    let mut s = input.to_string();
    if let Some(i) = s.find(HEADER) {
        if i > 0 && s.as_bytes()[i - 1] != b'\n' {
            return Err(CONFLICT.into());
        }
        let size = owned_block(&s[i..], exe)?;
        s.replace_range(i..i + size, "");
    }
    if conflict(&s) {
        return Err(CONFLICT.into());
    }
    if let Some(v) = new {
        let nl = if s.contains("\r\n") { "\r\n" } else { "\n" };
        if !s.is_empty() && !s.ends_with('\n') {
            s.push_str(nl)
        }
        s.push_str(&block(v).replace('\n', nl));
    }
    Ok(s)
}

struct Field {
    key: String,
    start: usize,
    value: Range<usize>,
}
// Parse just the object boundaries. Never round-trip a client's own JSON
// through Value (which can change number precision and key order).
fn fields(s: &str) -> Res<Vec<Field>> {
    let mut out = Vec::new();
    let mut tail = s.trim_start().strip_prefix('{').ok_or(BAD)?.trim_start();
    while !tail.starts_with('}') {
        let start = s.len() - tail.len();
        let mut k = serde_json::Deserializer::from_str(tail).into_iter::<String>();
        let key = k.next().ok_or(BAD)?.map_err(|_| BAD)?;
        tail = tail[k.byte_offset()..]
            .trim_start()
            .strip_prefix(':')
            .ok_or(BAD)?
            .trim_start();
        let pos = s.len() - tail.len();
        let mut v = serde_json::Deserializer::from_str(tail).into_iter::<serde::de::IgnoredAny>();
        v.next().ok_or(BAD)?.map_err(|_| BAD)?;
        let size = v.byte_offset();
        out.push(Field {
            key,
            start,
            value: pos..pos + size,
        });
        tail = tail[size..].trim_start();
        if tail.starts_with('}') {
            break;
        }
        tail = tail.strip_prefix(',').ok_or(BAD)?.trim_start();
        if tail.starts_with('}') {
            return Err(BAD.into());
        }
    }
    if !tail[1..].trim().is_empty() {
        return Err(BAD.into());
    }
    Ok(out)
}
fn unique(items: &[Field], name: &str) -> Res<Option<usize>> {
    let mut index = None;
    for (i, f) in items.iter().enumerate() {
        if f.key.eq_ignore_ascii_case(name) && (f.key != name || index.replace(i).is_some()) {
            return Err(CONFLICT.into());
        }
    }
    Ok(index)
}
fn add(s: &mut String, fields: &[Field], name: &str, v: &Value) {
    let (at, comma) = if let Some(last) = fields.last() {
        (last.value.end, ",")
    } else {
        (s.find('{').unwrap() + 1, "")
    };
    s.insert_str(at, &format!("{comma}\n  \"{name}\": {v}\n"));
}
pub(super) fn json(input: &str, exe: &Path, id: &str, new: Option<&Value>) -> Res<String> {
    let mut s = if input.trim().is_empty() && new.is_some() {
        "{}\n".to_string()
    } else {
        input.to_owned()
    };
    let root = fields(&s)?;
    let Some(slot) = unique(&root, "mcpServers")? else {
        if let Some(v) = new {
            add(&mut s, &root, "mcpServers", &json!({"lifeos":v}));
        }
        return Ok(s);
    };
    let scope = root[slot].value.clone();
    let mut servers = s[scope.clone()].to_string();
    let list = fields(&servers)?;
    if let Some(i) = unique(&list, "lifeos")? {
        let field = &list[i];
        let current = &servers[field.value.clone()];
        let v: Value = serde_json::from_str(current).map_err(|_| BAD)?;
        let keys = fields(current)?;
        let env = keys.iter().find(|f| f.key == "env").ok_or(CONFLICT)?;
        if !ours(exe, id, &v)
            || keys.len() != v.as_object().ok_or(BAD)?.len()
            || fields(&current[env.value.clone()])?.len() != 1
        {
            return Err(CONFLICT.into());
        }
        if let Some(new) = new {
            servers.replace_range(field.value.clone(), &new.to_string())
        } else {
            let range = if i > 0 {
                list[i - 1].value.end..field.value.end
            } else if list.len() > 1 {
                field.start..list[1].start
            } else {
                field.start..field.value.end
            };
            servers.replace_range(range, "");
        }
    } else if let Some(v) = new {
        add(&mut servers, &list, "lifeos", v)
    }
    s.replace_range(scope, &servers);
    Ok(s)
}
