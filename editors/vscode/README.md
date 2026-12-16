# Folio for VS Code

This extension provides Papyrus `.psc` file icons and syntax highlighting, and connects to `folio lsp` for diagnostics, rich declaration and language hover, completion, signature help, references, inheritance navigation, CodeLens, parameter hints, verified rename, document and workspace symbols, semantic highlighting, and document formatting.

TextMate highlighting uses conventional scopes. The server refines resolved functions, events, types, properties, parameters, and variables with standard VS Code semantic token types. The packaged `icons/papyrus-psc.svg` is the default Papyrus language icon; a theme's specific `.psc` or Papyrus icon takes precedence, and the theme must allow language icons for the default to appear.

## Package and install locally

The extension requires VS Code 1.150.0 or later. To build the VSIX, use Node.js 22 or later and run the following commands from this directory.

```powershell
npm ci
npm run package
code --install-extension .\folio-vscode-0.3.0.vsix
```

Packaging compiles TypeScript and generates `folio-vscode-<version>.vsix`, with the version taken from `package.json`. Use that filename if the package version differs from the example. VS Code also supports **Install from VSIX** in the Extensions view. Repackage and install a new VSIX after changes.

The VSIX contains only the client. For project features, install the matching Folio executable separately and add it to `PATH`, or configure `folio.server.path`. Standalone syntax highlighting works without the executable.

## Open a project

Open a `.psc` file directly, a project folder, or a parent folder containing several Mods. For example, opening `Skyrim` lets you edit `mods/Essence/src/papyrus` and `base/plugin/src/papyrus` together. Each uses the `folio.toml` in its own project.

TextMate coloring is available immediately. The extension looks for the nearest `folio.toml` up to the enclosing workspace folder, or up to the filesystem root for a loose file. With no candidate manifest it skips executable lookup and server startup. Creating, changing, or removing a manifest triggers rediscovery for open files.

The first candidate starts one language server for the window. Folio checks the source path and extensions in the manifest before analyzing a source. Files outside all project sources and selected PSC dependencies keep syntax highlighting alone. Each project has separate diagnostics, progress, and symbol resolution. A missing SDK or invalid manifest is a project error. Other projects remain available.

The server watches resolved manifests, source directories and dependencies, including external files, local repository entries and candidate paths that do not yet exist. It updates these watches when project inputs change. Opening another file in a loaded project reuses the session's semantic view when the inputs match.

Projects can share unchanged SDK declarations. For later sessions Folio stores reusable editor data under `~/.folio/cache/lsp`, or `FOLIO_HOME/cache/lsp` when configured. Folio checks the inputs before reuse and rebuilds missing or unreadable entries. This cache is disposable and separate from the declaration repository and build outputs.

Definition and declaration navigation in root sources and PSC directory dependencies leads to the selected real `.psc` source. Unsaved edits to existing PSC dependency declarations update their API and navigation positions without analyzing dependency bodies. Declaration files, repository entries, and PEX dependencies open a read-only API view with selected provider information. Historical generation paths are descriptive and never treated as files on the local machine. Each project has its own read-only documents, even when two Mods select different declarations for the same script.

## Editor information and navigation

Hover begins with the owning script and selected package/source, followed by a complete declaration colored by the current theme. Declaration documentation, extra facts, and navigation links have separate sections. Papyrus `{ ... }` documentation is available from local sources, direct PSC dependencies, and newly generated declaration files. Existing PEX documentation strings are also preserved. Old declaration files remain readable; regenerate them to recover documentation from the original sources.

Hover also explains Skyrim keywords, standard declaration flags, built-in types, literals, and operators. It includes brief descriptions, applicable examples, and Creation Kit reference links without network requests. Literal hover shows the source value, including signed numbers, hexadecimal integers, and decoded string escapes; it does not evaluate arbitrary expressions or predict Skyrim's runtime string casing. `Self` and `Parent` retain their analyzed types, and array `Length` retains its intrinsic signature. Language help is available in root sources, selected PSC dependencies, and read-only API documents, including incomplete code. Comments and whitespace do not trigger it. The documentation setting controls descriptions, examples, and reference links; the details setting controls literal values and other extra facts.

CodeLens above script headers shows source context, parent navigation, derived scripts, and project references. Above members it shows references and callable overrides. Clicking a CodeLens count or a hover link requests the corresponding locations for that project revision. Reference counts cover root project code and open root buffers. They exclude runtime calls and dependency bodies.

