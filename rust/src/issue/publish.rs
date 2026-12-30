//! The caller authorizes a reviewed, immutable batch. A lost POST response
//! is never permission to issue the POST again, even after a process restart.
use crate::util;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashSet, fs, path::Path, time::Duration};

type Item = (String, String, String); // id, title, public body
type Result<T> = std::result::Result<T, String>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    repo: String,
    review: String,
    manifest: String,
    // A prefix of the ordered manifest. Only the next item can be in flight.
    receipts: Vec<Receipt>,
    pending: Option<String>,
    since: String,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    id: String,
    number: u64,
    url: String,
}

impl Journal {
    fn save(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        util::atomic_write(path, &text, 0o600).map_err(|e| e.to_string())?;
        // Persist both file contents and the renamed directory entry before
        // crossing the network boundary.
        for entry in [path, path.parent().unwrap()] {
            fs::File::open(entry)
                .and_then(|f| f.sync_all())
                .map_err(|e| format!("cannot sync {}: {e}", entry.display()))?;
        }
        Ok(())
    }
}

pub fn publish(dir: &Path, repo: &str, digest: &str, items: &[Item]) -> Result<()> {
    let call = |endpoint: &str, request: Option<&Value>| -> Result<Value> {
        let mut args = util::strings(&["gh", "api", "--hostname", "github.com", endpoint]);
        let input = dir.join("issue-post.json");
        if let Some(data) = request {
            util::atomic_write(&input, &data.to_string(), 0o600).map_err(|e| e.to_string())?;
            args.extend(util::strings(&[
                "--method",
                "POST",
                "--input",
                "issue-post.json",
            ]));
        }
        let (status, out, _) = util::capture(
            &args,
            dir,
            Duration::from_secs(45),
            &[
                ("GH_PROMPT_DISABLED".into(), "1".into()),
                ("GH_NO_UPDATE_NOTIFIER".into(), "1".into()),
            ],
        );
        if request.is_some() {
            let _ = fs::remove_file(input);
        }
        if status != 0 {
            return Err(format!("gh api {endpoint} failed ({status})"));
        }
        serde_json::from_str(&out).map_err(|e| format!("invalid GitHub response: {e}"))
    };
    validate(repo, digest, items)?;
    {
        let target = call(&format!("repos/{repo}"), None)?;
        if !target["full_name"]
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(repo))
            || target["has_issues"] != true
            || target["archived"] != false
        {
            return Err(format!(
                "{repo}: check repository identity and issue availability"
            ));
        }
    }
    run(dir, repo, digest, items, call)
}

pub(super) fn validate(repo: &str, digest: &str, items: &[Item]) -> Result<()> {
    let mut seen = HashSet::new();
    if !regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9-]*/[A-Za-z0-9_][A-Za-z0-9_.-]*$")
        .unwrap()
        .is_match(repo)
        || digest.is_empty()
        || items.is_empty()
        || items.iter().any(|(id, title, body)| {
            id.trim().is_empty()
                || !seen.insert(id)
                || title.trim().is_empty()
                || title.chars().count() > 256
                || body.len() > 65_400
                || body.trim().is_empty()
                || body.contains("<!-- harness-issue:")
        })
    {
        return Err(
            "invalid GitHub target, duplicate id, reserved marker or invalid issue size".into(),
        );
    }
    Ok(())
}

