# Compiler pipeline

Folio receives consistent project inputs containing file identities, source text, dialect, visible declarations, target, and settings. The frontend does not read the filesystem or manifest. Semantic queries return structured facts and diagnostics. The backend consumes analyzed and validated low-level representations.

## Syntax and semantic analysis

The Papyrus frontend combines a handwritten scanner, recursive descent parsing, and Pratt expression parsing. Its Rowan CST preserves tokens, whitespace, comments, and error ranges. AST access allows required nodes to be absent while a document is being edited. Continuations may have trailing comments; casts parse a type suffix at the documented precedence. Header, documentation placement, reserved-name, modifier, and declaration-shape checks retain the source locations needed by diagnostics.

Declaration summaries are independent of function body contents. [Source and API declarations](../../modules/compiler/analysis/src/semantic/pipeline.rs) distinguish variable, property and callable namespaces. [Symbol keys](../../modules/compiler/hir/src/lib.rs) preserve the owning script, state, accessor and local declaration identity while normalizing case for comparisons. Source spelling and locations remain available for presentation.

Each [HIR body](../../modules/compiler/hir/src/body.rs) refers to a single member signature. Statements and expressions have body-local IDs. Queries, lint and lowering visit the same expression nodes, including implicit conversions. Resolved places distinguish frame storage, script fields, Auto backing storage, accessor calls and array elements. A call records its dispatch, receiver, argument labels, source order, parameter positions and applied defaults. An unresolved argument retains its position without shifting the bindings of later arguments.

Local body analysis uses one semantic `Scope` with lexical binding frames. Names leave visibility when their block ends; independent sibling blocks can declare equally named locals. Each local symbol includes its declaration identity, so distinct bindings receive distinct MIR storage even when their source spelling matches. Storage allocation remains function-wide, and an uninitialized loop-local declaration does not insert a reset on every iteration. The implementation is divided between parameter and statement checking in `semantic/scope.rs`, and child modules for expression analysis, name and member resolution, and call checking. These phases share HIR facts, diagnostics, and cancellation state; module boundaries do not introduce separate analysis passes.

Salsa manages analysis inputs and queries. The host validates and applies file additions, replacements, and removals in batches, keeping text, revision, CST, and semantic facts consistent within a query view. Unchanged source text and dialect can reuse parsing and declaration summaries with source locations. Unchanged host inputs reuse the same immutable view and completed semantic facts.

External declarations, user flags, and argument filling policy invalidate the view only when their contents change. Existing views retain their original results. Inputs that affect semantics, including targets, visible APIs, and language policy, contribute to query identity. Salsa's internal keys do not cross CLI, LSP, or disk cache boundaries.

Completed HIR scripts are shared through immutable `Arc` values. Semantic initialization allows one computation per view; cancelled owners release it for retry, and waiting readers can cancel independently. External declarations own a case-normalized script index, shared signatures, and cached literal/default checks. External type and inheritance validation is reusable while selected source names and parents remain unchanged. Root conflicts and source-dependent checks remain part of each semantic view. [Cross-revision reuse](../../modules/compiler/analysis/src/semantic/reuse.rs) retains one preceding completed analysis. Unedited, valid files reuse their declarations. A body-only edit with unchanged public facts and locations preserves other scripts' HIR. Changed signatures, flags or definition spans invalidate affected users, including inherited and imported names. Changes to selected root identities, inheritance or analysis policy invalidate body reuse across the view. Failed files are checked again. Cancelled computations cannot seed a later view.

External APIs use the shared declaration model; root sources retain their function bodies separately. Required parameters, known literals and unavailable defaults remain distinct through HIR and signature help. A PEX-derived callable of unknown kind remains unclassified. Overriding it requires a declaration that identifies the kind.

Contextual conversions are recorded in HIR for assignments, returns, arguments, and applicable operators. Explicit object casts require a shared ancestry chain. `Parent` has a restricted receiver identity rather than an ordinary object-value binding; legal inherited calls retain `CALLPARENT`. Integer values share a decoder across initializers, defaults, expressions, array lengths, and language help, including full-width 32-bit hexadecimal bit patterns and the decimal signed minimum. Unsigned hex spelling is interpreted as signed two's-complement bits (`0x80000000` is -2147483648, `0xFFFFFFFF` is -1), including before Int-to-Float widening. Decimal literals remain range checked. Explicitly minus-prefixed literals retain signed-magnitude limits; invalid direct signed literals cannot fall back to runtime negation of a separately decoded operand.

An assignment must resolve to actual storage. Full property accessors retain
their own signatures and native flags. A compound update requires both read
and write access. Calls select a callable independently of a same-named
external property. A call result cannot be invoked as another function.
Skyrim state entry and exit handlers are parameterless instance events in
both the empty state and named states.

## Diagnostics and generation gates

Analysis preserves usable local HIR and diagnostics after errors so hover, definition queries, and lint can still work. Diagnostics contain stable codes, severity, file locations, and related locations where needed. Terminal and LSP adapters handle presentation.

