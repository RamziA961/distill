# Extending distill

This page explains how to add the things that are most often added, so that each one is
available everywhere it should be. The [architecture's rules](ARCHITECTURE.md#rules) explain
the reasons behind these recipes. If the way to do something changes, update its recipe
here.

- [A command](#a-command)
- [A control-server method](#a-control-server-method)
- [A command-line command](#a-command-line-command)
- [A library function for scripts](#a-library-function-for-scripts)
- [A ready-made step](#a-ready-made-step)
- [A modelling guide, recipe or eval](#a-modelling-guide-recipe-or-eval)

Whatever you add, update the docs it affects in the same change:

| When you change | Update |
| --- | --- |
| How the code is structured, or why | [ARCHITECTURE.md](ARCHITECTURE.md) or the page for its area |
| How a module works, or if you add a module | The `//!` comment at the top of the module |
| What the window offers, or its keys | [USING.md](USING.md) |
| The command line | [CLI.md](CLI.md) |
| The control server or the MCP server | [DRIVING.md](DRIVING.md) |
| Tasks, tests or Cargo features | [DEVELOPING.md](DEVELOPING.md) |
| What a term means | [GLOSSARY.md](GLOSSARY.md) |

## A command

A command does something to the open object, such as editing its pipeline, opening or saving
a file, or exporting.

1. Add a variant to `Command` in `crates/distill_protocol/src/command.rs`. The doc comments
   on the variant and its fields become the MCP tool's description and schema, so write them
   for a caller who has no other context: what the command does, what each field means, and
   the defaults. If the command has something to report back, add an `Outcome` variant too.
   Say which of the command's fields are paths in `paths.rs`, next to it. The code does not
   compile until you do. Give paths in an `Outcome` the same serde attributes as the others.
2. Carry out the command in `carry_out` (`src/command.rs`). It takes the command apart,
   calls a function that knows nothing about commands, and turns what that returns into an
   `Outcome`. Step edits are in `src/object/steps.rs`, and opening and saving in
   `src/object/files.rs`. If it cannot be done, return a `UserError` that says why.
3. If the editor or a key should trigger the command, send the same command from there as a
   message. Ask for paths, and about unsaved changes, before you send it, never inside the
   command.
4. Declare what the command affects in `CommandKind::effect`. The code does not compile
   until you do. The MCP server offers the command as a tool automatically, and uses this
   information to decide whether to open a window for it, whether to wait before running it
   and what to include in the answer besides any errors (`crates/distill_mcp/src/reply.rs`).
   Check that the tool's description reads well.
5. Test that the command can be read from JSON (in the tests of `command.rs`) and that it
   does what it says.

## A control-server method

A method asks the app for something without changing the object, such as rendering,
measuring or reading the status.

1. In `crates/distill_protocol`, add the method's name to `method` (`lib.rs`), with a doc
   comment that names its parameters and answer. Put the parameter and answer types in their
   own module. Derive `JsonSchema`, write a doc comment for every field, and use
   `deny_unknown_fields` on the types that clients send. Implement `Paths` for the
   parameters, which says which fields are paths.
2. In the app, add a handler in `src/remote.rs`, or in `src/remote/<name>.rs` if it is more
   than a few lines, and register it with `with_method_main`. Read the parameters with
   `parse`. Answer with `invalid` if the parameters are wrong, and with `refused` if the
   request cannot be done in the current state. List the method in the comment at the top of
   `src/remote.rs` and in [DRIVING.md](DRIVING.md).
3. In the MCP server, in `crates/distill_mcp/src/tools.rs`, add a `Tool` to `list` and its
   call to `Call::tool`. Write the tool's description for an agent, take its schema from the
   protocol type, and mark it as read-only if it changes nothing. A method that reads the
   model has to wait for `settled` first, so that it sees every change made before it. A
   method that only helps another tool with its work, as `distill/export` does, needs no
   tool of its own.
4. Add the tool to the `allowed_tools` of every eval. A test fails until you do.
5. If the method changes the best way to work on a model, describe this in the modelling
   guide.

## A command-line command

A command-line command does a job on an object, with a window or with `--headless`. The
existing ones are `distill export` and `distill measure`. A command that only needs a mesh
file, such as `distill mesh check`, is not a job: add it to `MeshCommand` instead, and carry
it out in `src/cli/mesh.rs`.

1. Add a variant to `Job` in `src/cli/launch.rs`, with an `Args` struct. The struct flattens
   in `ObjectArgs`, which provides the file, `--headless` and `--timeout`, and adds the
   command's own options. The doc comments become the `--help` text. If the protocol has a
   matching field, name the option after it. Give each option its own flag instead of
   accepting JSON. Return the command's object in `Job::object`.
2. Carry out the job in `src/cli/job.rs`, where `drive` matches on the command once every
   step has run. Use the same command or system that the control server uses. Print only the
   answer to stdout, and return an error if the job fails.
3. Test how the arguments are parsed in `src/cli/launch.rs`, and test the command itself in
   `tests/headless/`, which runs the binary.
4. Describe the command in `docs/CLI.md`: its usage, its options, what it prints and how it
   fails.

## A library function for scripts

1. Write the function in the module where it belongs, in `crates/distill_gpu/src/shaders/`:
   `sdf` for shapes and booleans, `space` for moving points, `noise` for noise, `pattern`
   for texturing, `lattice` for filling a model with rods or walls, or `script` for reading
   the field. Document it with `///`: what it does, its parameters and their units, and
   whether its output is still a true distance. Then give at least one example between two
   lines of three backticks. An example is the body of a script's `sdf`, and can use any
   library function without importing it. Documented functions appear in the app and in the
   reference for script authors, so use plain `//` for helpers. The tests fail if a
   description or an example is missing, or if an example does not compile.
2. If you add a new module, add it to `SCRIPT_MODULES` (`shaders/reference.rs`) and to the
   two lists in `shaders.rs`: the files, and the shaders that have a page in the Rust docs.
   Start the module with a comment that says what it is for, as this is what the page shows.
3. Test the function on a GPU in `crates/distill_gpu/tests/gpu/scripts.rs`, against the same
   formula on the CPU.
4. If the function distorts distances, add it to the list of functions that do in
   `skill/modelling/distances.md`.

## A ready-made step

1. Write the step's script as `assets/steps/<name>.distill.wesl`. In the comment at the top,
   use the first paragraph to say what the step does and the second to say when to use it.
   The window and the MCP server show both paragraphs, and search looks in them, so use the
   words that someone would search for. Explain each `override` in a comment above it, which
   is shown when you hover over its name.
2. If the value of an `override` depends on the model, put an attribute such as
   `@starts_at(bottom + 0.02 * height)` before it. `Places` in
   `crates/distill_gpu/src/attributes.rs` lists the positions and sizes you can use. If an
   `override` is a choice, put an attribute such as `@choices(Union, Subtraction)` before
   it, which names the values 0, 1 and so on. If some values cannot work, such as a length
   below 0, put `@min(0.0)` or `@max(0.5 * size)` before it. Keep these for what cannot
   work: agents are refused a value past them. Work a limit out from the same measure as the
   value's start: beside `@starts_at(height)`, `@min(0.01 * height)` and not `size`, which
   on a flat model may be more than the start. Give an angle `@nudge(0.087266)`, which is 5
   degrees. Say the unit in the comment.

   Put a unit before every length, which gives its field a list of units. `@unit(model)` is
   for the sizes and positions of the design, which grow with the model. `@unit(real)` is
   for a length that depends on the printer, the material or the fit, such as a wall, and
   should not grow. It starts in the unit of the model's size.
3. Add the step to `READY_MADE` in `src/object/ready_made.rs`, in its category.
4. Create the step's picture. Describe how to draw it in `scripts/step-pictures`, then run
   that script while the app is running through `mise run run`. Build the app again to see
   the picture.
5. Test what the step does to a ball in `src/ui_tests/gpu.rs`.

## A modelling guide, recipe or eval

- **Guides** are Markdown files in `crates/distill_mcp/skill/` that are built into the
  server. To add one, add an entry to `crates/distill_mcp/src/guides.rs` with a description
  that says when to read it. Agents read `modelling.md` before every task, so it should
  contain only what every model needs. Put everything else in a separate page in
  `modelling/` or `recipes/`. The list of pages at the end of `modelling.md` is generated
  from the descriptions. Tests check that every file is served and that every `distill://`
  link leads to one. Guides should help with any task, so do not spell out the steps or
  sizes that an eval asks for: the eval would then only test whether the agent can copy
  them.
- **Evals** are folders in `crates/distill_mcp/skill/evals/`. Each contains `prompt.md` (the
  settings, then the task), `case.yaml` and `graders/`. The `expected_outcome` in
  `case.yaml` has to match the grader. A test fails if they differ, or if `allowed_tools` is
  missing one of the server's tools.
- **Benchmark tasks** are objects in `assets/benchmark/`. Each has a test in
  `tests/headless/benchmark.rs` that measures its result with `distill measure` and compares
  it with what the task asks for, worked out by hand. For each value that is worth changing,
  add an `override` that the test can edit, so that it can compare the pipeline with and
  without what the value adds.
