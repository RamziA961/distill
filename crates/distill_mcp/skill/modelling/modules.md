# Sharing sizes and functions between steps

A module is a named text of parameters and functions that belongs to the object. The steps
import from it as from the library, so a size that several steps depend on is written once,
and changing it moves all of them together.

## When to make one

- **Several steps need the same size or formula**: the radius that a hub, its bore and its
  blades are all placed by, or the curve that both a wall and the cut beside it follow.
- **Not for a single step**, and not for what the library has already. A size that only one
  step uses stays in that step, where the user can see and tune it.

Plan the shared sizes before the steps, as you would for a drawing, and give each module one
subject: `wheel` for the sizes of the whole, `blades` for the shape of a blade.

## Writing and using one

`add_module` adds it, `set_module` replaces its text, and `rename_module` changes its name
everywhere it is imported. It has `override` parameters with their comments and attributes,
constants and functions, and may import from the library and from other modules, but it has
no `sdf`:

```wgsl
// The outer radius of the wheel.
@unit(mm) @min(1.0)
override radius: f32 = 50.0;

// The distance to the rim, from the axis.
fn rim(p: vec3<f32>) -> f32 {
    return length(p.xz) - radius;
}
```

A step then imports what it needs, by the module's name after `object`:

```wgsl
import object::wheel::{radius, rim};

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return max(d, rim(p));
}
```

- **Add the module before the steps that import from it.**
- **Name it for its subject**, in lowercase, when you add it. Without a name it is called
  `module_1`, which tells the user nothing. WGSL reserves some common words, such as
  `layout`, `shared` and `common`, which are refused.
- **Change a name with `rename_module`**, not by adding another module and removing the
  first: the steps and modules that import it then follow, as a single change to undo.
- **A formula can work out a value from others**, also from those of another module:
  `override ring: f32 = sun + 2.0 * planet;`. Constants can be imported too.
- **Set its values** with `set_value` and `module` instead of `step`:
  `{"module": "wheel", "name": "radius", "value": 45}`. Every step that uses it follows.
- **`status` lists the modules** with their parameters, and their texts with
  `scripts: true`.
- **Tell the user which sizes are in a module.** The window lists the modules above the
  steps, and shows their values there and below each step that uses them.

## Moving what steps repeat into a module

1. Measure the model first: its volume, and its surface at a few places.
2. Look for the same `override`, constant or function in several steps. Values that are only
   equal by chance, such as two bevels of the same width, stay apart.
3. Look for numbers that were worked out from others by hand, such as a radius that is half
   of a tooth count times a size. Write the formula in the module instead, so that they
   follow.
4. Add the modules, then change the steps one at a time. The model stays the same
   throughout, so measure it again after each: a difference is a mistake in the step you
   just changed.
5. Change a shared value to see that everything follows, and `undo` it.

## Changing one that is in use

While a module does not compile, or a step no longer fits it, the model stays as it was. To
change what a function takes, set the module and then each step that calls it: nothing half
changed is ever shown, and the model follows once all of them fit again. The answer has the
mistake in `failing_modules`, and only names the module for the steps that it stops, in
`failing_steps`.
