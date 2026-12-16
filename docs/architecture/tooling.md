# Tools and editor services

CLI and LSP use the same project resolution and analysis view. Tooling does not duplicate Papyrus name resolution or type rules. Libraries return structured results; process entry points handle logging, output formats, and protocol messages.

The [shared project check](../../modules/project/build/src/check.rs) combines
semantic diagnostics and target feasibility. The CLI and language server use
the same limits and source locations. Only a build retains the resulting MIR
for PEX generation. Formatting and declaration extraction use the source
dialect independently of target generation.

Completion, declaration navigation, references and rename share the compiler's namespace-aware symbol keys. Signature help and parameter hints consume bound argument positions and labels from HIR. A recovered argument with no bound position does not consume another argument's parameter. An unavailable PEX default is displayed as `= ?`.

## CLI and machine output

The CLI keeps command arguments and error classification in `main.rs`. Internal modules separate command coordination (`commands.rs`), text and JSON reports (`reporting.rs`), and project creation (`scaffold.rs`). They use the same shared project services and process logging boundary.

`folio` accepts global `--manifest-path`, `--log-filter`, and `--log-format` options. Commands include `init`, `new`, `metadata`, `tree`, `check`, `build`, `fmt`, `lint`, `inspect`, `lsp`, and `declarations`. Consult `folio --help` and each subcommand's help for its arguments.

`metadata` defaults to JSON. `tree`, `check`, `build`, `lint`, and `inspect` default to text and can select JSON. Project metadata, dependency trees, and build results have versioned schemas. Stdout carries the requested data and stderr carries logs. For `folio lsp`, stdout carries LSP messages only.

Exit status is 0 on success, 2 for project or source errors, and 1 for I/O or process errors.

## Formatting

`folio fmt` and `folio fmt --check` check root project Papyrus sources, list differing files, and return status 2 when formatting differs. Only `folio fmt --write` writes changes.

The formatter uses lossless CST and does not require complete dependency APIs or a successful semantic build. Its current style uses four-space indentation, basic token spacing, and a final newline. It preserves existing blank lines, each line's existing newline style, comments, string contents, and keyword and identifier spelling.

Each candidate is parsed again and checked against the original non-whitespace tokens. Invalid syntax, changed tokens, or an inability to establish safety prevents modification of that file. Writes recheck the input content. LSP document formatting uses the same formatter and rejects stale results if the buffer version or project generation changes.

## Lint

`folio lint` and LSP share rules over typed HIR. The current rule, `papyrus.prefer-truthy-none-check`, defaults to warning. In `If`, `ElseIf`, and `While` conditions, it suggests replacing `value != None` with `value` when `value` resolves to a script reference. The reversed comparison is also recognized. Arrays, unresolved types, and other types do not trigger the suggestion.

The rule reports diagnostics without modifying source. Configure its severity as `off`, `info`, `warning`, or `error` under `[lint.rules]`. Warnings do not fail the command; errors return status 2. Disabling lint does not disable compilation diagnostics in `check` or `build`.

## Language server capabilities

`folio lsp` serves project diagnostics, rich hover, completion and resolution, definition and declaration navigation, references, implementations, document highlights, signature help, document and workspace symbols, CodeLens and resolution, parameter-name inlay hints, verified rename, semantic tokens, and whole-document formatting over stdio.

The [stdio loop](../../modules/apps/lsp/src/lib.rs) continues processing edits, cancellation and shutdown during loading. It sleeps on the bounded input channel when no project worker has pending work. The [workspace](../../modules/apps/lsp/src/server/workspace.rs) gives each active manifest its own worker, generation, analysis host and diagnostics. Two query workers share a queue of up to 64 waiting requests. Completion, hover, signatures and immediate navigation take priority. After four interactive requests, a waiting background query runs. Identical waiting semantic-token, CodeLens and inlay requests coalesce within a project generation. Different hint ranges remain distinct. Formatting runs synchronously.

Clients that opt into `initializationOptions.folio.multiProject` send workspace folders and optional folder-specific manifest paths. [Discovery](../../modules/apps/lsp/src/server/workspace/discovery.rs) checks the nearest ancestor `folio.toml` up to the workspace folder, then checks `paths.source` and the configured extensions. Loose files use the filesystem root as the boundary. An invalid manifest reports its own error. Open buffers can also supply selected PSC declarations to other active projects. `folio/ownership` associates a URI with a project or null. `folio/manifestsChanged` triggers rediscovery and `folio/projectRemoved` retires a deleted project. Clients without multi-project negotiation use the explicitly selected or discovered startup project.

