# Golden files

Recorded from the TypeScript build at commit `0517638` (0.7.0), the reference for the Rust rewrite
(docs/decisions/0007-rust.md). Do not edit by hand.

| Folder | Holds |
| --- | --- |
| `providers/` | The request each provider SDK sent for one fixed set of conversations, a sample reply, and how it was parsed |
| `tools/` | Every built-in tool: name, description, schema; the ultradesk playbooks |
| `prompts/` | Assembled prompts per model tier, role and profile; loaded skills and agents |
| `calls/` | Arguments and results of 536 plain functions, logged while the old test suite ran |
| `home-0.7.0/` | A data folder written by 0.7.0, and `expected.json`: what 0.7.0 reads back from it |

In `calls/`, values JSON lacks are tagged with `$`: `undefined`, `-0`, `number` (NaN, ±Infinity), `date`,
`set`, `map`, `error`. Left out: functions whose result changed between two equal calls, cases that name a
folder of the recording machine, and one case (`mathOnlyCommand`) with half of a surrogate pair, which a
Rust string cannot hold.

`recorders/` keeps the scripts. To run them again, check out `0517638`, copy them to `golden/` without
`.txt`, and run them with Bun.