Analysis checks declaration default values independently of call sites, property access permissions and forms, inherited property conflicts, and named-state callable contracts. Defaults belong to individual parameter positions and may precede required parameters. Named calls can omit those defaulted positions; omitted required positions still follow the configured argument-filling policy. Shared pure declaration validators also check API header facts without compiling dependency function bodies. Generation strictly checks unresolved symbols, error types, and target constraints. The ability to provide editor facts for part of a file does not make that file valid for a build.

## Target lowering and MIR

The current generation target is the Skyrim SE Papyrus ABI. After type and context checks, each feature use is implemented directly, lowered equivalently, or rejected. Visible APIs, runtime requirements, target instruction capabilities, and build settings remain separate concerns.

The [target profile](../../modules/foundation/profiles/src/lib.rs) owns the generation limits for Skyrim SE PEX 3.2.
The source bound on array creation is independent of the size of an array returned by a runtime API.
The [language reference](../papyrus.md) and [dialect reference](../papyrus/dialects.md) describe the source rules.

Both `check` and `build` apply the [Skyrim VM capacities](../papyrus/runtime.md#runtime-capacities) in
[MIR validation](../../modules/compiler/mir/src/validation.rs) after [lowering](../../modules/compiler/lowering/src/lib.rs)
has filled call arguments and allocated backing fields and temporaries. Counts include accessor frames and
reserve space for the empty-state methods generated by the [PEX backend](../../modules/backends/pex/src/lib.rs).
Each script contributes its own tables. The [roadmap](../planning/roadmap.md#papyrus-conformance) tracks
open questions about inherited limits.

Lowering converts typed HIR into MIR with source locations. MIR explicitly represents storage, calls, conversions, and labeled control flow. Validation checks storage references, write destinations, labels, termination of reachable paths, native function bodies, and property accessors. Inherited fields enter validation as `ExternalSlot` facts with their declaring owner, name, and type. Uniqueness is checked within each owner, so equally named parent and child private fields remain distinct. The child does not emit the parent's storage. Analysis selects visible members before lowering; unknown storage names cannot pass validation.

Mutable Auto properties use generated backing variables. Initialized AutoReadOnly properties use literal-returning MIR getters and have no backing variable in the emitted object. `Hidden` metadata applies to script/property entries; `Conditional` applies to script/variable entries and reaches mutable Auto backing storage. Configured `UserFlag` definitions retain a resolved bit and declaration scopes, so Property and Variable metadata is routed separately. A read-only property can retain Property-applicable metadata; storage-only flags are rejected because it has no variable. Conditional AutoReadOnly is conservatively rejected while its reference evidence remains unresolved.

`function.rs` owns the shared `FunctionLowerer` state, lifecycle, and temporary and label allocation. Its child modules handle statements and assignment places, expressions and conversions, and calls with capture optimization. Each phase writes to the same instruction sequence and retains the original source mappings.

The PEX backend does not resolve names or infer types again. Target rejections retain the original location and a specific reason. The compiler does not discard operations or invent values to make unsupported behavior compile.

## Evaluation order

Lowering preserves these language guarantees:

- `&&` and `||` use conditional jumps, so an unselected branch is not evaluated.
- Named arguments are evaluated in source order, then passed in their bound parameter positions.
- Compound assignment evaluates its receiver, array, and index once, preserving the required old value before evaluating the right side.
- A binary expression captures its left result before evaluating a right side that could overwrite the underlying storage.
- Implicit Boolean and string conversions become explicit MIR operations attributed to the original expression. A field read through `Self` receives the same contextual conversion as an unqualified read. A difference in type name casing alone requires no cast.

These are evaluation guarantees of the current lowering design, not a guarantee of concurrency atomicity. External property access or another operation that releases an engine instance lock can allow interleaved execution, even when each receiver is evaluated once. See [Engine semantics](../papyrus/runtime.md) for scheduling and reentrancy boundaries.

State methods and array operations are generated as target operations. `GetState` reads the state slot; `GotoState(asNewState)` emits OnEndState, state assignment, OnBeginState, and an explicit void return in that order. Named Find/RFind arguments come from the shared intrinsic signatures. Ordinary native APIs still require visible declarations. The [Papyrus language reference](../papyrus.md) distinguishes reference rules, reference-compiler defects, Folio behavior, and unresolved conformance questions. In particular, reproducing a historical compiler defect is not itself a requirement for equivalent lowering.

## PEX generation and optimization

`folio-backend-pex` maps validated MIR to the PEX model, including instructions, temporary storage, jumps, states, property layout, and debug line mappings. The independent [PEX codec](../../modules/formats/pex/src/lib.rs) rejects unsupported game IDs, versions, and opcodes. It checks accessor type names by their case-insensitive spelling across string table entries. `inspect --pex` can read structurally valid external files even when their counts exceed a packed VM field.

Current optimization is limited to generation cleanup justified by semantic checks. Before emitting a call, lowering checks which remaining arguments can invoke code or read an accessor. It captures a field operand before such an argument and passes stable frame values directly. A trailing void `RETURN` is added only when MIR control flow can still reach the end of the function. These decisions do not depend on debug line mappings and do not change argument or compound assignment evaluation counts. `build.profile` does not currently select an optimization level.

[Builds and artifacts](build-artifacts.md) defines PEX byte caching and output publication.
