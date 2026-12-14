# Recipes (test copy)

The registry Reacher CM reads recipes, plugins and themes from is
[rsipka/ReacherCM-Registry](https://github.com/rsipka/ReacherCM-Registry). Add
or change recipes there; its README and CONTRIBUTING.md explain the recipe
format, the danger levels and what review looks for.

This directory keeps a copy of its recipes and tooling only because the app's
own tests parse these scripts with the Rust parser (`src-tauri/src/recipe/mod.rs`,
through `include_str!`) and check that none understates its risk. The JS
validator and the Rust parser hold separate copies of the header grammar, so
drift shows up as a test failure here. Keep the copy in step with the registry.
