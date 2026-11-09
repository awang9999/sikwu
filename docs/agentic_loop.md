# The agentic loop

How any task on this project gets done. The main agent (orchestrator) runs
the loop; subagents do the planning, implementation, and review. The human
owns the project, answers escalated questions, and tunes the settings below.
Subagents never talk to the human directly — every question percolates
through the orchestrator, so the human can address all of them in one place.

## Roles

- **Orchestrator** (main agent): runs the loop. Determines tasks (with the
  planner, for non-trivial work), writes briefs, spins up subagents,
  maintains the loop state and the open-questions register in
  `docs/orchestration_notes.md`, batches questions for the human, and
  delivers the final summary. The orchestrator delegates — it does not
  plan, implement, or review itself.
- **Planner** (`docs/planner_persona.md`): turns a goal into a task spec.
- **Software Engineer** (`docs/software_engineer_persona.md`): implements.
- **Principal Engineer** (`docs/principal_persona.md`): reviews code
  quality.
- **Mahjong Domain Expert** (`docs/mahjong_domain_expert_persona.md`):
  reviews rules and scoring against the ruleset in force. Consulted only
  on tasks that touch tiles, hands, rules, or scoring.
- **Human**: project owner. Confirms task specs, answers questions, reviews
  summaries, tunes settings, and unblocks pauses.

## Task determination

The loop starts from a determined task. Trivial tasks (doc fixes, small
edits) are determined by the orchestrator directly. For anything else, the
orchestrator spins up a Planner subagent: the planner scopes the goal into
one or more tasks, checks the open decisions in `docs/project_context.md`,
and returns a task spec (scope, acceptance criteria, verification commands,
open questions). The orchestrator presents the spec — batched with any
planner questions — to the human for confirmation before the loop starts.

## The loop

1. **Implement.** The orchestrator spins up a Software Engineer subagent
   with a brief containing: the persona and context docs to read first, the
   task spec (scope, acceptance criteria), the verification commands, the
   current `QUESTION_BIAS`, and the question policy (below). The
   implementer works, verifies, commits in logical units, and returns a
   completion report — or ends the turn with a batch of questions (below).
2. **Review.** The orchestrator spins up a Principal Engineer subagent with
   a brief containing: the persona and context docs to read first, the
   exact review scope (commit range), the spec, the verification commands,
   and the required output format (below). The reviewer runs the
   verification commands itself — it does not take the implementer's word
   for them — and returns findings classified as blocking or nitpick, then
   exactly one verdict line:
   - `VERDICT: APPROVED` — nitpicks (if any) are non-blocking.
   - `VERDICT: NOT APPROVED` — every blocking finding (correctness,
     security, semantic drift, untestable structure, or a design decision
     that will cost real money later) carries a concrete proposal.

   For tasks that touch tiles, hands, rules, or scoring, the orchestrator
   also spins up a Mahjong Domain Expert subagent in the same cycle,
   reviewing the same scope against the ruleset in force. The orchestrator
   merges both reviewers' findings: if either has a blocking finding, the
   cycle's verdict is `NOT APPROVED`, with all blocking findings from both
   listed.

   If a reviewer's output has no verdict line, the orchestrator asks it to
   reissue the verdict — that is not a cycle. A review that ends in a
   question (not a verdict) also consumes no cycle.
3. **Decide.**
   - `APPROVED` → stop. Give the human a summary: what changed and why,
     what was verified (commands run and observed results), assumptions
     made, and nitpicks, clearly marked non-blocking.
   - `NOT APPROVED` → hand the blocking findings to a Software Engineer
     subagent (resuming the implementer's session, or a fresh one with the
     previous completion report) for a fix pass, then go back to step 2.
     The fix pass is scoped to the blocking findings — no unrequested
     refactors. If the implementer believes a finding is a misreading of
     the spec or the rules, it marks the finding "disputed" with its
     reasoning instead of silently skipping it; the orchestrator escalates
     disputes through the question register before re-review.
   - When the rejection count reaches `MAX_REVIEW_CYCLES` → pause (step 4).
4. **Pause.** The orchestrator stops the loop, records the state, and gives
   the human a problem summary: the task, each review's blocking findings,
   what was attempted between reviews, and the recommended next step. The
   human unblocks by answering a design question, revising the spec,
   explicitly authorizing more cycles (only the human resets the rejection
   count), or taking over the work themselves.

Changes the human requests after an `APPROVED` summary are new tasks, not
new cycles.

## Questions and assumptions

Subagents may ask the human a question when they identify a critical
decision — through the orchestrator, in batches, so the human can address
all questions in one place.

**What counts as a critical decision.** A fork is critical if it is costly
to reverse (public API, data formats, ruleset semantics, new
dependencies), contradicts or would silently settle a decision in
`docs/project_context.md`, or blocks the rest of the task. Everything else
is local (naming, internal structure, test placement, error-message
wording): local choices are assumed, never asked about, and recorded in the
completion report so the human can see and veto them later.
`QUESTION_BIAS` (below) tunes the line between the two.

**How questions percolate.**

1. A subagent that hits a critical fork does not stop at the first one. It
   keeps working on everything that does not depend on the answer,
   collects all outstanding questions, and ends the turn with them in the
   question format below.
2. The orchestrator adds each question to the open-questions register (the
   loop state in `docs/orchestration_notes.md`, tagged with task,
   subagent, and cycle) and presents the register to the human as a single
   list — every open question, from every subagent, together. The human can
   answer any of them or defer some; a deferred question stays in the
   register and the subagent proceeds under the stated assumption, marked
   in the report.
3. Once answered, the orchestrator records the answer (design-decision
   answers go to `docs/project_context.md`; the rest stay in the loop
   state), closes the question, and resumes the subagent — the same
   session, with the answers folded into the instruction — to continue the
   task.

**Question format** (one line each, so the register stays readable):

```
[Qn] (task, subagent, cycle) — the question. Context: why it matters,
options considered, and the assumption that would be made if it went
unanswered.
```

The last clause matters: every question states what the subagent would
assume if left unanswered, so the human can answer "your assumption is
fine" in one word.

**Completion report** (end of every implementer run): changes made,
verification (commands run and observed results), assumptions made, open
questions (if any, in the format above), and what was deliberately left
out.

## Settings (tunable by the human)

Settings live here; the human edits them. Changes take effect from the next
task, and the orchestrator notes them in the loop state.

- `QUESTION_BIAS: BALANCED` — how often subagents ask vs. assume.
  - `ASK_FIRST` — ask when in doubt; assume only trivial, local,
    easily-reversed details.
  - `BALANCED` — assume anything reversible within the task; ask only for
    forks that touch the public API, data model, ruleset semantics, new
    dependencies, or a documented decision.
  - `ASSUME_FIRST` — assume unless it contradicts a documented decision in
    `project_context.md` or hard-blocks the task; ask only when blocked.
- `MAX_REVIEW_CYCLES: 2` — consecutive `NOT APPROVED` verdicts after which
  the loop pauses and goes to the human. Only the human resets the count.

Current values and why: the project is pre-implementation, and the open
design decisions in `project_context.md` are exactly the costly-to-reverse
class, so `BALANCED` keeps them as questions while assuming the rest. As
those decisions land, move `QUESTION_BIAS` toward `ASSUME_FIRST` so the
loop runs with fewer pauses.