Hover starts with the owning script, state where applicable, and selected provider's package, kind, and source. Source context and the declaration share one header group with normal paragraph spacing, avoiding a horizontal rule directly above the code block. A Papyrus code block preserves the complete declaration, default literals, and flags; long parameter lists wrap at token boundaries. Documentation, known limitations, and navigation actions occupy separate Markdown sections. Clients without Markdown receive plain text. User-authored documentation is escaped before being combined with trusted navigation actions.

Language hover uses the file's Papyrus dialect and lossless token/CST context, independently of successful name resolution. The current Skyrim catalog covers keywords, standard `Hidden`/`Conditional` flags in declaration positions, primitive and primitive-array types, literals, operators, and delimiters. Ordinary identifiers retain semantic declaration hover. `Self` and `Parent` combine their explanations with analyzed types and navigation; array `Length` keeps the checker's intrinsic signature. Token ranges exclude neighboring whitespace and comments. Numeric previews include a directly enclosing unary minus, distinguish subtraction from negation, and decode signed decimal integers and full-width 32-bit hexadecimal bit patterns. Hex previews show the signed value, so `0xFFFFFFFF` displays -1; directly minus-prefixed literals retain signed-magnitude limits. Integer and string previews share Papyrus literal decoding with validation and lowering; HIR re-exports that API. String previews display escaped control characters and describe source values rather than runtime string-cache casing. Invalid or out-of-range values are identified without inventing a value. New hover specifies an integer literal size. Hover does not evaluate arbitrary expressions or establish target acceptance.

Completion receives the bound HIR receiver used by member resolution. `Self` can name fields that another instance of the same type cannot access. Private fields on another object cannot hide its public properties. `Parent` offers callable members, and a script qualifier offers globals. An explicit instance in a global function still exposes its instance methods.

Completion respects lexical block visibility. Local rename distinguishes same-named sibling declarations, remaps declaration identities after edits, and verifies every original binding through reanalysis to prevent capture. Intrinsic completion, signature help, and named-call analysis use `akElement`/`aiStartIndex` for Find/RFind and `asNewState` for GotoState.

Selected dependency PSC snapshots and generated read-only API documents use the same pure language-help query with the project's implemented dialect. The server performs no online lookup. Language descriptions remain prose, examples use Papyrus code fences, and catalog reference URLs render as Markdown links or plaintext URLs. `hover.documentation` controls descriptions, examples, and reference links; `hover.details` controls values and other facts. Other games' keywords or constraints are not added to the Skyrim catalog.