fn run(
    dir: &Path,
    repo: &str,
    digest: &str,
    items: &[Item],
    mut api: impl FnMut(&str, Option<&Value>) -> Result<Value>,
) -> Result<()> {
    validate(repo, digest, items)?;
    let path = dir.join("publication.json");
    let _lock = util::locked(&path, Duration::ZERO).map_err(|e| e.to_string())?;
    let manifest = util::digest(&json!([repo, digest, items]).to_string(), 64);
    let mut log = match fs::read(&path) {
        Ok(data) => serde_json::from_slice::<Journal>(&data)
            .map_err(|e| format!("unreadable publication journal: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Journal {
            repo: repo.into(),
            review: digest.into(),
            manifest: manifest.clone(),
            receipts: vec![],
            pending: None,
            since: util::iso(util::now() - chrono::TimeDelta::days(1)),
        },
        Err(e) => return Err(e.to_string()),
    };
    if log.repo != repo
        || log.review != digest
        || log.manifest != manifest
        || log.receipts.len() > items.len()
        || log
            .receipts
            .iter()
            .zip(items)
            .any(|(r, i)| r.id != i.0 || r.number == 0)
        || log
            .pending
            .as_ref()
            .is_some_and(|id| items.get(log.receipts.len()).map(|i| &i.0) != Some(id))
    {
        return Err(
            "publication journal does not match reviewed batch; reconcile before publishing".into(),
        );
    }
    let endpoint = format!("repos/{repo}/issues");
    for (index, (id, title, text)) in items.iter().enumerate() {
        let marker = format!("<!-- harness-issue:{manifest}:{index} -->");
        let body = format!("{text}\n\n{marker}");
        let number = if let Some(r) = log.receipts.get(index) {
            r.number
        } else if log.pending.is_some() {
            // Use the repository listing, not the full-text search index.
            // An empty listing, a removed marker or duplicates prove nothing.
            let mut found = None;
            for page in 1..=100 {
                let list = api(
                    &format!(
                        "{endpoint}?state=all&per_page=100&page={page}&since={}",
                        log.since
                    ),
                    None,
                )?;
                let rows = list.as_array().ok_or("invalid issue listing")?;
                for row in rows {
                    if row.get("pull_request").is_none()
                        && row["body"].as_str().is_some_and(|b| b.contains(&marker))
                    {
                        let n = row["number"].as_u64().ok_or("missing issue number")?;
                        if found.replace(n).is_some() {
                            return Err(format!(
                                "{id}: duplicate remote markers; publishing paused"
                            ));
                        }
                    }
                }
                if rows.len() < 100 {
                    break;
                }
                if page == 100 {
                    return Err(format!(
                        "{id}: incomplete remote listing; publishing paused"
                    ));
                }
            }
            found.ok_or_else(|| {
                format!("{id}: creation uncertain; no confirmed remote match, not resending")
            })?
        } else {
            log.pending = Some(id.clone());
            log.save(&path)?;
            let row = api(&endpoint, Some(&json!({"title":title,"body":body})))
                .map_err(|e| format!("{id}: {e}; rerun the same batch to reconcile"))?;
            row["number"]
                .as_u64()
                .ok_or("missing creation receipt; rerun to reconcile")?
        };
        let row = api(&format!("{endpoint}/{number}"), None)?;
        let url = format!("https://github.com/{repo}/issues/{number}");
        if number == 0
            || row.get("pull_request").is_some()
            || row["number"] != number
            || !row["html_url"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(&url))
            || row["title"] != *title
            || row["body"].as_str().map(|b| b.replace("\r\n", "\n"))
                != Some(body.replace("\r\n", "\n"))
        {
            return Err(format!(
                "{id}: remote issue differs from reviewed draft; publishing paused"
            ));
        }
        if index == log.receipts.len() {
            log.receipts.push(Receipt {
                id: id.clone(),
                number,
                url: url.clone(),
            });
            log.pending = None;
            log.save(&path)?;
        }
        println!("{id} {url}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn items() -> Vec<Item> {
        (1..=3)
            .map(|n| {
                (
                    format!("draft-{n}"),
                    format!("Title {n}"),
                    format!("Body {n}"),
                )
            })
            .collect()
    }

    #[test]
    fn response_lost_after_create_is_recovered_without_reposting() {
        let home = Home::new("issue-retry");
        let path = home.dir.path();
        let mut rows = Vec::<Value>::new();
        let mut lost = false;
        let mut call = |endpoint: &str, request: Option<&Value>| {
            if let Some(request) = request {
                assert_eq!(endpoint, "repos/org/name/issues");
                let journal: Journal =
                    serde_json::from_slice(&fs::read(path.join("publication.json")).unwrap())
                        .unwrap();
                let n = rows.len() + 1;
                assert_eq!(journal.pending, Some(format!("draft-{n}")));
                let mut row = request.clone();
                row["number"] = json!(n);
                row["html_url"] = json!(format!("https://github.com/org/name/issues/{n}"));
                rows.push(row.clone());
                if n == 2 && !lost {
                    lost = true;
                    return Err("timeout".to_string());
                }
                Ok(row)
            } else if endpoint.contains('?') {
                Ok(json!(rows))
            } else {
                let n: usize = endpoint.rsplit('/').next().unwrap().parse().unwrap();
                Ok(rows[n - 1].clone())
            }
        };
        assert!(run(path, "org/name", "approved", &items(), &mut call)
            .unwrap_err()
            .contains("timeout"));
        run(path, "org/name", "approved", &items(), &mut call).unwrap();
        run(path, "org/name", "approved", &items(), &mut call).unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows[2]["body"]
            .as_str()
            .unwrap()
            .starts_with("Body 3\n\n<!-- harness-issue:"));
        let blocked = |_: &str, _: Option<&Value>| panic!("must not reach GitHub");
        let mut changed = items();
        changed[2].2.push_str(" edited");
        assert!(run(path, "org/name", "approved", &changed, blocked).is_err());
        assert!(run(path, "org/other", "approved", &items(), blocked).is_err());
        assert!(run(path, "org/name", "changed", &items(), blocked).is_err());
    }

    #[test]
    fn ambiguous_remote_or_changed_body_pauses_the_entire_batch() {
        let home = Home::new("issue-uncertain");
        let path = home.dir.path();
        let mut row = Value::Null;
        assert!(run(path, "org/name", "rev", &items(), |_, request| {
            row = request.unwrap().clone();
            row["number"] = json!(1);
            row["html_url"] = json!("https://github.com/org/name/issues/1");
            Err("unknown".into())
        })
        .is_err());
        for list in [json!([]), json!([row, row]), json!([row])] {
            assert!(run(path, "org/name", "rev", &items(), |url, request| {
                assert!(request.is_none());
                if url.contains('?') {
                    Ok(list.clone())
                } else {
                    let mut changed = row.clone();
                    changed["body"] = json!("edited");
                    Ok(changed)
                }
            })
            .is_err());
        }
        let _guard = util::locked(&path.join("publication.json"), Duration::ZERO).unwrap();
        assert!(run(path, "org/name", "rev", &items(), |_, _| panic!(
            "already locked"
        ))
        .is_err());
    }

    #[test]
    fn invalid_batch_cannot_publish_a_valid_prefix() {
        let home = Home::new("issue-invalid");
        let mut data = items();
        data[2].0 = data[0].0.clone();
        assert!(
            run(home.dir.path(), "org/name", "rev", &data, |_, _| panic!(
                "invalid batch"
            ))
            .is_err()
        );
    }
    #[test]
    fn gh_transport_uses_a_private_input_and_reads_back_the_issue() {
        let mut home = Home::new("issue-gh-shim");
        let dir = home.dir.path().to_owned();
        home.set_more("PATH", dir.to_str().unwrap());
        util::atomic_write(&dir.join("gh"),r#"#!/bin/sh
set -eu
[ "$1 $2 $3" = "api --hostname github.com" ]
case "$4" in
    repos/org/name) echo '{"full_name":"org/name","has_issues":true,"archived":false}' ;;
    repos/org/name/issues)
        [ "$5 $6 $7 $8" = "--method POST --input issue-post.json" ]
        [ ! -f remote.json ]
        data=$(/bin/cat "$8")
        printf '%s,"number":9,"html_url":"https://github.com/org/name/issues/9"}' "${data%?}" > remote.json
        echo '{"number":9}' ;;
    repos/org/name/issues/9) /bin/cat remote.json ;;
    *) exit 2 ;;
esac
"#,0o700).unwrap();
        for _ in 0..2 {
            publish(&dir, "org/name", "approved", &items()[..1]).unwrap();
        }
        assert!(!dir.join("issue-post.json").exists());
        let log: Journal =
            serde_json::from_slice(&fs::read(dir.join("publication.json")).unwrap()).unwrap();
        assert_eq!(log.receipts[0].url, "https://github.com/org/name/issues/9");
        assert!(log.pending.is_none());
    }
}
