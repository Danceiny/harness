//! Grade predictions of observable outcomes and a reader-produced work sample.
//! A packet carries neither an answer key nor an executable. A score is never a signature.
use crate::{
    bail,
    cli::Args,
    commands,
    util::{self, HarnessError, Result},
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, io::Read, path::Path, time::Duration};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    nonce: String,
    brief: String,
    probes: Vec<Probe>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Probe {
    id: String,
    question: String,
    expected: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    packet: String,
    answers: Vec<Answer>,
    specimen: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    id: String,
    value: Value,
    quote: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Controls {
    accept: Vec<String>,
    reject: Vec<String>,
    max_bytes: usize,
}

fn parse<T: serde::de::DeserializeOwned>(text: &str, kind: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|e| {
        HarnessError::new(format!(
            "invalid {kind} near line {}, column {}",
            e.line(),
            e.column()
        ))
    })
}
fn read(path: &str) -> Result<String> {
    const LIMIT: u64 = 2 << 20;
    if !Path::new(path).is_file() {
        bail!("expected a regular file: {path}");
    }
    let mut raw = String::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_string(&mut raw)?;
    if raw.len() as u64 > LIMIT {
        bail!("input exceeds 2 MiB");
    }
    Ok(raw)
}
fn digest(s: &str) -> String {
    util::digest(s, 64)
}
fn packet(raw: &str, doc: &str) -> Result<(Plan, Value)> {
    let plan: Plan = parse(raw, "plan")?;
    if plan.nonce.trim().len() < 16
        || plan.brief.trim().is_empty()
        || !(1..=64).contains(&plan.probes.len())
    {
        bail!("provide a private nonce, brief and 1 to 64 probes");
    }
    let mut ids = BTreeSet::new();
    let mut questions = BTreeSet::new();
    for p in &plan.probes {
        if p.id.trim().is_empty()
            || !ids.insert(&p.id)
            || p.question.trim().is_empty()
            || !questions.insert(p.question.trim())
            || !(p.expected.is_boolean() || p.expected.is_i64())
        {
            bail!("each probe needs a distinct id, question and a boolean or integer outcome");
        }
    }
    let id = digest(&format!("reader-v1\n{}\n{}", digest(raw), digest(doc)));
    let prompts: Vec<_> = plan
        .probes
        .iter()
        .map(|p| json!({"id":p.id,"question":p.question}))
        .collect();
    let public = json!({"packet":id,"brief":plan.brief,"document":doc,"probes":prompts});
    Ok((plan, public))
}

// No shell, interpreter or program name comes from a response. The operator's
// executable receives one path to inert data. Only 0 and 1 are verdicts.
fn observe(verifier: &Path, data: &str) -> Result<bool> {
    let dir = util::TempDir::new("reader-trial-")?;
    fs::write(dir.path().join("sample"), data)?;
    let result = util::capture_raw(
        &[verifier.to_string_lossy().into_owned(), "sample".into()],
        dir.path(),
        Duration::from_secs(15),
        &[],
    );
    match result.code {
        0 => Ok(true),
        1 => Ok(false),
        code => bail!("reader verifier did not return a verdict (exit {code})"),
    }
}

fn grade(
    plan: &Plan,
    public: &Value,
    reply: &Response,
    controls: &Controls,
    mut verify: impl FnMut(&str) -> Result<bool>,
) -> Result<Value> {
    if public["packet"] != reply.packet || reply.answers.len() != plan.probes.len() {
        bail!("answer sheet is incomplete or belongs to another packet");
    }
    let doc = public["document"].as_str().unwrap_or_default();
    let mut correct = 0;
    let mut results = Vec::new();
    for p in &plan.probes {
        let Some(a) = reply.answers.iter().find(|a| a.id == p.id) else {
            bail!("missing or duplicate answer: {}", p.id)
        };
        let status = if a.value.is_null() {
            "unknown"
        } else if a.quote.trim().is_empty() || a.quote.len() > 1024 || !doc.contains(&a.quote) {
            "unsupported"
        } else if a.value != p.expected {
            "wrong"
        } else {
            correct += 1;
            "correct"
        };
        results.push(json!({"id":p.id,"status":status}));
    }
    if !(1..=8).contains(&controls.accept.len())
        || !(1..=8).contains(&controls.reject.len())
        || !(1..=1048576).contains(&controls.max_bytes)
    {
        bail!("provide bounded positive and negative controls");
    }
    for (expected, samples) in [(true, &controls.accept), (false, &controls.reject)] {
        for sample in samples {
            if sample.len() > controls.max_bytes
                || (expected && sample.trim().is_empty())
                || verify(sample)? != expected
            {
                bail!("verifier failed calibration on a control (expected acceptance: {expected})");
            }
        }
    }
    let action = if reply.specimen.trim().is_empty() {
        "missing"
    } else if reply.specimen.len() > controls.max_bytes {
        "oversize"
    } else if verify(&reply.specimen)? {
        "reproduced"
    } else {
        "failed"
    };
    Ok(
        json!({"packet":reply.packet,"correct":correct,"total":plan.probes.len(),"probes":results,
        "action":action,"passed":correct==plan.probes.len() && action=="reproduced"}),
    )
}