This catalog is an editor aid for the implemented Skyrim dialect, rather than the complete Papyrus specification. The [language](../papyrus.md), [dialect](../papyrus/dialects.md), and [engine](../papyrus/runtime.md) references provide broader rules and source conflicts. Their Fallout and Starfield sections do not extend the current hover catalog. Known catalog/compiler discrepancies and unresolved extension policies are recorded in the [roadmap](../planning/roadmap.md#papyrus-conformance); the catalog is not a guarantee that every described expression can be emitted correctly.

The catalog contains original summaries and small original examples, without vendored wiki text or assets. Its Skyrim references were checked through the CK UESP MediaWiki API; these revision IDs identify the evidence for the descriptions and are separate from game/runtime compatibility verification:

| Creation Kit reference | Revision |
| --- | --- |
| [Keywords](https://ck.uesp.net/wiki/Keyword_Reference) | 12664 |
| [Literals](https://ck.uesp.net/wiki/Literals_Reference) | 25539 |
| [Default values](https://ck.uesp.net/wiki/Default_Value_Reference) | 9273 |
| [Operators](https://ck.uesp.net/wiki/Operator_Reference) | 25698 |
| [Flags](https://ck.uesp.net/wiki/Flag_Reference) | 10064 |
| [Properties](https://ck.uesp.net/wiki/Property_Reference) | 25738 |
| [States](https://ck.uesp.net/wiki/State_Reference) | 26035 |
| [Arrays](https://ck.uesp.net/wiki/Array_Reference) | 24877 |
| [Functions](https://ck.uesp.net/wiki/Function_Reference) | 25052 |
| [Events](https://ck.uesp.net/wiki/Events_Reference) | 25007 |
| [Script structure](https://ck.uesp.net/wiki/Script_File_Structure) | 25811 |
| [Statements](https://ck.uesp.net/wiki/Statement_Reference) | 26036 |
| [Casts](https://ck.uesp.net/wiki/Cast_Reference) | 24921 |

Completion shares the checker's scope, inheritance, instance/global, and import lookup rules. Initial candidates carry inexpensive type details and replacement edits; resolution renders the selected candidate's full signature and documentation without enumerating candidates again. A bounded per-project cache retains eight candidate lists and rejects expired items. External declaration lookups use the analysis index, and HIR readers share immutable results. Built-in state and array operations use the checker's authoritative signature facts. Signature help uses resolved calls and declaration parameter order, including defaults and available documentation. Parameter hints use the bound argument order and omit explicit named arguments and arguments already spelling the parameter name.

Completion selects matching prefixes from the checker's ordered name maps before allocating candidates. ASCII semantic candidates and keywords are merged in order without sorting the complete result again; empty-prefix completion still returns the complete candidate set. Expensive completion work cooperatively observes cancellation, including response construction.

Each project publishes an immutable [IDE snapshot](../../modules/tooling/ide/src/snapshot.rs). Concurrent callers share one successful build of each declaration, occurrence, reference and hierarchy index. Cancellation leaves an unfinished index available for retry. Unchanged parses retain their line indices and outlines. Unchanged bindings can retain file occurrences when the declaration targets and selected APIs also match. Reference and hierarchy lookups use the current snapshot. Implementation queries restrict member inspection to eligible descendants. CodeLens and hover send project-scoped navigation commands that request locations on click. A changed project generation invalidates the command.

[Document and workspace symbols](../../modules/apps/lsp/src/server/symbols.rs) use syntax outlines independently of semantic readiness. A document query uses its live buffer immediately. The first VS Code workspace search supplies `folio/workspaceManifests`. Unopened projects contribute root sources without loading their SDKs. Subsequent searches reuse folded names and protocol ranges. `folio/symbolFilesChanged` invalidates the affected catalogs. New root buffers participate before the first save.

References use bound symbols, type references, imports, and named-argument labels. Counts cover analyzable root project code, including unsaved root buffers; runtime calls and dependency bodies are outside that count. Implementation navigation includes known derived scripts and compatible callable overrides from selected sources and declaration dependencies. CodeLens above scripts and members exposes source context, parent navigation, references, derived scripts, and overrides.

Rename supports local variables, parameters, and verifiable root members. It requires complete analysis without errors, rejects scripts, state members, accessors, intrinsics, native functions, events, and inherited/overridden APIs, checks identifier and visibility conflicts, and reanalyzes all proposed edits before returning a versioned workspace edit. Every original binding must preserve its selected declaration. It cannot prove that runtime strings or consumers outside the project refer to a renamed member.

Open unsaved `.psc` buffers override disk text; closing a document restores disk state. Edits to selected direct PSC dependencies regenerate their declaration API from the open buffers, so hover, signatures, and source locations agree with the edited declaration without analyzing dependency bodies. Only new unsaved scripts within the root project's source directory enter the project graph. Stale results are not published as current diagnostics. Positions default to UTF-16 and can negotiate UTF-8 when the client supports it.

Root sources and direct PSC dependencies support navigation to real source locations. Dependency navigation parses the PSC snapshot loaded for the operation without adding dependency bodies to semantic analysis. Declaration, repository, and PEX inputs show verifiable aliases or carrier provenance. The VS Code client negotiates read-only `folio-declaration:/<project>/<script>.psc` documents, including precise generated member locations and explicit unknown PEX facts; historical generation paths never become file navigation targets.

The Folio client negotiates the custom `folio/declarationContent` request and `folio/projectChanged` notification through initialization options. The request returns the selected API's text and language ID or null when it is no longer available. Clients without that support receive source navigation only. Folio command links are negotiated separately; ordinary LSP clients receive file links where possible. Editor preferences arrive through initialization options and `workspace/didChangeConfiguration` without changing semantic settings or restarting the server. CodeLens and inlay refresh requests respect client capabilities.

Clients can negotiate `initializationOptions.folio.status`. `folio/status` reports the project, manifest, generation, state, phase, message and optional phase counts. While loading, automatic semantic-token, CodeLens and inlay queries return empty results and item resolution reports content modified. Each project retains up to 64 interactive requests for the pending generation. Cancellation and edits discard obsolete work. Publishing the semantic view unlocks interactive queries and refreshes supported automatic features before target checks and lint finish. The VS Code status item follows the active file's owner.

## Session inputs and invalidation

A [project worker](../../modules/apps/lsp/src/server/loading.rs) retains its disk revision, provider graph and analysis host. Opening an unchanged source reuses ready semantics and updates the diagnostic version. The first load starts immediately. Edits invalidate obsolete requests and coalesce in a 40 ms window. One load runs and one update waits per project. A disk revision counter keeps a pending input refresh independent of changes to the editor buffers. An edit can supersede analysis while an SDK decode continues. Generation changes and cancellation are serialized with final query publication.

The [open document registry](../../modules/apps/lsp/src/server/documents.rs) binds each client URI to its resolved path until close. Edits and closes use that identity even if a parent directory disappears or a link changes destination. Different percent encodings of the same path identify the same document. A second alias cannot replace an already open buffer. Diagnostics, navigation and workspace edits prefer the original client URI, and a different disk file cannot claim it while the buffer is open.

Closing a document checks the affected disk file. Save and watch events coalesce, and an open root buffer keeps precedence until close. A [targeted refresh](../../modules/project/resolve/src/io/project/refresh.rs) checks existing root files, the manifest, directory membership and resolution. Structural changes, overlapping dependencies and uncertain paths require full selection. While the selection is unchanged, [source projection](../../modules/project/build/src/lib.rs) updates only changed root texts. A load failure clears current results while keeping input monitoring active.

The editor shares immutable [dependency declarations](../../modules/project/resolve/src/io/dependencies/cache.rs) across project workers. Disk-backed outlines, declaration carriers and PSC declarations can also be read from the disposable [editor cache](../../modules/project/resolve/src/io/editor_cache.rs) under `FOLIO_HOME/cache/lsp` (default `~/.folio/cache/lsp`). Keys cover the format revision, Folio version, relevant interpretation settings and input contents. Unreadable or invalid entries are recomputed. The cache has no automatic eviction. Unsaved changes, PEX projections and semantic analysis stay in memory. CLI builds use their own artifact cache.

The compiler can reuse successfully analyzed source bodies across edits when their bindings remain valid. Lint and target checks reuse completed HIR inputs only under matching rules and compilation policy. Changes affecting selected APIs, inheritance or script membership can require wider analysis. Diagnostics retain source versions and unchanged publications are suppressed.

## File monitoring

Repository watches cover both candidate carriers for references without a suffix. Missing paths are watched through their nearest existing parent directory so later creation can be detected.

Clients supporting dynamic relative-path watches receive registrations for resolved manifests, source directories, and dependency carriers, including dependencies outside the workspace folder. Other clients must forward those changes themselves. The workspace combines identical watches across projects and updates registrations when the set changes.

## Protocol positions and diagnostics

Document outlines, semantic tokens, and diagnostics share a text-derived line index for protocol positions, preserving UTF-8, UTF-16, and CRLF boundaries.

Debug logs split project preparation into input loading, projection, semantic analysis, and diagnostic/lint collection. Editor query `elapsed_us` starts when the protocol handler receives the request and includes deferred loading and queue waits; separate fields report those waits, context preparation, query work, publication-lock waiting, and response handling. Completion also reports candidate creation and response construction separately. Protocol trace events report response bytes, serialization, output-lock waiting, and writing. Project spans and timings do not contain source bodies or complete metadata objects.

The `modules/apps/lsp/tests/performance.py` tool can use a release binary to report loading, open, close, and edit timings. `--project <directory> --focus <relative.psc>` exercises an existing project through unsaved buffers, including empty/prefixed completion, selected-item resolution, hover, and save refresh. Reports and logs stay under Folio's `.folio/lsp-perf`; project files are not edited. The probe waits for negotiated project readiness rather than treating a transport response as a loading barrier. It does not negotiate the VS Code command links or reproduce concurrent automatic editor requests, so its hover timings do not cover that complete client path. `--compare` checks stable response digests against another report. This opt-in external probe is separate from pure logic unit tests and does not establish real editor or game compatibility.

## VS Code client

The [VS Code extension](../../editors/vscode/src/extension.ts) registers `.psc` with a Papyrus icon and TextMate highlighting. Without a candidate manifest it skips executable lookup and LSP startup. The first candidate starts one `folio lsp` process for the window. Unowned files retain syntax coloring. Owned files acquire semantic tokens as each project becomes ready. The Papyrus grammar also colors hover examples using the active theme.

Navigation commands validate document schemes and source positions before opening or peeking locations. Trusted Markdown enables only the Folio navigation command allowlist. Read-only declaration buffers refresh on project changes and reconnects. The status item distinguishes transport connection from project readiness and shows loading phases/counts; clicking it opens output. Source context, CodeLens categories, hover documentation/details, and parameter hints have live settings.

The icon is packaged in the VSIX. VS Code uses it when the active file icon theme allows language icons and has no specific icon for `.psc` or Papyrus.

Executable lookup checks the extension setting, then `PATH`, then the repository's `target/debug` build in extension development mode only. The initiating folder supplies the executable, log filter and editor preferences for the window. Manifest overrides are per folder. Packaging, installation, publishing, debugging, and settings are documented in the [extension README](../../editors/vscode/README.md). The VSIX contains no Folio executable.

## Repository maintenance

[Rusteward](https://github.com/RhNu/Rusteward) provides Rust formatting, Clippy, source-layout policies, and effective code-line checks across the Cargo workspace. These contributor commands are separate from Folio's Papyrus `fmt` and `lint` operations. The workspace follows the stable Rust channel with rustfmt and Clippy through [`rust-toolchain.toml`](../../rust-toolchain.toml). Cargo manifests use edition 2024 and declare no minimum Rust version.

Install Rusteward once with `cargo install --git https://github.com/RhNu/Rusteward.git --locked rusteward`. Run these commands from the workspace or any member directory:

```powershell
cargo dev format --locked
cargo dev format --check --diff --locked
cargo dev lint --locked
cargo dev check --locked
cargo dev config show --locked
```

`format` applies rustfmt followed by declaration spacing. `format --check --diff` shows the final differences without modifying source. `lint` runs source policies and the managed Clippy profile; `check` verifies formatting and collects lint findings. Add `--manifest-path <Cargo.toml>` to select another workspace, or `--json` for structured diagnostics. `--locked` preserves Cargo.lock during workspace discovery and Clippy.

`rusteward.toml` specifies only the inherited line policy: warn above 650 effective code lines and error above 1,200, with nonfatal line warnings. Formatting and lint use Rusteward defaults, including the managed `all`/`pedantic` Clippy profile, declaration spacing, `mod-rs`, and external unit-test modules. Keep this configuration free of project-specific formatting and lint overrides. User-level Rusteward configuration participates in normal layering; use `config show` to confirm that a local profile has not overridden these defaults.

Effective code lines contain Rust token content: blank lines, comment-only lines, BOM, and shebang are excluded; nonblank contents of multiline literals count. The same thresholds apply to production code, tests, and shared test helpers. Split files that exceed the hard limit by responsibility. Rusteward scans authored workspace Rust sources, including tests and inactive feature code, and skips symlinks, Cargo output, generated files, and its default excluded directories. See the [Rusteward reference](https://github.com/RhNu/Rusteward/blob/main/docs/features.md) for scan boundaries and the authoritative default profiles.

Rusteward returns status 0 for passing checks, 1 for formatting or lint failures, and 2 for operational errors. Clippy warnings fail the check; custom rule warnings remain nonfatal under the default policy.

The [`ci` workflow](../../.github/workflows/ci.yml) installs the repository-selected Rust toolchain and Rusteward through `RhNu/Rusteward@main`, then runs `cargo dev check --locked` on Ubuntu and Windows.

Pushing any Git tag publishes a Windows x64 build after both checks pass. The release job builds the tagged revision with `cargo build --release --locked --package folio-cli --bin folio`. It reads the `folio-cli` version from Cargo metadata and packages `folio.exe` at the root of `folio-<version>-windows-x64.zip`. The executable includes the `lsp` subcommand. The job creates a GitHub Release with generated notes if needed. For an existing release it uploads or replaces only the matching ZIP, preserving the release notes and other assets. Branch pushes, pull requests and tag deletions skip publication.

## Rust test organization

Unit tests of individual functions, module behavior, or private implementation details use a separate child module file named `tests.rs`. The parent declares `#[cfg(test)] mod tests;`; alternative entry names and inline unit test modules are not used. Crate-root units use `src/tests.rs`. Units for another module use `<module>/tests.rs`, such as `src/manifest/tests.rs` for `src/manifest.rs`.

When a unit suite grows too large, keep `tests.rs` as its entry and declare responsibility-based child modules in the corresponding `tests/` directory. For example, `src/manifest/tests.rs` can declare `mod parsing;` to load `src/manifest/tests/parsing.rs`.

Comprehensive tests that cover a crate's complete public workflow belong in its `tests/` directory beside `src/`. Each entry is a Cargo test target named for its responsibility and imports the crate's public API. Public parser and codec contracts, semantic analysis, HIR-to-MIR lowering, PEX emission, and project resolution and planning are tested this way with in-memory inputs. Private function and boundary units remain inside their owning source modules. Mixed suites are split according to what each case exercises, without dropping assertions or exposing private production APIs solely for testing.

Shared fixtures and independent test evaluators live under the test trees, normally `tests/common/support.rs`. An internal unit suite can reference a shared fixture through a test-only helper module. Helpers are not standalone Cargo test entries or production APIs. Unit and comprehensive suites can both test pure logic; their placement alone does not imply real filesystem, process, protocol, editor, or game coverage. External verification still requires the separately authorized workflow and any unresolved results remain in the roadmap.
