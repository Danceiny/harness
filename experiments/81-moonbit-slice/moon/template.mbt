// rust/data/templates/rca.md, word for word. Do not edit.

///|
let template : String =
  #|# Incident review — timeline first, cause last
  #|
  #|**Conclusion (one line)** — what broke, for whom, for how long, and why.
  #|
  #|**Impact** — who, how many, how long, what it cost.
  #|
  #|## Timeline
  #|
  #|One clock (UTC). Every row has a source. Do not write a cause in this table. `harness timeline` fills it.
  #|
  #|| Time (UTC) | What happened | Source |
  #||---|---|---|
  #|| | first change before the symptom | deploy log / commit |
  #|| | first symptom | metric / log line |
  #|| | detected | alert / report |
  #|| | mitigated | |
  #|| | resolved | |
  #|
  #|## From correlation to cause
  #|
  #|- **What changed** before the first symptom: deploys, configuration, data, traffic, dependencies.
  #|- **Hypotheses** — each with the observation that would prove it wrong (`harness hypothesis list`).
  #|- **The experiment** that separated them.
  #|
  #|## Root cause
  #|
  #|Cite the confirmed hypothesis (`H…`), or write `Unknown:` and what is still open.
  #|
  #|The mechanism, reproduced or proven from evidence. Stay blameless and facts-first: "human error" is not a cause — say what system gap let it through.
  #|
  #|## What we change
  #|
  #|| Action | Kind (stop the bleeding / remove the cause / detect sooner / prune obsolete rule) | Owner | By when | Check that keeps it fixed |
  #||---|---|---|---|---|
  #|
  #|## What stays open
  #|
  #|Unknowns that remain, stated as unknowns.