Once the server has started, the first workspace symbol search discovers manifests across the workspace so it can include unopened Mods. Subsequent searches reuse the source index. File changes invalidate the affected entries. Opening an individual file does not require a recursive workspace search.

Completion follows visible local, inherited, imported, and selected dependency declarations. Signature help includes defaults and documentation. Parameter-name hints omit named arguments and obvious labels. Use the normal VS Code definition, references, implementation, symbol search, and rename actions.

Rename handles locals, parameters, and verifiable root members after checking conflicts and reanalyzing the proposed changes. Scripts, state members, native/event APIs, inherited or overridden APIs, dependency declarations, and unresolved projects are rejected. Runtime strings and consumers outside the project still require review.

The Folio status item follows the active document's project. It shows progress, readiness, or a loading error. Hover over the item for the manifest path. Semantic highlighting, CodeLens, and parameter hints wait for their own project to load and refresh when it becomes ready. Clicking the status item opens the output panel. **Folio: Show Language Server Output** and **Folio: Restart Language Server** are also available in the Command Palette.

Repeated notifications refresh open declaration documents only for the affected projects. Reconnecting resets revision tracking and discards responses from the previous connection. At the output channel's Debug level, document and workspace symbols, completion, completion resolution, hover, and signature help report their full client wait in milliseconds. Server debug logs distinguish loading and queue waits from query work. Protocol Trace logs add serialization and output timings. These measurements exclude editor rendering time.

## Settings

| Setting | Purpose |
| --- | --- |
| `folio.server.path` | Absolute path to the Folio executable or its directory; lookup continues to `PATH` if unavailable |
| `folio.server.manifestPath` | Leave empty for automatic discovery. An absolute or folder-relative path overrides discovery for that workspace folder |
| `folio.server.logFilter` | Server logging filter; defaults to `info` |
| `folio.editor.hover.documentation` | Show declaration/language documentation, language examples, and reference links; defaults to `true` |
| `folio.editor.hover.details` | Show literal values, provider facts, limitations, and navigation links; defaults to `true` |
| `folio.editor.codeLens.enabled` | Enable Folio CodeLens; defaults to `true` |
| `folio.editor.codeLens.references` | Show project reference counts; defaults to `true` |
| `folio.editor.codeLens.implementations` | Show parent, derived-script, and override navigation; defaults to `true` |
| `folio.editor.codeLens.source` | Show script source context; defaults to `true` |
| `folio.editor.inlayHints.parameterNames` | Show parameter-name hints; defaults to `true` |

Changing `folio.server.*` settings or workspace folders restarts the server when a project is open. Each folder can have a separate manifest override. The first project that starts the shared server supplies executable, logging, and editor settings. Editor settings apply live. VS Code's own `editor.codeLens` and `editor.inlayHints.enabled` settings also control visibility. Lookup checks `folio.server.path` and then `PATH`. Only an extension development session falls back to the repository's `target/debug/folio` or `folio.exe`.

If the configured location is unavailable, the output panel records the source actually used. LSP messages use stdout and logs use stderr. Projects outside the repository can use a Folio executable on `PATH` or an explicit `folio.server.path`.

## Debug from the repository

1. Install JavaScript dependencies in `editors/vscode`, then open the repository in VS Code.
2. Select **Folio: Debug VS Code extension** in Run and Debug, then press F5. The prelaunch task builds the extension and Folio; the development host opens `fixtures/editor-project`.
3. Open `Source/Scripts/FolioArenaController.psc`. The **Folio Language Server** output panel reports connections and errors.
4. To debug the server, select **Folio: Attach to LSP process** in the repository window and choose the Folio process. This launch configuration requires CodeLLDB.

Restart the F5 session after changing extension or Rust code. **Folio: Restart Language Server** in the Command Palette restarts the server using the current binary.

## Publish

`npm run publish` compiles the client and invokes `vsce publish` to upload it to the VS Code Marketplace. The `folio-local` publisher in `package.json` is a local testing placeholder. Before publishing, select a registered publisher ID, update the version, and configure authentication according to the [VS Code publishing guide](https://code.visualstudio.com/api/working-with-extensions/publishing-extension). Publishing credentials are not stored in this repository.

The shared server behavior and protocol boundaries are described in `docs/architecture/tooling.md` in the Folio repository.
