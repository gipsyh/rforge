# AGENTS.md

Guidance for agents working on the `deps/rforge` crate.

## Purpose

`rforge` synthesizes SystemVerilog parsed by `rslang` into BTOR.

The intended pipeline is:

1. `rslang` runs `slang --ast-json` and lowers JSON into a typed Rust AST.
2. `rforge::lower` lowers that AST into the `rforge::ir` RTL-like IR.
3. `rforge::emit` emits `btor::Btor` from the IR.

Do not bypass the IR layer for new synthesis behavior. Add missing semantics to
the AST-to-IR lowering or the IR-to-BTOR emitter as appropriate.

## Local Layout

- `src/ir.rs`: rforge's internal IR. Keep this small, explicit, and RTL-like.
- `src/lower.rs`: `rslang` AST to `rforge::ir` lowering.
- `src/emit.rs`: `rforge::ir` to `btor::Btor` emission.
- `src/error.rs`: crate error type.
- `examples/sv2btor.rs`: tiny CLI for manual synthesis checks.
- `tests/counter.rs`: regression for `examples/counter/counter.sv`.

`rforge` depends on the sibling checkout `../../../rslang`. If slang AST support
is missing, it is acceptable to edit `../../../rslang`, but keep those edits
focused on exposing structured AST nodes. Avoid putting rforge-specific
synthesis policy into rslang.

## Current Supported Subset

The initial supported target is the counter example:

- packed scalar/vector signals
- input ports, nets, and register variables
- `always` blocks with event controls
- nested `if` statements
- procedural assignments to registers
- constants, conversions, concatenation, replication
- common unary and binary bit-vector operations
- `assert property (@(...) disable iff (...) expr)`

When adding features, extend this list in the same change if it becomes stale.

## Design Rules

- Keep SystemVerilog semantic decisions in `lower.rs`.
- Keep BTOR/`logicrs::fol::Term` construction in `emit.rs`.
- Keep `ir.rs` independent of `rslang`, `btor`, and `logicrs`.
- Prefer adding explicit IR nodes over encoding behavior with strings.
- Preserve widths carefully. Most bugs in this crate will be width bugs.
- Return `Error::Unsupported` for unsupported syntax instead of silently
  approximating it.
- Do not add large dependencies for the example CLI; it is intentionally
  standard-library-only.

## Validation

Run from the rIC3 repository root:

```bash
cargo test --manifest-path deps/rforge/Cargo.toml
```

Manual counter synthesis:

```bash
cargo run --manifest-path deps/rforge/Cargo.toml --example sv2btor -- \
  counter examples/counter/counter.sv /tmp/counter.rforge.btor
```

If `../../../rslang` is changed, also run:

```bash
cargo check --manifest-path ../rslang/Cargo.toml
```

## Generated Files

`target/` and `Cargo.lock` are ignored inside this crate. Do not commit build
outputs. Only update ignored/generated files if the user explicitly asks.
