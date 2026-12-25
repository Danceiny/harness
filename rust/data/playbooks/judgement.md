---
name: judgement
title: Judgement
load_when: deciding whether something should be done at all, choosing between options that are hard to take back, saying no or stopping something, or looking back at an earlier choice
---
# Judgement

Judgement is what is left when no rule decides. It cannot be checked off; it grows when you write down what you expect before you know, and look again when you do.

## Method
1. **Ask whether it should be done at all.** Whose problem is it, how do you know that they have it, and what happens if nothing is done for three months? If the answer is "not much", say so before you plan. Produces: a reason in the words of the person who has the problem, or a no.
2. **Ask how hard it is to take back.** Easy: choose quickly, try it, go on; do not write a bet. Hard, such as data, a contract, a dependency others will build on or people's months: take the time. Produces: which of the two it is.
3. **Have a real second option**, and "do nothing" as the third. If you cannot say when the other one would be better, you have not understood it yet. Produces: what each is good for.
4. **Find the assumption that carries it.** Which one thing, if it is wrong, makes the choice wrong? Test that one first, with the cheapest thing that can fail: an hour of measuring, a call, a throwaway version. Produces: a fact in place of the assumption, `harness prove -- <command>`.
5. **Hear the strongest case against it** from somebody who would have to live with it, or from another agent session told to argue against. Produces: a changed choice, or a reason that survived.
6. **Choose, and say who chose.** If it is somebody else's to decide: `harness ask add "<question>" --who "<who>" --default "<your pick>"`. Produces: `## Decisions`, with the option that lost.
7. **Write down what you expect, before you know.** Something that will be seen and could fail to be: "support tickets about refunds under 5 a week", not "it is better". Produces: `harness bet add "<choice>" --over "<what lost>" --expect "<what will be seen>" --in 30d`.
8. **Look on the day.** `harness bet list`. Held, missed or unclear, with what shows it. Produces: `harness bet settle B-1 --missed --saw "<what was seen>"`.
9. **Read the pair, not the outcome.** A good call can end badly and a bad one well. What was knowable then? What would you look at first next time? Produces: a changed habit, or `harness lesson add "<rule>"` when there is a rule in it.

## What each layer asks
A layer is where you think from, not how big the work is.

| Layer | Ask |
|---|---|
| P5, the task | Is this what was asked, and is there a simpler way to the same end? |
| P6, the module | Which option can I still change in half a year, and what do I leave out on purpose? |
| P7, the system | Which assumption carries this design, and what will show that it was wrong while we can still turn? |
| P8, several teams | Is it best for the whole or only for us? Who pays for it, and have they said so? |
| P9, the platform | Is this the right problem now? What do we not do because of it, and what would make us stop? |
| P10, the company | What will be true in five years whether we act or not, and which door here closes behind us? |

These are the short form. `harness judge` asks at each fork what fits the work in hand, seen from its layer: worth, budget, who, then `harness judge option`, `harness judge test`, `harness judge turn`. It lists the scenes it knows; name the one that fits, `--scene <name>`, when the title did not find it. Look once from another height with `--layer P8`.

## Checks
- Can the choice be said in one sentence, with what lost?
- Could the expectation fail to happen, and would somebody notice?
- Was it written before the outcome, not after?
- Did the last miss of this kind change anything in this choice?

## Anti-patterns
- Two options, one of them there to lose → find when it would win, or say that there is only one.
- More analysis where a trial takes a day → try it.
- Long debate over what can be undone → choose; save the care for what cannot.
- "We have already put so much into it" → what is spent is spent; ask whether you would start it today.
- Rating a call by how it ended → luck looks like skill, and bad luck like a mistake.
- A bet for every small choice → a form nobody reads. A few a month, where being wrong would hurt.
