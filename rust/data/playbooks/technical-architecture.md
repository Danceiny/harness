---
name: technical-architecture
title: Technical Architecture and Entities
load_when: designing or placing a change, adding a table, column, field, endpoint, flag, file or migration, moving or copying data, or judging the blast radius of a change
---
# Technical Architecture and Entities

Place every change by answering four scopes in order: domain, repository, service, cluster. Keep one owner and one writer per concept, derive what can be derived, and add no entity unless a proven problem needs it and nothing existing can carry it.

## Method
1. **Domain.** Name the bounded context that owns the concept and the invariants that must always hold ("a refund never exceeds the amount paid"). Use the context's own terms. Produces: `context | concept | invariants`.
2. **Repository.** Find where the concept lives today: search every repo for its type, table and endpoint names and read the owning module. Produces: owning repo and module paths.
3. **Service.** Name the deployable that runs it, the one process that writes its data, and every reader. Produces: `written by <service>; read by <services, jobs>`.
4. **Cluster.** From the deploy config, answer: replicas; stateless or stateful; what a node death mid-write leaves behind; whether in-process caches diverge across replicas; whether a scheduled job runs once per replica; deploy order (schema that adds before code that reads it, code that tolerates both before schema that removes); rollback path. Produces: failure and rollout notes.
5. **Layering.** Keep dependencies pointing inward: transport → application → domain ← infrastructure. Domain code does no I/O, repositories only persist, application services orchestrate, handlers translate. Produces: the layers touched, each with a reason.
6. **Data ownership.** One writer per datum. If a value can be fetched by ID or derived by a join or computation, derive it at read time; a stored copy needs a sync path, drift detection and a repair plan, and each of those is an entity. Produces: `source of truth → derived readers`.
7. **Entity gate.** An entity is anything a later engineer must understand and maintain: table, column, JSON key, field, endpoint, parameter, flag, cache key, file, document, migration, dual-read period, a new meaning for an existing state. For each, answer (a) which proven problem it solves (link the issue, log or failing test) and (b) why nothing existing can carry it (an optional parameter on an existing endpoint, a key in an existing JSON config; a new column only when you need an index or constraint). Missing either answer: do not add it. A new table or column that expresses a business concept needs the owner's decision (`harness auth request owner-decision --what "<the concept, and the proven problem>"`). Produces: table `entity | problem | why existing fails` in the PR plan.
8. **Treat data moves as entities.** Move data only when its current place is broken, not merely untidy; first answer "what breaks if it stays?". Produces: a reason to move, or no move.
9. **Blast radius.** List every caller of each changed symbol, endpoint, table or event: all repos, jobs, reports, and live traffic from access logs (calls per day). Before calling anything "existing" or "reusable", find its production caller. Produces: caller list marked breaks / behavior change / unaffected.
10. **Contracts.** Write the input, output and error semantics at each changed boundary; keep changes additive (new optional fields), or plan the ordered rollout of every consumer. Produces: contract delta.
11. **Hold a boundary with a check.** A boundary that matters becomes a `[[dod.item]]` that runs the project's own architecture tool (`harness bootstrap --boundaries` drafts it). Give it `path`, `bad` and `good`, with `{path}` in `run`: it then has to fail on the violating sample and pass on the clean one before it counts. Produces: a proven rule, or none.
12. **Decide and record.** Choose the smallest design that passes steps 1–11; write the decision and the strongest rejected alternative, one line each, with `harness checkpoint -m`. When a premise is later disproven, delete everything built on it. Produces: design note.

## Checks
- Can I name the bounded context, the module, the running service and the single writer?
- Does every new entity have a proven problem and a reason nothing existing can carry it?
- Is every value that can be looked up or joined derived rather than copied?
- Did I list every caller of every changed interface, including other repos, jobs and live traffic?
- Does the domain layer still perform no I/O?
- Is every contract change additive or covered by an ordered rollout?
- Do I know what a node death mid-request leaves behind, and how to roll back?

## Anti-patterns
- A column caching what one join yields → derive it; add an index if the read is slow.
- A second writer to a table "just for this job" → send the write through the owning service.
- Moving data because it "does not belong here" → if nothing breaks where it is, it stays.
- A new endpoint for a variant of an existing query → an optional parameter on the existing one.
- Business rules scattered across handlers and SQL → once, in the domain layer.
- A default-off activation flag that nobody will flip → ship the behavior with a working default, or do not ship it.
- Calling code reusable because it compiles → show its production caller first.
- Scaffolding kept after its premise failed → delete it with the premise.
- An interface with one implementation "for later" → concrete code now; extract at the second implementation.
