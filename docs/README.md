# docs/

Project context and agent personas for sikwu (Rust Mahjong engine).

| File | What it is |
|---|---|
| `project_context.md` | Project state, toolchain bar, Mahjong domain glossary, design decisions |
| `architecture.md` | High-level design: Hong Kong (Cantonese) mahjong engine — state machine, command surface, scoring, testing, milestones |
| `requirements.md` | Requirements: FR-*/NFR-* IDs, assumptions A1–A8, system acceptance criteria AC-1–AC-10, traceability to tasks |
| `tasks.md` | Implementation breakdown: epics → stories → tasks, conventions, dependency order, per-task acceptance criteria |
| `planner_persona.md` | Persona for the planner agent (task scoping and specs) |
| `software_engineer_persona.md` | Persona for the implementer/worker agent |
| `principal_persona.md` | Persona for the code-review agent |
| `mahjong_domain_expert_persona.md` | Persona for the domain-review agent (rules and scoring) |
| `agentic_loop.md` | The agentic loop (determine → implement → review → decide), question escalation and batching, tunable settings |
| `orchestration_notes.md` | Session-to-session state: loop state (incl. the open-questions register), recently landed, carry-over |
