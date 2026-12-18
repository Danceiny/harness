---
name: business-architecture
title: Business Architecture and Ownership
load_when: before changing behavior that other teams, roles, partners or customers own or consume, when product or PM wording must be mapped onto code, when a change spans several owners, or when stating business impact
---
# Business Architecture and Ownership

Systems mirror the organizations that build them (Conway's law), so before changing behavior find who owns it, who consumes it and who decides. Make the change where its owner lives, in the owner's language.

## Method
1. **State the behavior** from the user's side in one sentence: actor, action, outcome ("a customer cancels inside the free window and is refunded in full"). Produces: behavior statement.
2. **Map ownership with evidence.** Produces: table `behavior | owner | consumers | decider | evidence` in the handoff.
   - Owner: the team, role or service that defines the rule (CODEOWNERS, service catalog, module docs, who changed the rule's code in the last six months).
   - Consumers: everything that reads or depends on it (callers in every repo, API clients in access logs, reports, scheduled jobs, partners).
   - Decider: who may change the rule (product owner for flows, finance for money rules, tech owner for models and names).
3. **Place the change with the owner.** The rule lives in the owner's module or service; consumers adapt through its contract. About to implement the rule in a consumer (a UI computing a price, a report re-deriving eligibility)? Move it to the owner or call the owner instead. Produces: location plus a one-line reason.
4. **Count the owners touched.** Produces: contract note or rollout order.
   - One: proceed.
   - Two: agree the contract first: shape, version, error semantics, who ships first.
   - Three or more: a design smell (one concept split across the wrong boundary) or a cross-org rollout. Either move the concept to one owner, or order the rollout: backward-compatible producer first, consumers next, cleanup last, with one named coordinator.
5. **Translate the wording.** Map every product, PM or UI term in the request to the code's ubiquitous language (glossary, domain types, tables). A UI label is an alias, not a concept. A term with no mapping becomes an open decision for the tech owner, defaulting to the nearest existing code name. Never add a field or entity to match a UI word. Produces: table `request word | code name | defined in`.
6. **Assess each consumer**: breaks, changes behavior, or unaffected; every break gets a migration path and a place in the rollout order. Produces: consumer impact list.
7. **State business impact as who / how much / how long.** Who: which customers, roles or partners, and how many. How much: money, orders, requests or errors, with units and source. How long: since when, until when. Write `unknown` plus how to find out for any gap. Produces: a `Business impact` block in the task or report.
8. **Route rule changes to the decider.** A new concept, entity, state or money rule commits the business: `harness auth request owner-decision --scope "<the rule>" --what "<the change, and the proven problem it solves>"`. State the default you take and build everything the decision does not block. Produces: request id and stated default.

## Checks
- Can I name the owner, every consumer and the decider, each with evidence?
- Does the rule live in exactly one place, inside its owner's module or service?
- With two owners, is the contract agreed; with three or more, is there a rollout order and a coordinator?
- Does every request term map to an existing code name or to a recorded open decision?
- Did I add zero entities whose only justification is UI wording?
- Does the impact statement give who, how much (with units) and how long?

## Anti-patterns
- Patching the consumer because it is the repo you have open → change the owner, or hand the owner a precise change request.
- Copying a business rule into a UI or report "for speed" → expose it from the owner and call it.
- Adding an `is_vip` column because the mockup says "VIP" → map it to the existing concept (say, customer tier) or record an open decision.
- Producer and consumer changes shipped together with no order → backward-compatible producer first, then consumers, then cleanup.
- A new module or service nobody owns → name its owner first, or put the code in an existing owner's module.
- "Impact: better user experience" → who, how much, how long, with numbers.
- Asking the PM to name a technical concept → the tech owner binds new terms; PM words become aliases.
