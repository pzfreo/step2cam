# Contributing to step2cam

step2cam is an experiment, and feedback is as welcome as code. You don't need to be a Rust
developer, or a machinist, to help. Both kinds of knowledge are useful, and the project needs
more of the machining kind.

Please read the caution at the top of the [README](README.md) first. Nothing from step2cam has
been run on a real machine, and contributions must not suggest otherwise.

## Ways to help

- **Report a wrong rule.** Every decision in a plan names the rule that made it, so "rule X is
  wrong here, because…" is the most useful report. Say what the part was, what the plan did and
  what a machinist would do instead. [Open an issue](https://github.com/pzfreo/step2cam/issues).
- **Add test parts.** A STEP file, a note on what it should produce, and the plan you'd expect.
  Parts with a real drawing, tolerances or PMI are especially wanted, because tolerances and
  GD&T are today only warned about. See [tests/fixtures/README.md](tests/fixtures/README.md)
  and make sure you have the right to share the file; the licence goes beside it.
- **Improve machining rules and data.** Rules live in `rust/capp/rulebase` as data with cited
  sources. A rule change needs a source (a tool catalogue, a machine maker's data, a handbook)
  and a test.
- **Add tool libraries and machines.** See [docs/tool-library.md](docs/tool-library.md) and
  [libraries/README.md](libraries/README.md). Say where each number came from.
- **Write a CAM adapter.** The plan JSON (`specify-cam-plan` v1, described in
  [docs/plan-format.md](docs/plan-format.md) and `schemas/plan-1.schema.json`) is meant to be
  CAM-independent. camlib is one consumer of it, through `rust/src/job.rs`. An adapter for
  another system (NX, Mastercam, FreeCAD Path and others) would read the same plan. If the plan
  lacks something an adapter needs, open an issue describing the gap before working around it;
  fixing the plan format is the point of a second adapter.
- **Improve validation.** Checks that catch a bad plan before it reaches a machine are always
  welcome.

For anything larger than a small fix, open an issue first so we can agree the approach.

## Principles

These keep the project trustworthy. Changes that break them will be sent back.

1. **Agents propose, code decides.** Anything from an AI agent (a feature grouping, a tool
   choice, inferred PMI) goes through the same checks as a rule's choice. It is recorded in the
   plan as coming from an agent, with its reason, and never presented as source data. See
   [docs/agents.md](docs/agents.md).
2. **Every decision is traceable.** A planning choice names the rule, the user or the agent that
   made it.
3. **Nothing is guessed.** A missing tool, a missing answer or an unsupported feature is
   reported, not filled in with a plausible value.
4. **Numbers have sources.** Feeds, speeds, limits and rules cite where they came from.

## Setting up

You need Rust (the toolchain is pinned in `rust/rust-toolchain.toml`) and Node for the report
tests.

```bash
rust/fetch-camlib.sh    # camlib at the pinned commit
cargo test --release --workspace --manifest-path rust/Cargo.toml
npm ci --ignore-scripts && node tests/report.mjs && node tests/post.mjs
```

[docs/plan-format.md#tests](docs/plan-format.md#tests) says what each suite covers. To build
the browser demo, see "The demo" in the README. Feature recognition lives in
[specify-pmi](https://github.com/pzfreo/specify-pmi) (formerly specify-core); if a problem is in recognition, report
it there, or here if you aren't sure.

## Pull requests

- Branch from `main`, keep each pull request to one change, and say what it changes and why.
- Run the tests above. Add or update a test for any change in behaviour.
- If you change the plan format, update `schemas/` and [docs/plan-format.md](docs/plan-format.md)
  in the same pull request.
- Documentation is written in plain English for people who may not be programmers or machinists.
  Explain terms the first time you use them.
- By contributing you agree your work is licensed under [Apache-2.0](LICENSE).
