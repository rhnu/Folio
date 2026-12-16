# Builds and artifacts

`folio check` performs semantic and target feasibility checks on a resolved project without writing PEX. `folio build` also generates the final PEX layout, encodes it, and publishes root project artifacts to `paths.output`. Some string table, instruction count, and debug line limits can only be determined during final encoding. Target planning includes MIR validation before encoding.

## Build flow

1. Load the manifest, local dependencies, declarations, and root sources; select script providers.
2. Project the loaded text into a consistent analysis view and check names, types, and target requirements.
3. Generate and validate MIR for selected root scripts, then encode PEX.
4. Recheck input snapshots and stage complete artifacts in an internal generation.
5. Check output ownership and digests, publish files, and update the latest successful build index.

The workspace, target, and profile identify a build instance. Files, declarations, and functions may be internal units of computation, but every build has project context. Dependencies contribute API declarations without producing deployable code. Build tasks run in a deterministic order.

## Semantic fingerprints and caches

Salsa reuses queries within a process; the disk cache reuses artifacts across processes. These caches are independent.

Disk fingerprints cover compiler identity, root source text, normalized APIs of selected declarations, dependency entry order and provider selection, target rules, user flags, and settings that affect output. Parameter defaults and unknown API facts are part of the declaration API digest.

The [command fingerprint](../../modules/project/build/src/fingerprint.rs) includes the target ABI and limits, PEX game ID and write version, and structured feature selections in script-key order. Each selection carries the operation, the selected representation and byte range within its script. Internal file numbers, diagnostic text and Rust debug formatting are outside this identity.

Configured user flags contribute their names, explicit or allocated bit indexes, and declaration scopes to semantic identity. Allocation is deterministic, reserves the standard Hidden/Conditional bits, and checks names, scopes, and bit conflicts before generation. Lowering carries the complete flag table in MIR alongside the masks. MIR validation checks for conflicting definitions and uses of undefined bits before the backend writes the table.

Provenance labels, historical source locations, declaration documentation, carrier encoding, semantically irrelevant script or member ordering, and absolute host paths are excluded from the API digest. Root source text still contributes in full. Invalidation remains conservative: one changed semantic input may rebuild the entire build instance. Corrupt cache entries or mismatched digests are discarded and rebuilt.

## Physical snapshots and publication checks

Physical input snapshots separately record raw file bytes, directory membership, link targets for logical paths, and the existence of repository candidates. Before publication, Folio rechecks those snapshots, reloads inputs using the operation's fixed Folio home, and compares the semantic fingerprint.

Rewritten, added, or deleted files, retargeted links, or a newly ambiguous repository entry prevent publication of stale results. A reusable API digest does not prove that the original files are unchanged.

## Reproducible output

PEX timestamps are zero, user and machine names are empty, and source paths are relative to the owning package. Generation IDs do not enter PEX bytes. `build.debug-info` controls function and line mappings without changing runtime instructions.

Target planning rejects more than 127 local named states because the empty state occupies the remaining slot in the target's 128-state table. The PEX backend consumes validated MIR and checks it again before encoding. This local gate does not establish inherited state-count or engine-loading behavior.

Property layout reflects the analyzed storage contract. Mutable Auto properties serialize their backing variables; Variable-applicable metadata, including Conditional, is placed on that storage, while Property-applicable metadata remains on the property entry. AutoReadOnly serializes a literal getter without an ordinary backing variable. Parent-owned fields retain owner identities for validation and are not serialized as child variables.

Build reports retain diagnostics and cache decisions, including argument filling warnings when the build uses cached output.

## PEX debug mappings

The Skyrim assembler can record a function under the empty state even when its source lines belong to a named state. The [reader](../../modules/formats/pex/src/reader.rs) preserves the original records and instructions. [Mapping checks](../../modules/formats/pex/src/validation.rs) use only the recorded object, state, function name and kind. Matching instruction counts alone cannot identify the intended state.

`folio inspect --pex` reports each unresolved function and each nonempty line map whose length differs from the instruction count. Inspection succeeds with these warnings. JSON output includes a `warnings` array with the code, object, state, function, kind, line count and instruction count. The instruction count is null for an unresolved function. Invalid string indices, unknown debug tags, malformed instructions and binary bounds errors still prevent reading.

The [writer](../../modules/formats/pex/src/writer.rs) rejects both mapping issues. An empty line map on a resolved function is valid for both reading and writing. Distributed SKSE 2.2.8 `Armor`, `Race`, and `GameData` use this form for generated `GetState` and `GotoState` helpers. With debug information enabled, Folio maps each emitted instruction of a source function to its source line. The compiler-provided state methods have documentation but no source debug records.

## Output ownership and recovery

The output layout is flat. The [build plan](../../modules/project/build/src/plan.rs) uses the selected root source's filename stem and the lowercase `.pex` extension. With the default output directory, `MyQuest.psc` produces `Scripts/MyQuest.pex` even if the header reads `ScriptName myquest`. [Provider selection](project-model.md) and duplicate detection compare script names without regard to ASCII case.

The project-local `.folio` directory stores caches, staged generations, the concurrent publication guard, and the latest successful build index.

Folio does not rewrite unchanged artifacts when both inputs and published files are unchanged. Missing outputs can be restored from a valid cache. It replaces a file only when the previous successful index records Folio ownership and the current digest still matches. A foreign file with the same name, or a modified old artifact, causes publication to fail.

A successful build removes previously owned artifacts that are no longer part of the result. Ordinary I/O failures trigger an attempt to restore old files. Replacing several PEX files is not atomic across a process or machine crash. `folio inspect` uses the successful index and content digests to detect inconsistent output.

Builds write within the project's managed locations and never deploy automatically to a game directory. `folio inspect --pex <path>` uses the independent codec to read an arbitrary PEX file without project context; it does not compile source files.

Successful generation and artifact inspection do not establish compatibility with a running script instance or an existing save. Saved variables, properties, states, and execution stacks can retain earlier definitions or values. The [engine reference](../papyrus/runtime.md) describes the source-backed save and update behavior; Folio does not migrate game saves.

The absence of an AutoReadOnly backing variable is verified in emitted PEX data, not by loading a save in the engine. Conditional visibility, changed read-only values across save/reload, inherited state dispatch, Parent execution context, and nested lifecycle callbacks still require versioned CK/game verification recorded in the [roadmap](../planning/roadmap.md#papyrus-conformance).
