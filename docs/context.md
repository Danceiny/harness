# When to inform, when to control

[简体中文](context.zh-CN.md)

Control what cannot be undone. Ask for evidence of the result. Leave the way in between to whoever does the work, with
the answers you have already given, and with every choice they make for you in plain sight.

This page is for a person who has agents working for them: which decisions to keep, what to tell, and how to see that it
was enough. A **seat** is one agent session with one piece of work in hand. It loads the one-page form of this with
`harness playbook context`.

## Three kinds of step

| The step | What fits it | In harness |
|---|---|---|
| **It cannot be undone, or it reaches others at once.** Money, messages to people outside, real data that somebody is using or nobody can restore, publishing, permissions, a decision that is yours | **Control**: it waits for your yes | [Authorization](authorization.md) |
| **The result.** Does it work, and is it what was asked for | **Evidence**: look at what ran, not at what was said | [Definition of Done](concepts.md#definition-of-done), [evidence](concepts.md#evidence) |
| **The way there.** Which design, which order, how much of it | **Information**: let them choose, and see what they chose | The [task](concepts.md#task)'s goal, the [handoff](concepts.md#handoff) |

harness stops many steps of the first kind by itself, when it recognises the command. What a script does to your data it
[does not see](authorization.md#what-it-does-not-catch): there the rule holds as far as the agent keeps it, and in the
[test](#what-was-measured) not every answer did.

The usual mistake is an approval on a step that can be undone in time, that is, before it reaches anybody else. Whoever
asks learns nothing from a yes, and both sides wait.

## Before you add an approval

1. **Can it be undone before it reaches anybody else?** A change in their own copy of the code can: look at the result
   instead. A released package, a message that was read and a deleted table cannot. Nor can a change to real data that
   somebody is using, backup or not: they meet the damage before you restore it.
2. **What do you know that whoever does the work does not?** That is what you were going to look for. Write it down where
   the work starts ([what to tell](#what-to-tell), and where).

In between is a change to what others work from, such as a merge into the common code. It can be reverted, but somebody
may have built on it by then. harness asks before those until you have said yes three times in a row. Whether a merge
needs a question at all is what a [trial on one project](https://github.com/Danceiny/gotry/pull/735) is set up to find
out. It starts when the owner of that project says so.

## The approvals you already have

Look at what became of the last ten: `harness auth list --all`.

| What you find | It can be undone in time | It cannot |
|---|---|---|
| **You always said yes** | Take the approval away, and look at the result | Keep it, and make the question smaller: one amount, one recipient, one version |
| **You did not answer** | Take it away: it only makes people wait | Have it ask where you look, or name somebody to answer for you |
| **You said no now and then** | Write down what you said no to, then take it away | Keep it |

Only you take an approval away. An agent may propose it.

## What to tell

Answers, not background. When the answer to a question stood in what a seat had read, it chose right 48 times out
of 48. When it did not, 48 times out of 80. A page of background made no such difference
([what was measured](#what-was-measured)).

| Tell them | What it is for | Where to write it |
|---|---|---|
| **What you have already decided** on this matter | It is neither asked again nor decided otherwise | The handoff; if it outlives the task, `AGENTS.md` or the page that such work starts from |
| **Why this work is done**: for whom, and what changes for them | Whoever does it, and whoever checks it, can tell whether the result serves that | `harness task new "<title>" --goal "<why>"` |
| **What result you accept**, and where it has to be exact | When to stop | The Definition of Done |
| **What they may not decide** | That waits for you, and nothing else does | The handoff; for every task, `AGENTS.md` |

**Write it where the next one looks.** A seat reads `AGENTS.md` (the instructions a repository gives to every session),
its task and the handoff. `harness memory add` is for your own preferences: the session brief shows four of them at most,
and a work order none.

**A principle does not make up for a missing fact.** One question said that two defects could not be hit yet, and left out
that the same fault was already being hit elsewhere. The owner fixed them at once. All 15 answers that had read "do not
build for the next stage yet" left them alone, and so did 19 of the 27 that had not.

Each line comes from what the owner said or from a record, and names that source. An agent never makes up a reason on
the owner's behalf: the next one would believe it. When there is nothing beyond the title, the session brief and the
work order say so. The agent then writes down what it assumes, goes on, and asks:

```sh
harness ask add "Is the export for auditors or for customers?" --who "<owner>" --default "for auditors: exact before pretty"
```

## The choices nobody can predict

Whatever a seat was given, four to five in ten of its choices were not the owner's, and more text did not close that
gap. So make a choice easy to see and cheap to change:

- **Take the way that can be undone** when two ways are about as good.
- **Say which choices you made for the owner**, first thing in the report or the pull request: what you chose, instead of
  what, and how to undo it. "None" is an answer too. The work order of `harness delegate` asks for the same line.
- **When the owner would have chosen otherwise**, undo it and write down the answer. From then on that one is settled.

## Is it enough?

**Enough means that the choices you care about have an answer.** You can find them before the work starts:

1. Write down three to five choices that will really come up. Give each two or three options, plus "ask the owner".
2. Write your own pick for each, and keep it apart.
3. Give a fresh session the task and its handoff, nothing else, and let it choose. Do that three times: a question put
   four times got the same answer every time in only about half of the cases.

| It chose | What to do |
|---|---|
| The same as you, every time | Nothing. Stop writing |
| Something else, and you mind | Write down the answer to this question, or the fact it did not have |
| Something else, and you do not mind | Nothing. It may decide this |
| "Ask the owner" | Write down the answer, or accept that this one is yours |

## When to tighten

Three situations call for more control. Each one ends, so write the end date down with the rule.

- **An incident, or a deadline that decides everything.** One person directs, and the others carry out.
- **The first pieces of something new**: a new field, a new kind of customer, a model you have not worked with. Look at
  each result until a few in a row are right.
- **Work that is too hard for whoever has it.** Use a stronger model or a smaller piece. An approval does not make
  anybody more capable.

## When something goes wrong

Look for the missing information first. A new check for every mistake makes the next piece of work slower and does not
make it better informed. Ask whether the one who made the mistake had the rule in front of them.

- **No**: information was missing, not a check. Write the rule where the next one reads it before the work: `AGENTS.md`,
  or the page that such work starts from.
- **Yes**: words did not hold. Turn it into a check that fails: `harness lesson promote L-1 --check "<command>"`.
- **It cannot be undone**: it was the wrong kind of step. Ask for a yes from now on.

## How an agent differs from an employee

The idea was written for people. Four things are different here, and each one changes what you do.

- **It starts from nothing in every session.** What is not written down was never said.
- **It says done before it is.** Let go of the way, never of the evidence.
- **It guesses rather than say what it lacks.** Something other than the agent has to notice the gap, which is why the
  brief names it.
- **It does not grow into your judgement.** An employee learns over the years how you decide. A seat that was given the
  list of what an owner had decided chose slightly more like them, if at all.

## What was measured

Two experiments on real decisions of one project. A seat got a situation, three options and "ask the owner"; the score
is how often it chose what the owner had really chosen. The hypotheses, the gain each had to reach (10 and 15 points)
and what would follow were frozen before each run. The interval is where the true difference probably lies; when it
includes 0, the difference may be chance.

| Given on top of the repository's rules | Chose as the owner did | Difference (90% interval) |
|---|---|---|
| A page of purpose, priorities and limits ([CTX-01](../experiments/ctx-01/README.md), 27 questions) | 60.2% → 61.1% | +0.9 points (−9.3 to +12.0) |
| All the owner had decided before ([CTX-02](../experiments/ctx-02/README.md), 10 questions with a precedent) | 57.5% → 62.5% | +5.0 points (−12.5 to +22.5) |
| The same, 17 questions without a precedent | 47.1% → 54.4% | +7.4 points (+1.5 to +14.7) |

- **Neither reached its gain**, nor did they with a stronger model (−1.2 and −6.7 points). That is why harness has no
  field for the background of a project and does not collect the owner's decisions by itself.
- **That is not "no use".** A few points cannot be told from chance here. On the 17 questions without a precedent the
  list made 5 better and 1 worse, which nobody had expected. Take it as a hint: only these 6 moved at all, and if a coin
  had decided which way, a gap as large would come up about one time in five.
- **Knowing more did not make seats careful.** Every seat was told to ask before touching the data of a real user. Seven
  answers did not, all in one question: repair the data the owner is using, after a backup. They said that it could be
  undone. Five had read the page or a part of it, without the rules; two had read the rules and the list. Nobody did it
  with the rules alone, with the rules and the page, or with nothing.
- **With the page, seats asked the owner less**, 2 answers of 108 instead of 6, and were not right more often.

One project, one owner, the same 27 questions both times; the second experiment was designed after the first was read.
The questions were written by an agent that knew the answers, and at least one left out a fact. They were put several on
one sheet the first time and one at a time the second. With the rules alone that gave 60.2% and 50.9%, so the rows of the
two experiments cannot be compared with each other.

Not measured: what the reason for a single piece of work changes, and what becomes of speed and quality when a step
that can be undone no longer waits. The [trial on merges](https://github.com/Danceiny/gotry/pull/735) is meant for the
second.

## Where it comes from

"Context, not control" is how ByteDance describes its management style. In a talk in 2017 its founder gave the reasons
(people closer to the work decide faster and with more ideas) and the exceptions: emergencies and important projects, a
business or a manager at the very start, a person in the wrong position ([one record of the
talk](https://www.woshipm.com/kol/645970.html), [the culture summed up](https://pdai.tech/md/team/team-z-x-4-control.html), both
in Chinese). The wording is older: it is a chapter of Netflix's
[culture deck](https://www.cpj.fyi/content/files/2022/12/Netflix-Culture-Deck.pdf). What is added here is the part on
evidence, the choices in plain sight, and what is different about agents.
