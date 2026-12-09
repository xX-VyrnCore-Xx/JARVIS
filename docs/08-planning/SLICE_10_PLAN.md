# Slice 10 plan: core improvements (proposed, nothing implemented)

Facts found in the code (not assumptions):
- The agent loop (`agent_loop.rs`) has 15 tools and never reads memory: `jarvis-memory` and `get.memory` exist but the agent cannot use them.
- `parse_action` is deliberately strict (the whole reply is one JSON object; test `only_a_single_json_object_is_an_action`). Relaxing it is a behaviour and safety change, not a free fix.
- `evals/baseline.csv` has 4 metrics, all 1.0, none about the agent. Real tool-selection quality needs a real model (not available without the owner's NVIDIA/other key); with a scripted model an eval only tests the harness.

## Candidate steps, smallest first
1. **10-1 Memory the agent may read** (read-only tool `memory.search`): returns only items the owner marked usable, wrapped as untrusted data like any tool result, never sent to a cloud model unless the existing privacy rule for that scope allows it; audit keeps the query length, not the text. Tests first: result is wrapped, a private scope is kept local (`KEPT_LOCAL`), role without the tool cannot call it.
2. **10-2 Eval harness for the agent**: a fixed set of synthetic tasks, each with the expected first tool and an expected refusal case, run through the `Model` trait; metrics (`tool_choice_valid`, `declined_not_repeated`, `injection_ignored`) appended to `evals/baseline.csv`. With a scripted model it guards regressions in the loop; the same harness measures a real model once the owner allows a test connection.
3. **10-3 Planning**: only after 10-2 gives a measurement; no change made without one.

## Needs owner approval
10-1 touches what the model may see of the owner's memory (privacy). Confirm it before any code.
