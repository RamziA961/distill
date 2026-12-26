# Extending distill

How to add the things most often added, so each new one is reachable everywhere it should
be. The [architecture's rules](ARCHITECTURE.md#rules) say why it is done this way. Change a
recipe here when the way of doing it changes.

- [A command](#a-command)
- [A control-server method](#a-control-server-method)
- [A command-line command](#a-command-line-command)
- [A library function for scripts](#a-library-function-for-scripts)
- [A ready-made step](#a-ready-made-step)
- [A modelling guide, recipe or eval](#a-modelling-guide-recipe-or-eval)

Whatever you add, update the docs it touches in the same change:

| When you change | Update |
| --- | --- |
| How the code is structured, or why | [ARCHITECTURE.md](ARCHITECTURE.md) or the page of its area, and a row in [CHANGELOG.md](CHANGELOG.md) |
| How a module works, or add one | Its opening `//!` comment |
| What the window offers, or its keys | [USING.md](USING.md) |
| The command line | [CLI.md](CLI.md) |
| The control server or the MCP server | [DRIVING.md](DRIVING.md) |
| Tasks, tests or Cargo features | [DEVELOPING.md](DEVELOPING.md) |
| What a word means here | [GLOSSARY.md](GLOSSARY.md) |

## A command

Something done to the open object: an edit to its pipeline, a file operation, an export.

1. Add a variant to `Command` in `crates/distill_protocol/src/command.rs`. Its doc comment
   and its fields' become the MCP tool's description and schema, so write them for someone
   calling it cold: what it does, what each field means, the defaults. If it has something
   to say back, add an `Outcome` variant too.
2. Carry it out in `command::run` (`src/command.rs`), which hands each kind to a system of
   its own: step edits in `src/object/steps.rs`, file commands in `src/object/files.rs`,
   exports in `src/output.rs`. Answer with an `Outcome`, or a `CommandError` that says why
   not.
3. If the editor or a key should do it, send it as a message from there, the same command;
   ask for paths and about unsaved changes before sending, never inside it.
4. Say what it bears on in `CommandKind::effect`, which does not compile until you do. The
   MCP server offers it as a tool by itself and goes by that: whether to wait before it, and
   what to answer with besides what went wrong (`crates/distill_mcp/src/reply.rs`). Check
   the tool reads well.
5. Test that it reads from JSON (`command.rs`'s tests) and that it does what it says.

## A control-server method

Something to ask the app that is not a change to the object: looking, measuring, status.

1. In `crates/distill_protocol`: the method's name in `method` (`lib.rs`), with a doc
   comment naming its parameters and answer; the parameter and answer types in a module of
   their own, with `JsonSchema`, doc comments on every field, and `deny_unknown_fields` on
   what is sent.
2. In the app: a handler in `src/remote.rs`, or `src/remote/<name>.rs` if it is more than a
   few lines, registered with `with_method_main`. Read parameters with `parse`; refuse with
   `invalid` for bad parameters and `refused` for what cannot be done as things stand. List
   it in `src/remote.rs`'s opening comment and in [DRIVING.md](DRIVING.md).
3. In the MCP server, `crates/distill_mcp/src/tools.rs`: a `Tool` in `list` with a
   description written for a model, its schema from the protocol type, read-only if it
   changes nothing; and its call in `call`. A method that reads the model waits for
   `settled` first, so it sees every change made before it.
4. Add the tool to every eval's `allowed_tools`; a test fails until you do.
5. If it changes how a model is best worked, say so in the modelling guide.

## A command-line command

A job done on an object, with a window or `--headless`: `distill export`, `distill measure`.

1. Add a variant to `Job` in `src/launch.rs`, with an `Args` struct that flattens in
   `ObjectArgs` for the file, `--headless` and `--timeout`, and its own options. Their doc
   comments are its `--help`. Name options after the protocol's fields where there is one,
   and give each a flag rather than JSON; return its object in `Job::object`.
2. Carry it out in `src/job.rs`, where `drive` matches on the command once every step ran,
   through the same command or system the control server uses. Print the answer to stdout
   and nothing else there; return an error if it fails.
3. Test its parsing in `src/launch.rs`, and the command itself in `tests/headless/`, which
   runs the binary.
4. Describe it in `docs/CLI.md`: usage, options, what it prints and how it fails.

## A library function for scripts

1. Write it in the module it belongs to in `crates/distill_gpu/src/shaders/` (`sdf` for
   shapes and booleans, `space` for moving points, `noise`, `pattern` for texturing,
   `script` for reading the field). Document it with `///`: what it does, its parameters and
   their units, how to call it from a step, and whether it keeps distances true. Only `///`
   items reach the reference a script author reads; helpers take plain `//`.
2. A new module for scripts goes in `SCRIPT_MODULES` (`shaders/reference.rs`) and in
   `shaders.rs`'s list of files, with an opening comment saying what it is for.
3. Test it on a GPU in `crates/distill_gpu/tests/gpu/scripts.rs` against the same formula on
   the CPU.
4. If it bends distances, add it to that list in `skill/modelling/distances.md`.

## A ready-made step

1. Write its script as `assets/steps/<name>.distill.wesl`. Its opening comment's first
   paragraph is what it does, and its second when to use it; the window and MCP show both,
   and search looks in them, so use the words someone would look for. Explain each
   `override` in a comment above it, which shows when its name is hovered over.
2. Put `@starts_at(bottom + 0.02 * height)` before an `override` whose value depends on the
   model. `Places` in `crates/distill_gpu/src/attributes.rs` has the places and sizes there
   are. Put `@choices(Union, Subtraction)` before one that is a choice, naming 0, 1 and on.
3. List it in `READY_MADE`, there, in its category.
4. Draw its picture: say how in `scripts/step-pictures`, then run that with the app open
   through `mise run run-remote`. Build again to see it.
5. Test what it does to a ball in `src/ui_tests/gpu.rs`.

## A modelling guide, recipe or eval

- Guides are Markdown in `crates/distill_mcp/skill/`, built into the server; a new one is an
  entry in `crates/distill_mcp/src/guides.rs`, whose description says when to read it.
  `modelling.md` is read before every task, so it holds only what every model needs: put the
  rest in a page of its own in `modelling/` or `recipes/`. The list of pages at its end is
  made from their descriptions, and tests check that every file is served and every
  `distill://` link leads to one.
- Evals are folders in `crates/distill_mcp/skill/evals/`: `prompt.md` (settings, then the
  task), `case.yaml` and `graders/`. `case.yaml`'s `expected_outcome` and the grader say the
  same thing; a test fails when they differ, or when `allowed_tools` misses one of the
  server's tools.
- Benchmark tasks are objects in `assets/benchmark/`, each with a test in
  `tests/headless/benchmark.rs` that measures its result with `distill measure` against what
  the task asks for, worked out by hand. Give each value worth changing an `override` the
  test can edit, to compare the pipeline with and without what it adds.
