# Compiler pipeline

Folio receives consistent project inputs containing file identities, source text, dialect, visible declarations, target, and settings. The frontend does not read the filesystem or manifest. Semantic queries return structured facts and diagnostics. The backend consumes analyzed and validated low-level representations.

## Syntax and semantic analysis

The Papyrus frontend combines a handwritten scanner, recursive descent parsing, and Pratt expression parsing. Its Rowan CST preserves tokens, whitespace, comments, and error ranges. AST access allows required nodes to be absent while a document is being edited. Continuations may have trailing comments; casts parse a type suffix at the documented precedence. Header, documentation placement, reserved-name, modifier, and declaration-shape checks retain the source locations needed by diagnostics.

Folio limits the combined nesting of control statements and expression operators to 128 levels.
The [parser](../../modules/languages/papyrus/src/parser/expressions.rs) tracks both recursive operands and
the tree height of left-associated and postfix chains. Parallel arguments, same-level branches and consecutive
statements share no cumulative cost. Excess input is retained in an error node up to the next enclosing delimiter,
logical line or declaration boundary. This resource limit protects recursive visitors and is local to Folio.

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

The [target profile](../../modules/foundation/profiles/src/lib.rs) selects an ABI and its table limits.
The [capability rules](../../modules/foundation/profiles/src/capabilities.rs) select a representation for
each target-sensitive feature. A successful decision carries the feature, implementation and source span.
Binary and compound operators retain the exact token for target rejections. A rejection stops generation
for this script. SDK declarations cannot add instructions or change these choices.

| Skyrim SE operation | Representation | Basis |
| --- | --- | --- |
| Mutable Auto property, parent call | Auto backing field, direct parent dispatch | [Property and dispatch contracts](../papyrus/runtime.md) |
| Array creation, length and search | Direct operations with a literal creation bound | [Array rules](../papyrus.md) and [VM capacities](../papyrus/runtime.md#runtime-capacities) |
| Integer remainder | Direct integer opcode | [Operator rules](../papyrus.md) |
| State methods and AutoReadOnly | Generated state callbacks and constant getter | [Runtime and saved storage](../papyrus/runtime.md) |
| Implicit conversion and unary plus | Explicit cast and identity | [Language rules and Folio policy](../papyrus.md) |
| Short-circuit Boolean and compound assignment | Conditional edges and a single read, computation and write | [Evaluation order](#evaluation-order) |
| Float remainder, including `%=` | Rejected at the operator | [Unspecified Float remainder](../papyrus.md) and no corresponding Skyrim opcode |

The [backend](../../modules/backends/pex/src/lib.rs) maps the ABI to a layout in the independent
[codec](../../modules/formats/pex/src/lib.rs). The build plan and header use that layout's write version.
Reading a version does not select it for generation.
The source bound on array creation is independent of the size of an array returned by a runtime API.
The [language reference](../papyrus.md) and [dialect reference](../papyrus/dialects.md) describe the source rules.

The [shared project check](../../modules/project/build/src/check.rs) runs the same cancellable
[lowering](../../modules/compiler/lowering/src/lib.rs) for CLI checks, builds and editor diagnostics.
Each valid script goes through [MIR validation](../../modules/compiler/mir/src/validation.rs) after argument
filling, backing field creation and temporary allocation. [Skyrim VM capacities](../papyrus/runtime.md#runtime-capacities)
apply to the resulting tables, including accessor frames and the two [generated state methods](../../modules/compiler/mir/src/skyrim.rs).
The [roadmap](../planning/roadmap.md#papyrus-conformance) tracks open questions about inherited limits.

[Typed MIR](../../modules/compiler/mir/src/lib.rs) keeps a slot identity for each operand and write destination.
Parameters, locals, fields, inherited fields, `Self` and the state slot remain distinct until PEX encoding.
Inherited slots retain their declaring owner. A child never emits its parent's storage.
A frame name that would hide a field is renamed during allocation, preserving the field name used in saved objects.
Validation checks slot bounds, visibility, types, calls, property access, generated methods and native declarations.
It checks each block's instructions, branch conditions, return values and successor IDs, including blocks outside the entry path.

Mutable Auto properties use generated backing variables. Initialized AutoReadOnly properties use literal-returning MIR getters and have no backing variable in the emitted object. `Hidden` metadata applies to script/property entries; `Conditional` applies to script/variable entries and reaches mutable Auto backing storage. Configured `UserFlag` definitions retain a resolved bit and declaration scopes, so Property and Variable metadata is routed separately. A read-only property can retain Property-applicable metadata; storage-only flags are rejected because it has no variable. Conditional AutoReadOnly is conservatively rejected while its reference evidence remains unresolved.

The [function lowerer](../../modules/compiler/lowering/src/function.rs) assigns storage and builds a
[control-flow graph](../../modules/compiler/lowering/src/function/flow.rs). Each non-native function starts at block zero.
Every block has a return, an unconditional edge or two conditional edges. A join exists only when some path can reach it.
After unconditional termination, [statement lowering](../../modules/compiler/lowering/src/function/statement.rs)
still checks the remaining source for target errors in a detached graph. Those instructions, locals and decisions
never enter the live function. Cancellation abandons the script without publishing partial MIR.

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

The [PEX backend](../../modules/backends/pex/src/lib.rs) rechecks the MIR supplied by its caller and maps typed slots to identifiers. It consumes bound calls and generated methods directly. The [instruction encoder](../../modules/backends/pex/src/instructions.rs) omits jumps to the next block. A conditional edge may require one or two instructions. It patches relative offsets using the actual instruction positions after every block start is known. Debug line entries follow emitted instructions and retain the original source spans. The independent [PEX codec](../../modules/formats/pex/src/lib.rs) rejects unsupported game IDs, versions, and opcodes. It checks accessor type names by their case-insensitive spelling across string table entries. `inspect --pex` can read structurally valid external files even when their counts exceed a packed VM field.

Current optimization is limited to generation cleanup justified by semantic checks. Before emitting a call, lowering checks which remaining arguments can invoke code or read an accessor. It captures a field operand before such an argument and passes stable frame values directly. A trailing void `RETURN` is added only when MIR control flow can still reach the end of the function. These decisions do not depend on debug line mappings and do not change argument or compound assignment evaluation counts. `build.profile` does not currently select an optimization level.

[Builds and artifacts](build-artifacts.md) defines PEX byte caching and output publication.
