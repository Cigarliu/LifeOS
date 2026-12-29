//! Read-only frame evidence. Selection is evaluated on demand against the
//! current archive only. No sidecar text index or decrypted cross-query cache.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FrameKey {
    pub at: i64,
    pub lane: i64,
}
#[derive(Clone, Copy)]
pub(super) struct Scope {
    pub lane: i64,
    pub from: i64,
    pub until: i64,
    pub before: Option<FrameKey>,
}
impl Scope {
    pub fn recent(lane: i64) -> Self {
        Self {
            lane,
            from: 0,
            until: i64::MAX,
            before: None,
        }
    }
}

pub(super) struct Evidence {
    pub key: FrameKey,
    pub stop: i64,
    pub hit: Hit,
    pub oldest: i64,
    pub count: usize,
}
// Exact comparison is deliberately conservative. Never merge different
// amounts, codes or punctuation, multiline hits or snippets cut to UI width.
fn unique_line(plain: &[u8], q: &str, fold: bool) -> Option<String> {
    if q.is_empty() || q.contains('\n') {
        return None;
    }
    let body = plain.split(|b| *b == 0xff).next()?;
    let mut lines = std::str::from_utf8(body).ok()?.lines().filter(|s| {
        if fold {
            s.to_lowercase().contains(q)
        } else {
            s.contains(q)
        }
    });
    let first = lines.next()?;
    (first.len() <= 4096 && lines.next().is_none()).then(|| first.to_owned())
}

impl Archive {
    pub(super) fn evidence(
        &self,
        scope: Scope,
        q: &str,
        apps: &HashMap<i64, bool>,
        limit: usize,
        cancel: impl Fn() -> bool,
    ) -> Res<(Vec<Evidence>, Option<FrameKey>)> {
        let mut hits: Vec<Evidence> = Vec::new();
        if scope.from >= scope.until
            || !(-1..=1).contains(&scope.lane)
            || limit == 0
            || q.is_empty()
        {
            return Ok((hits, None));
        }
        let mut cursor = scope.before.unwrap_or(FrameKey {
            at: scope.until,
            lane: -1,
        });
        let fold = q.chars().any(char::is_lowercase);
        let mut last: [Option<(i64, String, usize)>; 2] = [None, None];
        let mut next = None;
        // Keyset ordering is stable when both screens share a timestamp.
        // Keep the last group open until we know where it ends.
        loop {
            let mut scanned = 0;
            if cancel() {
                return Ok((vec![], None));
            }
            let sql = "SELECT f.m,f.t,f.app,f.stop,w.body
              FROM frames f INDEXED BY recent_idx
              LEFT JOIN words w ON f.m=w.m AND f.t=w.t
              WHERE (f.t,f.m)<(?1,?2) AND (?3=-1 OR f.m=?3)
                AND f.t < ?4 AND f.stop > ?5
              ORDER BY f.t DESC,f.m DESC LIMIT 128";
            let params = [cursor.at, cursor.lane, scope.lane, scope.until, scope.from];
            self.db.query(sql,&params,|r|{
                if next.is_some() || cancel(){return Ok(())}
                scanned+=1;
                let key=FrameKey{lane:r.n(0),at:r.n(1)};
                let previous=cursor;
                cursor=key;
                let Some(slot)=last.get_mut(key.lane as usize) else{return Ok(())};
                // An unindexed frame or an app change on this display ends
                // its group. A refresh on the opposite display does not.
                let prior=slot.take();
                let app=r.n(2);
                let stop=r.n(3);
                if !apps.contains_key(&app) || stop<=key.at {return Ok(())}
                let bytes=r.bytes(4);
                if bytes.is_empty(){return Ok(())}
                let decoded=crypt(bytes,false)?;
                let Some(hit)=locate(&decoded,key.lane,q,fold) else{return Ok(())};
                if let Some(line)=unique_line(&decoded,q,fold){
                    if let Some((_,_,idx))=prior.filter(|(a,s,_)|*a==app && *s==line){
                        let g=&mut hits[idx];
                        let gap_sql="SELECT EXISTS(SELECT 1 FROM breaks WHERE a<=?2 AND (b IS NULL OR (b>?1 AND b>a)))";
                        if stop==g.oldest && g.oldest.saturating_sub(key.at)<=20_000
                            && self.db.one(gap_sql,&[key.at,g.oldest])?==0 {
                            g.oldest=key.at; g.count+=1;
                            *slot=Some((app,line,idx));
                            return Ok(())
                        }
                    }
                    *slot=Some((app,line,hits.len()));
                }
                if hits.len()>=limit{
                    next=Some(previous);
                }else{
                    hits.push(Evidence{key,stop,hit,oldest:key.at,count:1});
                }
                Ok(())
            })?;
            if cancel() {
                return Ok((vec![], None));
            }
            if scanned < 128 || next.is_some() {
                break;
            }
        }
        Ok((hits, next))
    }
}