pub(crate) fn run(args: &Args, score: bool) -> Result<i32> {
    let raw = read(args.opt("plan"))?;
    let doc = read(args.opt("file"))?;
    let (plan, public) = packet(&raw, &doc)?;
    if !score {
        commands::say(&public.to_string());
        return Ok(commands::EXIT_OK);
    }
    let controls = read(args.opt("controls"))?;
    let verifier = Path::new(args.opt("verifier")).canonicalize()?;
    let program = read(args.opt("verifier"))?;
    let pin = format!(
        "{}:{}:{}",
        digest(&raw),
        digest(&controls),
        digest(&program)
    );
    if args.opt("pin") != pin {
        bail!("plan, controls or verifier differs from the precommitted pin");
    }
    let answers = read(args.opt("answers"))?;
    let response = parse(&answers, "answers")?;
    let mut report = grade(
        &plan,
        &public,
        &response,
        &parse(&controls, "controls")?,
        |data| observe(&verifier, data),
    )?;
    if read(args.opt("file"))? != doc
        || read(args.opt("verifier"))? != program
        || read(args.opt("answers"))? != answers
    {
        bail!("input changed while evaluating the reader trial");
    }
    report["response_sha256"] = digest(&answers).into();
    report["file_sha256"] = digest(&doc).into();
    report["pin"] = pin.into();
    commands::say(&report.to_string());
    Ok(if report["passed"] == true {
        commands::EXIT_OK
    } else {
        commands::EXIT_NOT_DONE
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const PLAN: &str = r#"{"nonce":"unshared-random-nonce","brief":"predict","probes":[{"id":"one","question":"amount","expected":42},{"id":"two","question":"accepted","expected":false}]}"#;
    fn fixture() -> (Plan, Value, Response, Controls) {
        let (plan, public) = packet(PLAN, "first observation. second observation.").unwrap();
        let reply = serde_json::from_value(json!({"packet":public["packet"],"answers":[
            {"id":"one","value":42,"quote":"first observation"},
            {"id":"two","value":false,"quote":"second observation"}
        ],"specimen":"9"}))
        .unwrap();
        let controls = Controls {
            accept: vec!["6".into()],
            reject: vec!["4".into()],
            max_bytes: 5,
        };
        (plan, public, reply, controls)
    }
    fn multiple(s: &str) -> Result<bool> {
        Ok(s.parse::<u32>().is_ok_and(|n| n % 3 == 0))
    }
    #[test]
    fn packet_omits_key_and_binds_all_bytes() {
        let (plan, public, reply, c) = fixture();
        assert_eq!(public["probes"][0], json!({"id":"one","question":"amount"}));
        assert!(public.get("nonce").is_none());
        for (key, doc) in [
            (PLAN, "updated"),
            (
                &PLAN.replace("42", "41"),
                "first observation. second observation.",
            ),
        ] {
            let (_, other) = packet(key, doc).unwrap();
            assert!(grade(&plan, &other, &reply, &c, multiple).is_err());
        }
        assert!(packet(&PLAN.replace("two", "one"), "doc").is_err());
        assert!(packet(&PLAN.replace("42", "null"), "doc").is_err());
    }
    #[test]
    fn neither_reassurance_nor_correct_quotes_substitute_for_action() {
        let (plan, public, mut reply, c) = fixture();
        let run = |r: &Response| grade(&plan, &public, r, &c, multiple).unwrap();
        assert_eq!(run(&reply)["passed"], true);
        for s in ["", "7", "999999"] {
            reply.specimen = s.into();
            assert_eq!(run(&reply)["passed"], false);
        }
        reply.specimen = "9".into();
        reply.answers[0].value = json!(41);
        assert_eq!(run(&reply)["probes"][0]["status"], "wrong");
        reply.answers[0].value = Value::Null;
        assert_eq!(run(&reply)["probes"][0]["status"], "unknown");
        reply.answers[0].value = json!(42);
        reply.answers[0].quote = "absent".into();
        assert_eq!(run(&reply)["probes"][0]["status"], "unsupported");
        reply.answers[0].id = "two".into();
        assert!(grade(&plan, &public, &reply, &c, multiple).is_err());
    }
    #[test]
    fn unqualified_verifiers_cannot_return_a_score() {
        let (plan, public, reply, mut c) = fixture();
        for verdict in [false, true] {
            assert!(grade(&plan, &public, &reply, &c, |_| Ok(verdict)).is_err());
        }
        c.reject.clear();
        assert!(grade(&plan, &public, &reply, &c, multiple).is_err());
    }
}
