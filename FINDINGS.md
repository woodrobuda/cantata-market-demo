# khoros-cantata-python gaps found while building this demo

Copyright 2026 Roy Woods

The library was used unchanged (commit a9ba65c). Every gap below is worked
around inside this demo.

1. **No per-instance operator state.** `NativeOperatorRegistry` keys operators by
   (toolbox, oname), and `NativeOperator` is a stateless `fn(params, inputs)`.
   Two glyphs of the same type can't hold their own rolling windows.
   *Workaround:* after `WorkspaceExecutor.restore`, rebind each `Node.executor`
   to its own glyph object (`market_demo/runtime.py`).
2. **No streaming / re-trigger model.** `Workspace.run()` makes one dataflow pass
   and finishes. There is no source-driven scheduling or timer.
   *Workaround:* call `reset()` + `run()` once per tick.
3. **`Workspace.reset()` clears workspace variables** (`expression_context`).
   Anything that streams by resetting loses `VariablesBegin:` values. The demo
   doesn't use variables.
4. **No display layer.** ENVISION `putplot2`/`putimage` are no-op stubs in
   `example_registry()`. *Workaround:* a stdlib chart page served on 127.0.0.1.
5. **No plugin discovery.** There are no entry points or toolbox registration
   hook, so add-on toolboxes must register in code before `restore`.
6. **Fan-out is patched onto `Port.publish` at restore time**
   (`WorkspaceExecutor.restore`). It works, but `Workspace.connect` alone still
   rejects a second connection on an output.
7. Option values pass through `ast.literal_eval`. That is safe, but strings and
   numbers aren't typed, so every glyph has to validate its own parameters
   (the demo does).
