//! Localized file metadata is a hint, never proof of user activity. Keep the
//! existing apps.body pair readable by 0.7.1. No paths, URLs or window titles.
use super::*;

fn compact(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_'))
        .flat_map(char::to_lowercase)
        .collect()
}
impl Archive {
    pub fn product_title(&self, id: i64) -> Option<&str> {
        self.titles
            .get(&id)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }
    pub fn matches_app(&self, id: i64, query: &str) -> bool {
        let Some((name, _)) = self.apps.get(&id) else {
            return false;
        };
        let q = query.trim().to_lowercase();
        let title = self.product_title(id).unwrap_or("");
        if q.is_empty() || name.to_lowercase().contains(&q) || title.to_lowercase().contains(&q) {
            return true;
        }
        let term = compact(&q);
        term.chars().count() >= 2
            && term.chars().any(char::is_alphanumeric)
            && (compact(name).contains(&term) || compact(title).contains(&term))
    }
    // The path digest is process-local only. Keying by stem alone would let
    // another screen or a later installation relabel an unrelated recording.
    pub fn label_observed(
        &mut self,
        name: String,
        source: [u8; 32],
        metadata: impl FnOnce() -> Option<String>,
        icon: impl FnOnce() -> String,
    ) -> Res<i64> {
        if let Some(&id) = self.sources.get(&source) {
            return Ok(id);
        }
        let id = self.label_with_title(name, metadata, icon)?;
        if self.sources.len() >= 512 {
            self.sources.clear();
        }
        self.sources.insert(source, id);
        Ok(id)
    }
    pub fn label_with_title(
        &mut self,
        name: String,
        metadata: impl FnOnce() -> Option<String>,
        icon: impl FnOnce() -> String,
    ) -> Res<i64> {
        let title = metadata()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let title = title.chars().take(120).collect::<String>();
        let title = if title.contains(['/', '\\', ':', '@'])
            || title.chars().any(char::is_control)
            || title.eq_ignore_ascii_case(&name)
        {
            String::new()
        } else {
            title
        };
        if let Some((&id, _)) = self
            .apps
            .iter()
            .find(|(id, pair)| pair.0 == name && self.product_title(**id).unwrap_or("") == title)
        {
            return Ok(id);
        }
        let id = self.insert_label(name, icon)?;
        if !title.is_empty() {
            // A metadata write failure must not interrupt video or publish an
            // observation that cannot be read from the same archive later.
            if crypt(title.as_bytes(), true)
                .and_then(|blob| {
                    self.db
                        .put("INSERT INTO app_titles(id,body) VALUES(?,?)", &[id], &blob)
                })
                .is_ok()
            {
                self.titles.insert(id, title);
            }
        }
        Ok(id)
    }
    pub(super) fn load_titles(&mut self) {
        self.titles.clear();
        self.sources.clear();
        // Earlier read-only archives have no app_titles. No migration on read.
        let _ = self.db.query("SELECT id,body FROM app_titles", &[], |r| {
            if self.apps.contains_key(&r.n(0)) {
                if let Some(title) = crypt(r.bytes(1), false)
                    .ok()
                    .and_then(|x| String::from_utf8(x).ok())
                    .filter(|v| v.len() <= 480)
                {
                    self.titles.insert(r.n(0), title);
                }
            }
            Ok(())
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retrieval_keeps_identity_without_retaining_icons_or_accepting_bad_labels() {
        let path = std::env::temp_dir().join(format!("lifeos-labels-{}.db", std::process::id()));
        assert!(!path.exists());
        let mut writer = Archive::open(&path).unwrap();
        let icon = "A".repeat(4096);
        let id = writer
            .label_with_title(
                "PxHost".into(),
                || Some("P-X 工作台".into()),
                || icon.clone(),
            )
            .unwrap();
        for i in 1..64 {
            writer.label(format!("app-{i}"), || icon.clone()).unwrap();
        }
        let snapshot = Archive::read_snapshot(&path).unwrap();
        let ui = Archive::reader(&path).unwrap();
        assert_eq!(snapshot.apps.len(), ui.apps.len());
        assert_eq!(snapshot.apps.len(), 64);
        assert!(snapshot.apps.values().all(|(_, icon)| icon.capacity() == 0));
        assert!(snapshot.matches_app(id, "px工作台") && snapshot.matches_app(id, "PX host"));
        assert_eq!(snapshot.titles, ui.titles);
        for (id, (name, data)) in &ui.apps {
            assert_eq!(&snapshot.apps[id].0, name);
            assert_eq!(data, &icon);
        }
        let bad = crypt(br#"["bad",123]"#, true).unwrap();
        writer
            .db
            .put("INSERT INTO apps(body) VALUES(?)", &[], &bad)
            .unwrap();
        assert!(Archive::read_snapshot(&path).is_err());
        assert!(Archive::reader(&path).is_err());
        drop((snapshot, ui, writer));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn localized_metadata_is_optional_bounded_and_retired_with_labels() {
        let mut a = Archive::open(Path::new(":memory:")).unwrap();
        let legacy = a.label("PxHost".into(), String::new).unwrap();
        let id = a
            .label_observed(
                "PxHost".into(),
                [1; 32],
                || Some("P-X 工作台".into()),
                String::new,
            )
            .unwrap();
        let other = a
            .label_observed(
                "PxHost".into(),
                [2; 32],
                || Some("Another".into()),
                String::new,
            )
            .unwrap();
        assert_eq!(
            a.label_observed("PxHost".into(), [1; 32], || panic!(), || panic!())
                .unwrap(),
            id
        );
        a.reload().unwrap();
        assert!(a.product_title(legacy).is_none());
        assert_ne!(id, other);
        assert_eq!(a.product_title(other), Some("Another"));
        assert!(!a.matches_app(other, "px工作台"));
        assert!(!a.matches_app(legacy, "px工作台"));
        assert_eq!(
            a.label_with_title("PxHost".into(), || Some("Another".into()), || panic!())
                .unwrap(),
            other
        );
        assert!(a.matches_app(id, "px工作台") && a.matches_app(id, "PX host"));
        assert!(!a.matches_app(id, "???"));
        let other = a
            .label_with_title("Other".into(), || Some("C:\\private".into()), String::new)
            .unwrap();
        assert!(a.product_title(other).is_none());
        a.erase(0).unwrap();
        assert_eq!(a.db.one("SELECT COUNT(*) FROM app_titles", &[]).unwrap(), 0);
        assert!(a.titles.is_empty());
        a.db.exec("DROP TABLE app_titles", &[]).unwrap();
        a.reload().unwrap();
    }
}
