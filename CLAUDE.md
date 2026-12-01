# Development agent instructions
Read README, docs/INDEX.md, architecture, security, roadmap, backlog, and all specifications relevant to the task. The owning requirement is authoritative; ADRs explain rationale. If conflict exists, stop affected work and document it rather than guessing.

For each slice: identify IDs and dependencies; inspect repository; propose small plan; implement smallest working behavior; run formatting, lint, unit/integration/contract tests and relevant security/performance/evaluation checks; record actual evidence; update docs and backlog. Never mark planned features complete without test evidence. Do not generate empty architecture scaffolding merely to satisfy directory names.

Start with M0 only. Do not implement all engines in parallel. Minor local implementation choices may be documented without approval; changes to architecture, scope, security, public exposure or material cost require owner approval. Do not use paid APIs without authorization. Never commit secrets, user data, model weights, raw logs or real datasets. Use synthetic fixtures. Do not weaken safety controls for test success. Report blockers and exact commands actually run.
