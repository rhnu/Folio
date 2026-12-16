# Papyrus dialects and future targets

This reference records the language changes after Skyrim. It distinguishes
Fallout 4 and Starfield CK rules, compiler reconstructions and open questions.
The [Papyrus language reference](../papyrus.md) gives the shared baseline.
[Runtime semantics](runtime.md) covers execution, persistence and engine
interaction. Folio currently exposes only the `skyrim` dialect and
`skyrim-se` target.

## Evidence and compatibility model

The Fallout 4 sections use the archived Creation Kit reference.
Its [language category](https://falloutck.uesp.net/wiki/Category:Papyrus_Language_Reference)
contains 20 pages. The readable [Fallout Wiki CK archive](https://fallout.wiki/wiki/Resource:Creation_Kit)
preserves those reference pages, but is a maintained mirror, not a new Bethesda
standard. A mirror revision can contain community corrections. References to
"CK documentation" mean the archived CK description, with its limits and
contradictions preserved rather than silently repaired.

The Starfield sections use Bethesda's [CK language reference](https://starfield.creationkit.bethesda.net/Category%3APapyrus_Language_Reference)
and [migration guide](https://starfield.creationkit.bethesda.net/Differences_from_Fallout_4_to_Starfield).
The guide identifies the compiler family as 4.x. The community
[syntax inventory](https://starfieldwiki.net/wiki/Starfield_Mod:Papyrus_Syntax_Reference)
covers part of `PCompiler.dll` 4.7.0.5. It does not date the CK pages.
Use [OpenPapyrus](https://github.com/fireundubh/OpenPapyrus) as a reconstruction
and the [Papyrus Index](https://papyrus.bellcube.dev/starfield/) as supplementary
declaration evidence. A rendered `String` can conceal a special name parameter.

Evaluate source syntax, static semantics, SDK and native bindings, and the
artifact and VM format independently. The CK
[migration guide](https://fallout.wiki/wiki/Resource:Creation_Kit/Differences_from_Skyrim_to_Fallout_4)
says Skyrim and Fallout 4 PEX files are mutually incompatible even where source
needs few changes. The game rejects a mismatched game ID. Recompilation does not
prove that native APIs or event behavior agree.

## Cross-game feature matrix

`Documented` means the game's CK reference describes the feature. It makes
no claim about Folio support or identical behavior across games. See the
[Fallout 4 sections](#fallout-4-source-organization-and-names) and
[Starfield sections](#starfield-additions-and-the-evidence-boundary) for
the applicable constraints, sources and disagreements. An unknown entry
requires independent evidence for that game.

| Feature | Skyrim | Fallout 4 | Starfield | Fallout 76 |
| --- | --- | --- | --- | --- |
| Namespaced scripts and imports | No | Documented | Namespace or script import | Unknown |
| Script-owned structs | No | Documented | Reference identity | Unknown |
| `Var`, `Var[]` | No | Documented | Special casts | Unknown |
| `Is` type test | No | Documented | Primitive and object tests | Unknown |
| Property `Group` blocks | No | Documented | Parent-first merge | Unknown |
| Script-level `Native`, `Const` | No | Documented | Storage rules disputed | Unknown |
| Const variables and auto properties | No | Documented | Shallow write checks | Unknown |
| `Mandatory`/group editor flags | No | Documented | Editor presentation and warnings | Unknown |
| Array size expression | Literal sizes only | Documented | Integer expression | Unknown |
| Explicit array-to-array cast | No | Documented | Copies the array | Unknown |
| Array add/insert/remove/clear | No | Documented | Documented | Unknown |
| Struct-member array search | No | Documented | Documented | Unknown |
| Custom events | No | Documented | `Var[]` payload | Unknown |
| Remote event handler syntax | No | Documented | Least-derived owner | Unknown |
| Per-script event registration | Skyrim registration model | Documented | Remote registration returns `Bool` | Unknown |
| `DebugOnly`, `BetaOnly` call stripping | No | Documented | Release and final modes | Unknown |
| `ScriptObject` common base | No | Documented | Implicit base | Unknown |
| State callbacks with string arguments | Zero arguments | Documented API | Old and new state names | Unknown |
| Named guards and lock blocks | No | No | Blocking and nonblocking | Unknown |
| Guard/access modifiers | No | No | Per-accessor restrictions | Unknown |
| Matching-structs array operation | No | No | `GetAllMatchingStructs` | Unknown |

## Fallout 4 source organization and names

### Coverage of the CK language-reference category

All 20 category entries were read through the archive. The table records where
each is reconciled; "shared baseline" means the relevant rule remains in
[the main guide](../papyrus.md), with the Fallout 4 difference or evidence defect
identified here. This is category coverage, not proof that every CK article or
every native method constitutes a complete language standard.

| Archived language page | Coverage in this reference |
| --- | --- |
| [Array Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Array_Reference) | Arrays and compiler-provided operations |
| [Cast Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Cast_Reference) | Var, Is, explicit array conversion; struct-unboxing conflict |
| [Default Value Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Default_Value_Reference) | Shared scalar/object defaults; struct and Var default to None |
| [Events Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Events_Reference) | Native-only new ordinary events; custom and remote event signatures |
| [Expression Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Expression_Reference) | Shared precedence plus Is/new struct; stale grammar noted below |
| [Flag Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Flag_Reference) | Flags table, native/const restrictions, conflicts |
| [Function Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Function_Reference) | Shared call/default rules; special-name categories and release flags |
| [Group Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Group_Reference) | Ordering, merge, legal contents |
| [Identifier Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Identifier_Reference) | Qualified names and namespace paths |
| [Keyword Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Keyword_Reference) | Added reserved tokens below |
| [Language Reference Notation](https://fallout.wiki/wiki/Resource:Creation_Kit/Language_Reference_Notation) | Shared notation; this guide uses explicit newlines/metavariables |
| [Literals Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Literals_Reference) | Shared five literal kinds; no first-class runtime type literal |
| [Operator Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Operator_Reference) | Shared operators/short circuit plus Is and struct member access |
| [Papyrus Naming Conventions](https://fallout.wiki/wiki/Resource:Creation_Kit/Papyrus_Naming_Conventions) | Style guidance, not a compiler constraint |
| [Property Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Property_Reference) | Shared accessor shapes; auto const/native restrictions |
| [Script File Structure](https://fallout.wiki/wiki/Resource:Creation_Kit/Script_File_Structure) | Top-level forms, imports, header, docstrings |
| [State Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/State_Reference) | Shared state model; updated callbacks; prose defect below |
| [Statement Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Statement_Reference) | Shared define/assign/return/if/while; stale examples below |
| [Struct Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Struct_Reference) | Declaration, limits, initialization, reference identity |
| [Variable Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Variable_Reference) | Scope baseline, Var, reference structs, Const |

The Fallout 4 keyword page adds `BetaOnly`, `Const`, `CustomEvent`,
`CustomEventName`, `DebugOnly`, `EndGroup`, `EndStruct`, `Group`, `Is`,
`ScriptEventName`, `Struct`, `StructVarName`, and `Var` to the Skyrim inventory.
These are case-insensitive reserved tokens; editor flag names such as
`Mandatory` are configured separately. No new `For`/`Break`/`Switch` statement
family is established by the Fallout 4 CK statement page.
[Sources: keywords](https://fallout.wiki/wiki/Resource:Creation_Kit/Keyword_Reference),
[statements](https://fallout.wiki/wiki/Resource:Creation_Kit/Statement_Reference).

The category retains defects copied from earlier documentation: Expression
Reference omits `Is`/struct allocation and shows literal-size array creation,
while Cast/Struct/Array references explicitly add those features. Statement
Reference uses `int var` despite the reserved `Var` keyword, and a `60.0f`
example despite the literal page not defining suffix syntax. State Reference's
fallback list repeats "parent state" where an empty-state fallback is intended.
The operator page also reverses operand prose for ordered comparisons despite
its conventional symbols/examples. Treat these examples/prose as source defects;
do not encode their mistakes into a target grammar or semantic model.
[Sources: expressions](https://fallout.wiki/wiki/Resource:Creation_Kit/Expression_Reference),
[statements](https://fallout.wiki/wiki/Resource:Creation_Kit/Statement_Reference),
[states](https://fallout.wiki/wiki/Resource:Creation_Kit/State_Reference),
[operators](https://fallout.wiki/wiki/Resource:Creation_Kit/Operator_Reference).

Standalone `Type Reference`/`String Script` pages were not established in this
Fallout 4 archive retrieval and are not entries in its 20-page category. The
applicable type rules are distributed across Cast, Variable, Array, Struct,
Function, and Literal pages. No String-method API or String-size limit is inferred
from Skyrim or a missing page; string literal/conversion/comparison rules are
covered by the relevant language pages. The naming-conventions article explicitly
says its examples come from Skyrim, so it cannot impose a mandatory Fallout 4
property prefix or casing convention.
[Sources: category](https://falloutck.uesp.net/wiki/Category:Papyrus_Language_Reference),
[naming conventions](https://fallout.wiki/wiki/Resource:Creation_Kit/Papyrus_Naming_Conventions).

### Qualified script and struct names

The CK [Identifier Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Identifier_Reference)
defines a qualified script name as an identifier followed by zero or more
colon-separated identifiers. The final component is the script; preceding
components are namespaces. Namespace components map to folders relative to a
source root, not to runtime object nesting.

```text
identifier       ::= (letter | '_') (letter | digit | '_')*
script-name      ::= identifier (':' identifier)*
external-struct  ::= script-name ':' identifier
```

For example, `Archive:Jobs:Counter` belongs in `Archive/Jobs/Counter.psc` under
the relevant source root. Its struct `Entry` is named
`Archive:Jobs:Counter:Entry`. The same colon syntax can therefore denote a
namespace-qualified script or a struct owned by a script; resolution must use
the declaration context rather than splitting at an arbitrary fixed depth.
[Sources: identifiers](https://fallout.wiki/wiki/Resource:Creation_Kit/Identifier_Reference),
[struct types](https://fallout.wiki/wiki/Resource:Creation_Kit/Struct_Reference).

```papyrus
ScriptName Archive:Jobs:Counter

Struct Entry
  Int Amount = 0
EndStruct

Function CreateEntry()
  Archive:Jobs:Counter:Entry item = new Archive:Jobs:Counter:Entry
  item.Amount = 3
EndFunction
```

The CK [Script File Structure](https://fallout.wiki/wiki/Resource:Creation_Kit/Script_File_Structure)
adds structs, groups, and custom event declarations to the top-level list.
The header remains the first non-comment line. Definitions need not precede
their use at script scope; function locals still require declaration before use.
Namespace syntax does not permit a variable named `Archive:Amount`, or create
namespaces for arbitrary local identifiers.

### Imports

`Import` can import a script's global functions and structs, or a namespace to
shorten script names. Ambiguity still requires qualification. It is a name
resolution facility; it does not instantiate a script or grant native API access.
[Source: imports](https://fallout.wiki/wiki/Resource:Creation_Kit/Script_File_Structure#Imports).

```papyrus
Import Archive:Jobs:Counter

Function MakeEntry()
  Entry item = new Entry
EndFunction
```

### Documentation comment locations

Fallout 4 adds group and struct-member documentation locations. CK documents
documentation comments after script headers, properties, groups, struct members,
and functions. An ordinary script variable does not acquire documentation support
just because struct members have it. Preserve the group/property ordering needed
by editor metadata.
[Sources: comments](https://fallout.wiki/wiki/Resource:Creation_Kit/Script_File_Structure#Documentation_Comments),
[variables](https://fallout.wiki/wiki/Resource:Creation_Kit/Variable_Reference).

## Fallout 4 types, structs, casts, and names

### Struct declaration and allocation

Structs are script-owned reference objects with fields. They do not contain
functions/events or extend scripts/structs. The CK requires at least one member;
members cannot be arrays, `Var`, other structs, or `Const`. Members may have
literal initializers and documentation comments. Allocation is an executable
expression permitted inside functions, not a script-level initializer.
[Source: Struct Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Struct_Reference).

```text
struct-definition ::= 'Struct' identifier newline
                      member-definition+ 'EndStruct' newline
struct-creation   ::= 'New' struct-type
member-access     ::= expression '.' identifier
```

```papyrus
Struct Sample
  Float Weight = 1.0
  {Default weight used for this sample.}
  Quest Owner
EndStruct

Function DemonstrateSharing()
  Sample first = new Sample
  Sample second = first
  second.Weight = 2.0 ; first and second refer to the same Sample
EndFunction
```

These are invalid Fallout 4 member declarations, even though some are valid
script variables or locals:
[Source: struct restrictions](https://fallout.wiki/wiki/Resource:Creation_Kit/Struct_Reference#Defining_a_Struct).

```papyrus
Struct InvalidSample
  Var Payload
  Int[] Counts
  Sample Nested
  Float Limit = 1.0 Const
EndStruct
```

An uninitialized struct variable is `None`. Creating a `Sample[]` creates array
slots containing `None`; each desired struct must be allocated separately. A
struct assignment or argument passes the reference, not a memberwise copy.
Editor-filled struct properties can be constructed by CK.
[Sources: allocation](https://fallout.wiki/wiki/Resource:Creation_Kit/Struct_Reference#Struct_Creation),
[defaults](https://fallout.wiki/wiki/Resource:Creation_Kit/Default_Value_Reference).

### `Var`

`Var` stores a value and its runtime type. CK describes it as usable through
type tests and casts rather than directly exposing the stored value's members or
arithmetic. Scalars, script references, and structs may be stored in it; arrays
cannot. `Var[]` is an array whose individual elements are `Var`, not a `Var`
containing an array. Its default value is `None`.
[Sources: variables](https://fallout.wiki/wiki/Resource:Creation_Kit/Variable_Reference#Var_Variables),
[migration guide](https://fallout.wiki/wiki/Resource:Creation_Kit/Differences_from_Skyrim_to_Fallout_4#Var_Type),
[casts](https://fallout.wiki/wiki/Resource:Creation_Kit/Cast_Reference).

```papyrus
Function UsePayload()
  Var payload = 6
  if payload is Int
    Int count = payload as Int
  endif
  Var[] arguments = new Var[2]
  arguments[0] = 6
  arguments[1] = "ready"
  ; Var invalid = arguments ; invalid: arrays cannot be boxed in Var
EndFunction
```

### `Is` and explicit casts

```text
cast      ::= expression 'As' type
type-test ::= expression 'Is' type
```

`Is` tests primitive types strictly: a `Float` value is not an `Int` even if a
numeric cast succeeds. Object tests are looser and account for compatible script
types. `Is` returns a Boolean; it does not change the expression's static type or
perform the later cast for the programmer. CK recommends a single object cast
and `None` check when the converted object will be used anyway.
[Sources: Cast Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Cast_Reference),
[Is migration note](https://fallout.wiki/wiki/Resource:Creation_Kit/Differences_from_Skyrim_to_Fallout_4#Is_Operator).

The Fallout 4 cast reference adds these rules to the shared baseline:

| Destination | Fallout 4 rule |
| --- | --- |
| `Bool` | Struct is true if non-`None`; `Var` uses its contained value's conversion; array is true when length is at least one |
| `Int` | A boxed value converts as its contents would; incompatible contents produce `0` |
| `Float` | A boxed value converts as its contents would; incompatible contents produce `0.0` |
| `String` | Struct prints its member values; `Var` prints its contained value; collections may be truncated by an unspecified internal buffer |
| Script type | Boxed object can convert; incompatible contents produce `None` |
| Array type | Explicit conversion only; makes a new array and converts each element; failed elements receive the destination default |
| Struct type | CK states that nothing can be cast to a struct |
| `Var` | Implicit or explicit conversion from non-array values |

[Source: Fallout 4 Cast Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Cast_Reference).
The "nothing can be cast to a struct" statement conflicts with the general
description that structs can be boxed in `Var` and then used through casts.
Do not resolve that conflict by inventing an unboxing rule: target compiler/VM
validation is needed. Struct reference assignment remains distinct from casting.

### Special name parameters are not freely computed strings

`ScriptEventName`, `CustomEventName`, and `StructVarName` are special function
parameter categories. Each accepts a raw string literal, whose contents the
compiler checks against a declaration. The preceding argument's type supplies
the checked context; if no preceding argument exists, the receiver's type does.
They are not general storage types established by the reference, and a string
variable is rejected even if its value is constant or its current value names
an existing member.
[Source: Function Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Function_Reference#Special_Parameter_Types).

| Parameter category | Compiler checks literal against |
| --- | --- |
| `ScriptEventName` | Events on the relevant script type |
| `CustomEventName` | Custom events declared by the relevant script type |
| `StructVarName` | Members of the relevant struct type |

```papyrus
Function FindSample(Sample[] samples)
  Int position = samples.FindStruct("Weight", 1.0)
  String memberName = "Weight"
  ; position = samples.FindStruct(memberName, 1.0) ; invalid literal category
EndFunction
```

The language reference still lists Boolean, integer, float, string, and `None`
literals. Names used as special parameters are ordinary quoted tokens with
extra compile-time validation; the CK pages do not introduce a runtime
`Type` literal value. Qualified script types are type/name syntax, not a general
first-class type object.
[Source: Literals Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Literals_Reference).

## Fallout 4 properties, groups, flags, and native scripts

### Property groups

```text
group ::= 'Group' identifier flags* newline documentation?
          property+ 'EndGroup' newline
```

Groups organize properties for CK/game display; they do not add lexical scope
or require `GroupName.PropertyName` access. At least one property is required.
Group names are unique in a source file. A child group with a parent's name
merges with it; parent properties precede child properties. Group order and
within-group property order are preserved; ungrouped property order is not.
[Source: Group Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Group_Reference).

```papyrus
Group Settings CollapsedOnRef
  {Editor settings in source order.}
  Quest Property Controller Auto Const Mandatory
  Int Property Threshold = 3 Auto
EndGroup
```

### Flags and legal declaration sites

Use the target's actual `.flg` file for editor/user flags; keyword modifiers and
user-defined flags are different mechanisms. CK flags have these documented
sites and effects. `Mandatory` is an editor warning condition, not a guarantee
that a runtime property is non-`None`.
[Sources: Flag Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Flag_Reference),
[compiler flags-file input](https://fallout.wiki/wiki/Resource:Creation_Kit/Papyrus_Compiler#Flags).

| Flag/modifier | Legal site described by CK | Effect/constraint |
| --- | --- | --- |
| `Conditional` | Script, script variable, auto property | Exposes condition-system data; variable/property requires a conditional script; only one conditional script attachable to an object |
| `Hidden` | Script, property, struct member | Hides the corresponding editor selection/field; struct-member use is distinct from ordinary variable flags |
| `Default` | Script | CK script-picker classification |
| `Mandatory` | Property | Warns/red-marks missing editor values |
| `CollapsedOnRef` | Group | Initially collapsed in reference property window |
| `CollapsedOnBase` | Group | Initially collapsed in base-object property window |
| `Collapsed` | Group | Initially collapsed in both contexts |
| `Const` | Script, non-struct variable, auto property | Restricts storage/writes; save-game initialization rules differ by site |
| `Native` | Script, engine function/event declaration | Engine-defined script/type or callable; native function requires native script |
| `Global` | Function | No instance `Self`; forbidden on events |
| `DebugOnly` | Script, function | Call sites omitted with release compilation |
| `BetaOnly` | Script, function | Call sites omitted with final compilation |

The CK property page distinguishes three property forms as in the shared
baseline. `Const` applies to auto properties; it is not interchangeable with
`AutoReadOnly`. An auto const property is editor-filled, may retain a declared
literal fallback, and cannot be assigned in script. An auto read-only property
requires its initializer in source.
[Source: Property Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Property_Reference).

### Modern flags-file scopes and combinations

The published `Institute_Papyrus_Flags.flg` outline adds `StructVar` and `Group`
allowed-site names to the flags-file mechanism. These scopes distinguish a
struct member from an ordinary script variable and a group from its properties.
The outline assigns `Hidden` bit 0 to scripts/properties/struct members,
`Conditional` bit 1 to scripts/variables, `Default` bit 2 to scripts,
`CollapsedOnRef` bit 3 and `CollapsedOnBase` bit 4 to groups, and `Mandatory`
bit 5 to properties. These named flags are supplied by configuration; they
are not reserved Papyrus keywords. The real selected SDK flags file remains
authoritative if it differs from this published outline.
[Source: Open Papyrus flags-file transcription](https://open-papyrus.github.io/docs/Papyrus_Language_Reference/Lexial_structure/Flags.html).

The outline defines a composite as `Flag Collapsed CollapsedOnRef & CollapsedOnBase`.
This makes `Collapsed` apply both component flags; `&` in this declaration is a
flags-file combinator, not the Papyrus logical `&&` expression operator. A
small original example of the same form is:

```text
Flag CompactReference 3 { Group }
Flag CompactBase 4 { Group }
Flag Compact CompactReference & CompactBase
```

The reconstructed flags parser accepts numeric definitions with optional
allowed-site blocks, and a composite definition with two or more named
components. It recognizes `Script`, `Property`, `Variable`, `StructVar`,
`Function`, and `Group` scopes. A parser production does not establish whether
forward component references, conflicting scopes, cycles, duplicate bit
indices, or all possible numeric indices pass the target compiler's validation.
The outline only establishes the used indices above; the common flags metadata
must not be conflated with Starfield's guard/access keyword modifier encoding.
[Source: reconstructed FlagsParser](https://github.com/fireundubh/OpenPapyrus/blob/39065b24e61a66c070f20d86c5f669490cfa6ef1/FlagsParser.g4).

### Const storage and persistence rules

A const script cannot contain states or mutable auto properties/variables;
the runtime may discard its instance. Its reference cannot be stored in
object-level script variables. Const does not mean that its functions have no
effects: fragments can call other objects. A const variable requires its
initializer on its declaration line and cannot later be assigned. Const struct
members are forbidden. A const auto property's value comes from the editor;
saved property values are ignored so changed plugin values take effect when
loading a save.
[Sources: flags](https://fallout.wiki/wiki/Resource:Creation_Kit/Flag_Reference),
[const migration sections](https://fallout.wiki/wiki/Resource:Creation_Kit/Differences_from_Skyrim_to_Fallout_4).

```papyrus
Int Capacity = 12 Const
Quest Property Destination Auto Const

Function InvalidWrites()
  ; Capacity = 13 ; invalid write to Const variable
  ; Destination = None ; invalid write to Const auto property
EndFunction
```

CK pages disagree in wording about whether native/const scripts can contain
const variables: the script-structure page says no variables, whereas the flag,
variable, and migration descriptions permit const variables in const scripts
and the variable page bans only non-const variables in native/const scripts.
Preserve that distinction as an unresolved compiler acceptance question rather
than applying the broadest prohibition to every context.
[Sources: script header](https://fallout.wiki/wiki/Resource:Creation_Kit/Script_File_Structure#Header_Line),
[variables](https://fallout.wiki/wiki/Resource:Creation_Kit/Variable_Reference),
[flags](https://fallout.wiki/wiki/Resource:Creation_Kit/Flag_Reference).

### Native script boundary and event declarations

Fallout 4 makes `Native` a script-level marker. Native scripts describe types
known to the engine; they cannot contain states or auto properties. Only native
scripts may define new ordinary engine events or native functions. Non-native
scripts handle inherited events and use `CustomEvent` for new script-sent
notifications. Merely marking a function native does not install a binding:
the game reports a missing engine implementation when called.
[Sources: migration guide](https://fallout.wiki/wiki/Resource:Creation_Kit/Differences_from_Skyrim_to_Fallout_4#Native_Scripts),
[Function Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Function_Reference),
[Events Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Events_Reference).

### Release/final code generation

The Fallout 4 compiler's `-release`/`-r` strips calls to `DebugOnly` functions;
`-final` strips calls to `BetaOnly` functions. Script-level flags apply to its
functions when used from other scripts. CK's release-final mode combines release,
optimization, and final options; the default editor compilation includes these
calls. This is code generation, not a runtime logging switch.
[Sources: compiler options](https://fallout.wiki/wiki/Resource:Creation_Kit/Papyrus_Compiler),
[conditional compilation](https://fallout.wiki/wiki/Resource:Creation_Kit/Differences_from_Skyrim_to_Fallout_4#Conditionally-Compiled_Script_Functions).

Keep required program effects out of arguments to a removable call. The CK
summary does not specify all argument-evaluation, returned-value, or side-effect
cases after removal. The reconstructed release processor is supplementary
evidence for rewriting call nodes, not sufficient proof of every compiler mode.
[Source: reconstructed release processor](https://github.com/fireundubh/OpenPapyrus/blob/39065b24e61a66c070f20d86c5f669490cfa6ef1/PapyrusReleaseProcessorFO4.g).

## Fallout 4 arrays and compiler-provided operations

`New T[expression]` accepts an integer variable/expression, unlike Skyrim's
literal-size form. Creation is restricted to executable bodies. Element types
cannot themselves be arrays, so multidimensional array types are rejected.
Fresh scalar slots contain their default values; object/struct slots contain
`None`. A `None` array's `Length` is documented to return `0`.
[Source: Array Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Array_Reference).

```papyrus
Function CreateSamples(Int count)
  Sample[] samples = new Sample[count]
  if count > 0
    samples[0] = new Sample
  endif
EndFunction
```

The following signatures use `T` for the receiver array's element type and `M`
for the selected struct member's type. They are explanatory metavariables, not
generic syntax accepted in a `.psc` file. The special-name parameter must be a
raw literal and is checked against the receiver struct type.

| Signature | Effect and documented result | Source |
| --- | --- | --- |
| `Int Function Find(T akElement, Int aiStartIndex = 0) Native` | Search forward; returns matching index or negative when absent | [Find](https://fallout.wiki/wiki/Resource:Creation_Kit/Find_-_Array) |
| `Int Function RFind(T akElement, Int aiStartIndex = -1) Native` | Search backward; `-1` starts at end; negative when absent | [RFind](https://fallout.wiki/wiki/Resource:Creation_Kit/RFind_-_Array) |
| `Int Function FindStruct(StructVarName asVarName, M akElement, Int aiStartIndex = 0) Native` | Search matching member value forward; matching struct index or negative | [FindStruct](https://fallout.wiki/wiki/Resource:Creation_Kit/FindStruct_-_Array) |
| `Int Function RFindStruct(StructVarName asVarName, M akElement, Int aiStartIndex = -1) Native` | Search member value backward; matching struct index or negative | [RFindStruct](https://fallout.wiki/wiki/Resource:Creation_Kit/RFindStruct_-_Array) |
| `Function Add(T akElement, Int aiCount = 1) Native` | Append one or repeated elements, growing array; no return | [Add](https://fallout.wiki/wiki/Resource:Creation_Kit/Add_-_Array) |
| `Function Insert(T akElement, Int aiLocation) Native` | Insert and grow at location; no return | [Insert](https://fallout.wiki/wiki/Resource:Creation_Kit/Insert_-_Array) |
| `Function Remove(Int aiLocation, Int aiCount = 1) Native` | Remove consecutive elements and shrink; no return | [Remove](https://fallout.wiki/wiki/Resource:Creation_Kit/Remove_-_Array) |
| `Function RemoveLast() Native` | Remove final element and shrink; no return | [RemoveLast](https://fallout.wiki/wiki/Resource:Creation_Kit/RemoveLast_-_Array) |
| `Function Clear() Native` | Remove all elements, leaving a zero-length array; no return | [Clear](https://fallout.wiki/wiki/Resource:Creation_Kit/Clear_-_Array) |

`Add(structValue, count)` repeats the same struct reference, not distinct copies.
Array aliasing therefore matters both for resizing and member mutation. `Clear`
produces an allocated empty array; do not equate this with assigning `None`.
The individual method pages do not comprehensively specify invalid counts,
out-of-range insert/remove positions, calls on `None`, capacity overflow, or
search through `None` struct entries. Those failure cases remain runtime QA
requirements rather than invented clamping or exception rules.
[Sources: Add note](https://fallout.wiki/wiki/Resource:Creation_Kit/Add_-_Array),
[Clear](https://fallout.wiki/wiki/Resource:Creation_Kit/Clear_-_Array).

The CK `RFindStruct` page's example accidentally calls `RFind` and advances the
start index. Follow its signature and backward-search description, not that
example. After a match at index `i > 0`, continue at `i - 1`; stop at zero,
because passing `-1` restarts at the end.
[Sources: RFindStruct](https://fallout.wiki/wiki/Resource:Creation_Kit/RFindStruct_-_Array),
[RFind](https://fallout.wiki/wiki/Resource:Creation_Kit/RFind_-_Array).

The migration page says the array size restriction remains enforced but does
not name a numeric bound. Do not carry Skyrim's `128` bound into a future target
as an authoritative Fallout 4/Starfield limit based only on that sentence.
Distinguish the compiler's constant-size validation, the VM's allocation limit,
and PEX operand/count layout; each needs versioned evidence.
[Source: Array Sizes](https://fallout.wiki/wiki/Resource:Creation_Kit/Differences_from_Skyrim_to_Fallout_4#Array_Sizes).

## Fallout 4 custom and remote events

### Definitions and handler signatures

```text
custom-declaration ::= 'CustomEvent' identifier newline
remote-handler     ::= 'Event' defining-script '.' event-name
                       '(' defining-script sender [',' original-parameters] ')'
                       newline statements 'EndEvent' newline
custom-handler     ::= 'Event' defining-script '.' custom-name
                       '(' defining-script sender ',' 'Var[]' arguments ')'
                       newline statements 'EndEvent' newline
```

A custom declaration is at script scope, outside functions/events/properties,
and cannot conflict with a function/event in the script or parent. Handler
qualification and sender type must identify the original declaring script.
For inherited ordinary events, use the least-derived type that actually declares
the event, not an arbitrary receiver subtype. Remaining remote parameters match
the original event; custom handlers have exactly sender plus `Var[]`.
[Source: Events Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Events_Reference).

```papyrus
; Producer script, named Example:Producer and derived from Quest
CustomEvent Ready

Function NotifyReady()
  Var[] arguments = new Var[1]
  arguments[0] = 3
  SendCustomEvent("Ready", arguments)
EndFunction
```

```papyrus
; Consumer script, derived from Quest
Example:Producer Property Source Auto Const Mandatory

Event OnInit()
  RegisterForCustomEvent(Source, "Ready")
EndEvent

Event Example:Producer.Ready(Example:Producer akSender, Var[] akArgs)
  if akArgs.Length == 1 && akArgs[0] is Int
    Int amount = akArgs[0] as Int
  endif
EndEvent
```

These are invalid: a sender typed as a parent instead of the named declaring
type; an `Int` parameter instead of `Var[]`; an undeclared custom event name;
a string variable in the registration's name slot; direct invocation of a
custom/remote handler. An ordinary event's direct call also does not relay it to
remote subscribers.
[Sources: Events Reference](https://fallout.wiki/wiki/Resource:Creation_Kit/Events_Reference),
[Custom Papyrus Events](https://fallout.wiki/wiki/Resource:Creation_Kit/Custom_Papyrus_Events).

### Registration and send methods

These are instance methods on the native `ScriptObject` base, not standalone
syntax operations. The Fallout 4 CK pages specify no return value:

| Exact CK signature | Role | Source |
| --- | --- | --- |
| `Function RegisterForCustomEvent(ScriptObject akSender, CustomEventName asEventName) Native` | Subscribe this script instance to sender's declared custom event | [RegisterForCustomEvent](https://fallout.wiki/wiki/Resource:Creation_Kit/RegisterForCustomEvent_-_ScriptObject) |
| `Function UnregisterForCustomEvent(ScriptObject akEventSource, CustomEventName asEventName) Native` | Remove this instance's matching subscription | [UnregisterForCustomEvent](https://fallout.wiki/wiki/Resource:Creation_Kit/UnregisterForCustomEvent_-_ScriptObject) |
| `Function SendCustomEvent(CustomEventName asEventName, Var[] akArgs = None) Native` | Send receiver script's own/inherited custom event, without waiting | [SendCustomEvent](https://fallout.wiki/wiki/Resource:Creation_Kit/SendCustomEvent_-_ScriptObject) |
| `Function RegisterForRemoteEvent(ScriptObject akEventSource, ScriptEventName asEventName) Native` | Subscribe this instance to engine events received by source | [RegisterForRemoteEvent](https://fallout.wiki/wiki/Resource:Creation_Kit/RegisterForRemoteEvent_-_ScriptObject) |
| `Function UnregisterForRemoteEvent(ScriptObject akEventSource, ScriptEventName asEventName) Native` | Remove this instance's matching subscription | [UnregisterForRemoteEvent](https://fallout.wiki/wiki/Resource:Creation_Kit/UnregisterForRemoteEvent_-_ScriptObject) |

Subscriptions belong to an individual script instance, not every script attached
to a form/alias/effect. Sending returns immediately; it does not wait for receivers
or establish delivery order. The sender supplied to handlers is the object on
which `SendCustomEvent` was called. CK describes automatic unregistration when a
quest stops (including its aliases) and when an active effect is removed; the
overview instead says quest restarts. Treat exact restart/stop timing as an
engine lifecycle verification item. Missing sender, duplicate subscription,
delivery after unregistration, and payload mutation during concurrent delivery
are not comprehensively defined by these pages.
[Sources: custom event overview](https://fallout.wiki/wiki/Resource:Creation_Kit/Custom_Papyrus_Events),
[registration](https://fallout.wiki/wiki/Resource:Creation_Kit/RegisterForCustomEvent_-_ScriptObject),
[sending](https://fallout.wiki/wiki/Resource:Creation_Kit/SendCustomEvent_-_ScriptObject).

### `ScriptObject` and event-model migration

Fallout 4's common `ScriptObject` represents a script instance independently of
its bound game object. Its functions can run when that game object is unavailable;
functions from a more specific native type may still fail. Timer registration
replaces Skyrim update events; hit/magic-effect events require registrations and
inventory events require filters. These are declaration and runtime differences,
not keywords, and a compiler should not assume Skyrim event declarations when
checking a Fallout 4 project.
[Sources: migration guide](https://fallout.wiki/wiki/Resource:Creation_Kit/Differences_from_Skyrim_to_Fallout_4),
[ScriptObject](https://fallout.wiki/wiki/Resource:Creation_Kit/ScriptObject_Script).

Fallout 4 changes state callback signatures to
`Event OnBeginState(String asOldState)` and
`Event OnEndState(String asNewState)`; use target declarations rather than the
Skyrim zero-argument callback shapes. Runtime transition details belong in
[Runtime semantics](runtime.md).
[Source: ScriptObject event declarations](https://fallout.wiki/wiki/Resource:Creation_Kit/ScriptObject_Script).

### Dynamic calls and properties

Fallout 4 adds dynamic communication methods that deliberately omit a static
dependency on the named script/member. Their names are ordinary `String`
parameters, unlike `ScriptEventName`/`CustomEventName`/`StructVarName` categories.
The compiler cannot validate the dynamic name, signature, or argument conversions.
The caller must supply exact parameter/property types, including explicit
upcasts from an `Actor` to an expected `ObjectReference` or `Form`.
[Source: Inter-mod Communication](https://fallout.wiki/wiki/Resource:Creation_Kit/Inter-mod_Communication).

| CK signature | Documented result/failure | Source |
| --- | --- | --- |
| `ScriptObject Function CastAs(String asScriptName) Native` | Returns selected script or `None` if missing/not attached; selection among multiple eligible copies is unspecified | [CastAs](https://fallout.wiki/wiki/Resource:Creation_Kit/CastAs_-_ScriptObject) |
| `Var Function CallFunction(String asFuncName, Var[] aParams) Native` | Synchronous result; missing function errors; exact argument types required | [CallFunction](https://fallout.wiki/wiki/Resource:Creation_Kit/CallFunction_-_ScriptObject) |
| `Function CallFunctionNoWait(String asFuncName, Var[] aParams) Native` | Immediate return without result; same name/type checks deferred to runtime | [CallFunctionNoWait](https://fallout.wiki/wiki/Resource:Creation_Kit/CallFunctionNoWait_-_ScriptObject) |
| `Var Function GetPropertyValue(String asPropertyName) Native` | Returns value; missing property errors | [GetPropertyValue](https://fallout.wiki/wiki/Resource:Creation_Kit/GetPropertyValue_-_ScriptObject) |
| `Function SetPropertyValue(String asProperyName, Var aValue) Native` | Synchronous set; missing property/wrong value type errors | [SetPropertyValue](https://fallout.wiki/wiki/Resource:Creation_Kit/SetPropertyValue_-_ScriptObject) |
| `Function SetPropertyValueNoWait(String asProperyName, Var aValue) Native` | Asynchronous set without result; same exact-type requirement | [SetPropertyValueNoWait](https://fallout.wiki/wiki/Resource:Creation_Kit/SetPropertyValueNoWait_-_ScriptObject) |
| `Var Function CallGlobalFunction(String asScriptName, String asFuncName, Var[] aParams) Native Global` | Synchronous result; missing script/function errors; exact types required | [CallGlobalFunction](https://fallout.wiki/wiki/Resource:Creation_Kit/CallGlobalFunction_-_Utility) |
| `Function CallGlobalFunctionNoWait(String asScriptName, String asFuncName, Var[] aParams) Native Global` | Immediate return without result; runtime lookup/type failures | [CallGlobalFunctionNoWait](https://fallout.wiki/wiki/Resource:Creation_Kit/CallGlobalFunctionNoWait_-_Utility) |

The CK setter signatures spell `asProperyName` without the second `t`, while
their parameter prose uses `asPropertyName`; retain the recorded signature
without claiming that named-argument spelling is verified against SDK source.
None of these signatures specifies an optional argument/default. `CastAs`
can cross between scripts attached to the same form without manually walking
their inheritance tree, unlike the static `As` syntax. These methods do not
turn custom-event literal-name checks into dynamic string lookups.
[Sources: CastAs](https://fallout.wiki/wiki/Resource:Creation_Kit/CastAs_-_ScriptObject),
[SetPropertyValue](https://fallout.wiki/wiki/Resource:Creation_Kit/SetPropertyValue_-_ScriptObject).

## Starfield additions and the evidence boundary

Bethesda documents a separate compiler and game ID. A rule listed here is a
Starfield source or runtime requirement. The exact SDK, emitted representation
and behavior of a particular engine build require their own evidence.
[Differences from Fallout 4](https://starfield.creationkit.bethesda.net/Differences_from_Fallout_4_to_Starfield)

### Names, types and declarations

* The first non-comment line names the script. A name component begins with
  a letter or underscore and continues with letters, digits or underscores.
  In `Lab:Stores:Stock`, the first two
  components identify folders under the import root and the last identifies
  `Stock.psc`. Importing a namespace exposes script names. Importing a script
  exposes its globals and structs. Ambiguous names require qualification.
  A struct declared by that script can be spelled `Lab:Stores:Stock:Entry`.
  Top-level definitions may follow their uses. Local variables must precede use.
  [Identifiers](https://starfield.creationkit.bethesda.net/Identifier_Reference),
  [file structure](https://starfield.creationkit.bethesda.net/Script_File_Structure)
* Keywords are case-insensitive and reserved. The Starfield list adds
  `Guard`, `LockGuard`, `EndLockGuard`, `TryLockGuard`, `ElseTryLockGuard`,
  `EndTryLockGuard`, `RequiresGuard`, `ProtectsFunctionLogic`, `Private`,
  `Protected`, `Internal` and `SelfOnly` to the Fallout 4 list above.
  [Keywords](https://starfield.creationkit.bethesda.net/Keyword_Reference)
* A script owns each struct type. Instances have reference identity.
  Structs have no inheritance, functions or events. Fields may carry
  documentation and cannot be arrays, structs, `Var` or `Const`.
  `New Entry` creates an instance with the declared member defaults.
  Allocating an array of entries does not construct each instance.
  [Structs](https://starfield.creationkit.bethesda.net/Struct_Reference)
* A `Var` holds a value and its dynamic type. Use `Is` to test a type and
  `As` to perform a conversion. Both have cast precedence. A `Var[]` is an
  array of such values. The cast reference excludes arrays from conversion to
  `Var` despite the broader wording in the variable reference. The cast
  reference also rules out casts to structs. Verify extraction of a boxed
  struct with the selected compiler before assuming an exception.
  [Variables](https://starfield.creationkit.bethesda.net/Variable_Reference),
  [operators](https://starfield.creationkit.bethesda.net/Operator_Reference),
  [casts](https://starfield.creationkit.bethesda.net/Cast_Reference)
* Groups contain one or more properties. Group names are unique within a file.
  Matching inherited groups merge, with parent entries first by default.
  Preserve group order and property order within each group. Ungrouped
  properties lack that ordering guarantee. `Mandatory` warns the editor about
  unfilled properties. `CollapsedOnBase`, `CollapsedOnRef` and `Collapsed`
  affect group presentation.
  [Groups](https://starfield.creationkit.bethesda.net/Group_Reference),
  [flags](https://starfield.creationkit.bethesda.net/Flag_Reference)

The [cast reference](https://starfield.creationkit.bethesda.net/Cast_Reference)
gives these additional conversion rules. It does not settle every operator's
choice of a common operand type.

| Destination | Automatic source types | Particular behavior |
| --- | --- | --- |
| `Bool` | Any | A nonempty array or non-null struct is true. A `Var` uses its contents. |
| `Int` | No implicit conversion | Explicit conversion truncates floats. Unconvertible strings or boxed values yield zero. |
| `Float` | `Int` | Unconvertible strings or boxed values yield zero on explicit conversion. |
| `String` | Any | Arrays and structs format their contents, possibly truncated. |
| Script | Derived object | An explicit downcast may fail and yield `None`. |
| `Var` | Non-array values | The dynamic type is retained. |

### Storage and script flags

Only a native script may introduce engine events and native functions. The
[property reference](https://starfield.creationkit.bethesda.net/Property_Reference)
prohibits auto properties on native scripts. Const scripts
cannot have states or mutable auto properties, and their instances cannot be
held in script fields. There is a real discrepancy about field declarations.
The [file structure page](https://starfield.creationkit.bethesda.net/Script_File_Structure)
prohibits all variables on native and const scripts. The
[variable reference](https://starfield.creationkit.bethesda.net/Variable_Reference)
specifically prohibits non-const fields. The
[flag reference](https://starfield.creationkit.bethesda.net/Flag_Reference)
excludes data and states on native scripts but mentions only mutable fields
for const scripts. The legality of const fields on each script kind remains open.

A const variable needs an initializer on its declaration line. An `Auto Const`
property accepts a value from the editor. A script cannot assign it, and loading
a save uses the current plugin value. An `AutoReadOnly` property instead derives
its value from the script. These forms differ even when the initial values match.
The compiler checks direct writes, including an array element or struct field
reached directly from a const property. A separate reference to the container
can still mutate its contents. See [properties](https://starfield.creationkit.bethesda.net/Property_Reference),
[variables and properties](https://starfield.creationkit.bethesda.net/Variables_and_Properties)
and [save file notes](https://starfield.creationkit.bethesda.net/Save_File_Notes_%28Papyrus%29).

Further [editor flags](https://starfield.creationkit.bethesda.net/Flag_Reference)
have distinct declaration sites.

* `Conditional` exposes the script to conditions. A conditional field or
  conditional auto property's backing field requires a conditional script.
  The editor permits only one such script on an object.
* `Hidden` affects script selection, property display or struct field display
  according to its site. `Default` categorizes a script in the editor.
  Access restrictions on auto properties still allow editor assignment.
* `DebugOnly` and `BetaOnly` also apply at script scope, affecting calls
  to that script's functions from other scripts.

### Access and overriding

Visibility defaults to public. An auto property carries its own access flags.
A full property of type `T` defines at least one of `T Function Get()` and
`Function Set(T value)`. Check their existence and permissions separately.
A public getter can coexist with an internal setter. Functions, including globals, also
support access flags. Check both permissions for a compound property update.
[Access modifiers](https://starfield.creationkit.bethesda.net/Access_Modifiers_%28Papyrus%29),
[property reference](https://starfield.creationkit.bethesda.net/Property_Reference)

| Modifier | Allowed access | Function overrides |
| --- | --- | --- |
| `Private` | The defining script, including a different instance of that script | Other states of the defining script only |
| `Protected` | Defining script and descendants, including other instances | Descendants and states |
| `Internal` | Scripts in the defining namespace and its child namespaces. Requires a named namespace | Descendants and states |
| `SelfOnly` | Requires `Private` or `Protected`. Restricts the receiver to implicit or explicit `Self`, or `Parent` | Follows the accompanying visibility modifier |

A function or property requiring guards cannot also specify access modifiers.
It has the effective access of `Private SelfOnly`. For a full property this
restriction applies to each guarded accessor independently.

### Guard declarations and protected access

A top-level `Guard G` declares a name private to the script. A data guard must
protect at least one field or auto property. `RequiresGuard(G)` associates
storage with its guard.
A function may require several guards, for example `RequiresGuard(G, H)`.
Callers must hold every required guard. The function body assumes them held
on entry. A full property can declare different requirements on its two accessors.
The property header itself cannot require a guard.

State overrides must keep the same requirements. A required guard may be used
by any of the implementations in that set. Descendants cannot override such a
function because they cannot name the parent's private guards.
`ProtectsFunctionLogic` on a guard relaxes data-use checks and permits protection
of an operation without associated storage. Functions can require this guard,
but variables and properties cannot. [Guards](https://starfield.creationkit.bethesda.net/Guards_%28Papyrus%29),
[flag reference](https://starfield.creationkit.bethesda.net/Flag_Reference)

### Lock and try-lock statements

The following notation uses one line per header or terminator. A guard list
contains at least one name. Parentheses may enclose the list.

```text
names       ::= identifier (',' identifier)*
guard-list  ::= names | '(' names ')'
lock        ::= 'LockGuard' guard-list NL
                statements 'EndLockGuard' NL
try-lock    ::= 'TryLockGuard' guard-list NL
                statements
                ('ElseTryLockGuard' guard-list NL statements)*
                ('Else' NL statements)?
                'EndTryLockGuard' NL
```

```papyrus
ScriptName Lab:Counter
Guard TotalGuard
Guard EstimateGuard
Int Total RequiresGuard(TotalGuard)
Int Estimate RequiresGuard(EstimateGuard)

Int Function ReadAvailable()
    TryLockGuard TotalGuard
        Return Total
    ElseTryLockGuard EstimateGuard
        Return Estimate
    Else
        Return -1
    EndTryLockGuard
EndFunction
```

* Each attempt acquires the entire group or none of it. A blocking lock waits
  until the entire group is available. A failed try immediately advances to
  the next alternative in source order. The optional final branch gains no
  guards from failed attempts.
* Each successful branch adds its acquired guards to the outer scope. Both
  fallthrough and early return release that acquisition. An enclosing lock
  remains held until its own scope exits. Evaluate a guarded return expression
  while access is still permitted.
* The compiler diagnoses redundant explicit nesting of the same lock and
  unused data locks. Accessing protected data or calling a function that
  requires the guard counts as use. Runtime recursion and references shared
  across scripts are discussed in [runtime semantics](runtime.md#starfield-and-unresolved-verification).

Bethesda's [statement grammar](https://starfield.creationkit.bethesda.net/Statement_Reference)
and [guard examples](https://starfield.creationkit.bethesda.net/Guards_%28Papyrus%29)
establish the alternatives and the absence of a source result variable.
The reconstructed [parser](https://github.com/fireundubh/OpenPapyrus/blob/39065b24e61a66c070f20d86c5f669490cfa6ef1/PapyrusParserSF1.g4)
omits alternatives. The [generator](https://github.com/fireundubh/OpenPapyrus/blob/39065b24e61a66c070f20d86c5f669490cfa6ef1/PapyrusGenSF1.g)
mentions a result identifier in a generator comment. Use
the CK grammar for source spelling.

### Arrays, calls and name parameters

* `T[]` has a non-array element type and zero-based indices. In executable
  code `New T[n]` takes an integer expression. A property populated by the
  editor gets its length from the supplied elements. `Length` is read-only
  and yields zero for a null array reference. Verify numeric bounds independently.
  [Array reference](https://starfield.creationkit.bethesda.net/Array_Reference)
* Array assignment shares the array. Explicit conversion between different
  array types requires castable element types and creates a separate array.
  Each failed element conversion supplies the destination type's default
  value. `Is` uses exact primitive types and admits compatible object types.
  [Variables](https://starfield.creationkit.bethesda.net/Variable_Reference),
  [casts](https://starfield.creationkit.bethesda.net/Cast_Reference)
* Parameter defaults are constants. After the first optional parameter all
  remaining parameters need defaults. A named argument selects its parameter
  by name. The compiler supplies omitted defaults at the call site.
  `ScriptEventName`, `CustomEventName` and `StructVarName` accept string literals
  only. Validate the literal as an ordinary event, custom event or struct
  field respectively, using the preceding parameter's type or, for the first
  parameter, the receiver. A variable with a known string value still fails
  the literal requirement.
  [Functions](https://starfield.creationkit.bethesda.net/Function_Reference)

For a receiver `T[]`, `T` denotes the element type. For struct searches,
`F` denotes the type of the field named by the first argument. These letters
are notation for the table. The mutating operations return no value. The
four index searches return an `Int` and use a negative result for a miss.

| Operation | Parameters in order | Effect |
| --- | --- | --- |
| [`Add`](https://starfield.creationkit.bethesda.net/Add_-_Array) | `T akElement`, `Int aiCount = 1` | Append the evaluated value repeatedly. A struct is shared across the new entries. |
| [`Insert`](https://starfield.creationkit.bethesda.net/Insert_-_Array) | `T akElement`, `Int aiLocation` | Grow the array at the specified index. |
| [`Remove`](https://starfield.creationkit.bethesda.net/Remove_-_Array) | `Int aiLocation`, `Int aiCount = 1` | Remove entries starting at the specified index. |
| [`RemoveLast`](https://starfield.creationkit.bethesda.net/RemoveLast_-_Array) | None | Drop the last element. |
| [`Clear`](https://starfield.creationkit.bethesda.net/Clear_-_Array) | None | Reduce the length to zero. |
| [`Find`](https://starfield.creationkit.bethesda.net/Find_-_Array) | `T akElement`, `Int aiStartIndex = 0` | Search forward. |
| [`RFind`](https://starfield.creationkit.bethesda.net/RFind_-_Array) | `T akElement`, `Int aiStartIndex = -1` | Search backward, by default from the last element. |
| [`FindStruct`](https://starfield.creationkit.bethesda.net/FindStruct_-_Array) | `StructVarName asVarName`, `F akElement`, `Int aiStartIndex = 0` | Search a field forward. |
| [`RFindStruct`](https://starfield.creationkit.bethesda.net/RFindStruct_-_Array) | `StructVarName asVarName`, `F akElement`, `Int aiStartIndex = -1` | Search a field backward. Some examples incorrectly spell this `RFind`. |

The dedicated CK page adds
[`GetAllMatchingStructs`](https://starfield.creationkit.bethesda.net/GetAllMatchingStructs_-_Array)
to the array overview. For a receiver of type `T[]` with struct element `T`,
bind the following arguments in declaration order.

| Parameter | Type and default | Constraint |
| --- | --- | --- |
| `asVarName` | `StructVarName`, required | Name a field of `T` |
| `akElement` | Selected field's type, required | Compare the field with this value |
| `aiStartIndex` | `Int`, default `0` | Include this index |
| `aiEndIndex` | `Int`, default `-1` | Exclude this index, with `-1` meaning through the end |

For example, if `entries` holds structs with an integer field `Rank`,
`entries.GetAllMatchingStructs("Rank", 3, 2, 5)` considers indices 2, 3 and 4.
The result is a new `T[]` referring to the matching instances. Changing a
matched instance can affect both views. Invalid bounds and null entries
need versioned evidence. The experimental spelling in
[Caprica's resolver](https://github.com/Orvid/Caprica/blob/e4dee0860914d75e770d3f9ab374f7aba474b701/Caprica/papyrus/PapyrusResolutionContext.cpp)
does not define a second CK spelling.

### Events, registrations and states

[`ScriptObject`](https://starfield.creationkit.bethesda.net/ScriptObject_Script)
is the common native base of scripts. The
[event reference](https://starfield.creationkit.bethesda.net/Events_Reference)
distinguishes three cases.

| Source form | Binding |
| --- | --- |
| `Event E(...)` | Only a native script can introduce a new ordinary event. An event has no return value and cannot be global. |
| `Event A.E(A sender, ...)` | For a remote event, `A` is the least derived type declaring `E`. The first parameter has type `A`. The rest match the event. |
| `CustomEvent E` and `Event A.E(A sender, Var[] args)` | Declare the name on the sender. Reject collisions with functions or events in that script or its ancestors. A handler names the declaring type and accepts the sender and payload. |

Remote and custom handlers cannot be called directly. A direct call to an
ordinary event does not notify remote listeners. Registration applies to
the registering script. Quest and alias registrations end when the quest
stops, and an active effect's registrations end on removal.

| Native `Protected SelfOnly` member | Parameters in order | Result |
| --- | --- | --- |
| [`RegisterForRemoteEvent`](https://starfield.creationkit.bethesda.net/RegisterForRemoteEvent_-_ScriptObject) | `ScriptObject akEventSource`, `ScriptEventName asEventName` | `Bool`, unlike the archived Fallout 4 declaration |
| [`RegisterForCustomEvent`](https://starfield.creationkit.bethesda.net/RegisterForCustomEvent_-_ScriptObject) | `ScriptObject akEventSource`, `CustomEventName asEventName` | No return value |
| [`SendCustomEvent`](https://starfield.creationkit.bethesda.net/SendCustomEvent_-_ScriptObject) | `CustomEventName asEventName`, `Var[] akArgs = None` | No return value |

Both state methods are `Protected SelfOnly`.
[`GetState()`](https://starfield.creationkit.bethesda.net/GetState_-_ScriptObject)
returns a `String`. The dedicated
[`GotoState(String asNewState)`](https://starfield.creationkit.bethesda.net/GotoState_-_ScriptObject)
page specifies no return value despite the string result in the base script
summary. Check the installed declaration before exporting it. The outgoing
state receives `OnEndState(String asNewState)` and the incoming state receives
`OnBeginState(String asOldState)`. These signatures differ from Skyrim's
zero-argument events. See [runtime semantics](runtime.md#starfield-and-unresolved-verification)
for sequencing.

### Compiler inputs and build modes

The [compiler reference](https://starfield.creationkit.bethesda.net/Papyrus_Compiler_Reference)
gives earlier import folders priority over later ones. A project's imports
replace command-line imports for script search. Folio's later-dependency
priority is a separate [project policy](../architecture/project-model.md).
The compiler reference uses `Institute_Papyrus_Flags.flg` in an example.
The [VS Code guide](https://starfield.creationkit.bethesda.net/VSCode)
uses `Starfield_Papyrus_Flags.flg`. Inspect the actual SDK file for valid
flag names, bit positions and sites.

[Project options](https://starfield.creationkit.bethesda.net/Papyrus_Projects)
distinguish optimization, release and final mode. The CK release preset enables
optimization and release, stripping calls to `DebugOnly` functions. Release
final also enables final mode, stripping calls to `BetaOnly` functions.
The effect on argument side effects and on uses of return values needs
compiler evidence. A [Boolean debug-only function](https://starfield.creationkit.bethesda.net/IsAutomatedTestControllingPlayerInProgress_-_Game)
illustrates why a rule limited to discarded calls is insufficient.

### Remaining grammar questions

The reconstructed [lexer](https://github.com/fireundubh/OpenPapyrus/blob/39065b24e61a66c070f20d86c5f669490cfa6ef1/PapyrusLexerSF1.g4)
includes `DependentType` and `Void`. The CK keyword list and the reconstructed
[parser](https://github.com/fireundubh/OpenPapyrus/blob/39065b24e61a66c070f20d86c5f669490cfa6ef1/PapyrusParserSF1.g4)
do not establish either as a user-declarable type. The parser also suggests
state-local properties and groups, and initialized const locals. The
[type walker](https://github.com/fireundubh/OpenPapyrus/blob/39065b24e61a66c070f20d86c5f669490cfa6ef1/PapyrusTypeWalkerSF1.g)
suggests restrictions on global functions locking guards. Confirm these cases
with the intended compiler before accepting or rejecting them.

## Fallout 76 and other games

The upstream [Champollion decompiler](https://github.com/Orvid/Champollion/tree/bc961a0bdfb4831f8240e6dacee0818b4bf81e00)
names Fallout 76 as a supported PEX family. This is evidence of an artifact
consumer's scope, not a Bethesda source-language reference. No complete public,
versioned Fallout 76 CK language specification was established in this audit.
Do not infer its source grammar, `Var`/struct limits, const behavior, native
bindings, event lifecycle, or multiplayer execution model from Fallout 4.

If Fallout 76 becomes a target, obtain auditable game/compiler evidence for
every matrix cell, identify the game/PEX revision, and separately establish
source access and distribution terms. Artifact inspection can verify a PEX
header/opcode without proving the original source spelling or VM semantics.
[Sources: Champollion](https://github.com/Orvid/Champollion),
[Open Papyrus resource inventory](https://open-papyrus.github.io/docs/Additional_Resources.html).

Fallout 3 and Fallout: New Vegas use the earlier scripting family, not the
Papyrus dialect extension described in the Fallout 4 CK migration reference.
They are not implicit Papyrus targets. Future Bethesda games also require
their own evidence; "later engine" is not a compatibility specification.
[Source: CK comparison with previous scripting](https://fallout.wiki/wiki/Resource:Creation_Kit/Differences_from_Previous_Scripting).

## Third-party compilers and experimental dialect extensions

Caprica deliberately has additional syntax such as `For`, `ForEach`, `Switch`,
and `Do`/`LoopWhile`; it must not define Bethesda conformance merely because it
accepts a script. Its pinned parser still marks `Guard`/`TryGuard` blocks as
experimental and terminates them with `EndGuard`. Such spellings must be kept
separate from Starfield CK's `LockGuard`/`TryLockGuard` inventory. Decompiler
output may choose a provisional spelling or reconstruct equivalent control flow;
it is not original source-language evidence.
[Sources: Caprica parser](https://github.com/Orvid/Caprica/blob/e4dee0860914d75e770d3f9ab374f7aba474b701/Caprica/papyrus/parser/PapyrusParser.cpp),
[Open Papyrus resources](https://open-papyrus.github.io/docs/Additional_Resources.html),
[Champollion](https://github.com/Orvid/Champollion).

## PEX layout evidence

Bethesda documents a game ID mismatch across these games in the
[Fallout 4](https://fallout.wiki/wiki/Resource:Creation_Kit/Differences_from_Skyrim_to_Fallout_4)
and [Starfield](https://starfield.creationkit.bethesda.net/Differences_from_Fallout_4_to_Starfield)
migration guides. The table records the pinned Caprica implementation as
secondary evidence. Its chosen output versions do not establish the set of
formats accepted by any game.

| Game | Writer version and byte order | Object, debug and instruction differences |
| --- | --- | --- |
| Skyrim SE | 3.2, big-endian | No object const byte, struct table or guard table. Debug data ends after function information. |
| Fallout 4 | 3.9, little-endian | Adds the object const byte and a struct table before variables. Debug data includes property groups and struct order. Instructions include type tests, struct access, struct search and array mutation. |
| Starfield | 3.12, little-endian | Also stores guards between variables and properties. Its instruction set includes matching-struct collection, locking, unlocking and conditional lock acquisition. |

Compare [version selection](https://github.com/Orvid/Caprica/blob/e4dee0860914d75e770d3f9ab374f7aba474b701/Caprica/pex/PexFile.h#L64-L82),
[byte order](https://github.com/Orvid/Caprica/blob/e4dee0860914d75e770d3f9ab374f7aba474b701/Caprica/pex/PexFile.cpp#L118-L124),
[object layout](https://github.com/Orvid/Caprica/blob/e4dee0860914d75e770d3f9ab374f7aba474b701/Caprica/pex/PexObject.cpp#L6-L31),
[debug sections](https://github.com/Orvid/Caprica/blob/e4dee0860914d75e770d3f9ab374f7aba474b701/Caprica/pex/PexDebugInfo.cpp#L3-L17)
and [opcode families](https://github.com/Orvid/Caprica/blob/e4dee0860914d75e770d3f9ab374f7aba474b701/Caprica/pex/PexInstruction.h#L51-L72).

## Versioned limits and implementation acceptance boundaries

| Domain | Established here | What must be established before support |
| --- | --- | --- |
| Fallout 4 compiler | CK identifies compiler banner as `2.X.X.X`; executable expressions allowed as array sizes; some size restriction retained | Exact build, numeric allocation bounds, constant/local const acceptance, release-call side effects |
| Fallout 4 VM | Resizable reference arrays, reference structs, per-script registration, asynchronous custom delivery documented | Failure behavior for bounds/None/capacity, struct unboxing, lifecycle edge cases |
| Fallout 4 PEX | CK explicitly rejects Skyrim/FO4 interchange by game ID | Exact supported header versions, layout/opcodes, counts and integer-width limits |
| Starfield compiler | CK identifies the 4.x family and documents guard syntax, visibility and special parameters | Versioned flags and SDK declarations, storage conflicts, stripping effects and corner cases in access checks |
| Starfield VM | CK documents event start order, state callbacks, recursive locks and all-or-nothing acquisition | Bounds, latent calls under guards, failure recovery, saved stacks and engine-specific limits |
| Starfield PEX | CK identifies a distinct game ID. Third-party codecs describe the layout above. | Versioned official artifacts, guard table and exact operand and branch encoding |
| Fallout 76 | Maintainer decompiler recognizes family | All language/compiler/VM/PEX target contracts |

[Sources: Fallout 4 compiler](https://fallout.wiki/wiki/Resource:Creation_Kit/Papyrus_Compiler),
[migration](https://fallout.wiki/wiki/Resource:Creation_Kit/Differences_from_Skyrim_to_Fallout_4),
[Starfield inventory](https://starfieldwiki.net/wiki/Starfield_Mod:Papyrus_Syntax_Reference),
[Champollion](https://github.com/Orvid/Champollion).
The active unresolved audit is tracked in [Roadmap](../planning/roadmap.md).
This guide's explicit unknowns are limits of source evidence; no engine/editor
QA or future-dialect implementation conformance is claimed.

## Source register

Starfield rules cite Bethesda CK pages inline, consulted **2026-12-16**.
The pages and their indexed text describe the language independently of the
community inventory below. Their revision dates do not identify SDK builds.

The following register records mirror revisions and community sources from
**2026-10-01**. These timestamps belong to the mirrors. Original CK links are
preserved by the archive pages. Examples in this guide are newly written.

| Source | Revision/version | Notes |
| --- | --- | --- |
| [FO4 language category](https://falloutck.uesp.net/w/index.php?title=Category:Papyrus_Language_Reference&oldid=1233) | `1233` | Inventory of 20 language-reference pages |
| [Default Value Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Default_Value_Reference&oldid=5682238) | `5682238`, 2026-08-17 | Added types' defaults |
| [Expression Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Expression_Reference&oldid=4994982) | `4994982`, 2024-10-06 | Stale grammar; dedicated feature pages take precedence |
| [Keyword Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Keyword_Reference&oldid=5682224) | `5682224`, 2026-08-17 | Reserved inventory |
| [Language Reference Notation](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Language_Reference_Notation&oldid=5682225) | `5682225`, 2026-08-17 | Notation conventions |
| [Literals Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Literals_Reference&oldid=5682253) | `5682253`, 2026-08-17 | Five literal kinds |
| [Operator Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Operator_Reference&oldid=5682227) | `5682227`, 2026-08-17 | Is precedence, comparison prose errors |
| [Papyrus Naming Conventions](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Papyrus_Naming_Conventions&oldid=4998794) | `4998794`, 2024-10-08 | Style only, explicitly copied Skyrim guidance |
| [State Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/State_Reference&oldid=5000650) | `5000650`, 2024-10-11 | Fallback prose error |
| [Statement Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Statement_Reference&oldid=5000652) | `5000652`, 2024-10-11 | Invalid/stale examples |
| [Identifier Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Identifier_Reference&oldid=5145849) | `5145849`, 2025-02-08 | Namespace naming |
| [Script File Structure](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Script_File_Structure&oldid=4999984) | `4999984`, 2024-10-10 | Imports and header restrictions |
| [Struct Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Struct_Reference&oldid=5000694) | `5000694`, 2024-10-11 | Member limits and reference semantics |
| [Variable Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Variable_Reference&oldid=5000714) | `5000714`, 2024-10-11 | Var and native/const wording |
| [Cast Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Cast_Reference&oldid=5682259) | `5682259`, 2026-08-17 | Maintained mirror; contradictions identified above |
| [Function Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Function_Reference&oldid=4995896) | `4995896`, 2024-10-07 | Special parameter categories |
| [Events Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Events_Reference&oldid=5001532) | `5001532`, 2024-10-11 | Handler syntax |
| [Property Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Property_Reference&oldid=4998906) | `4998906`, 2024-10-08 | Auto const behavior |
| [Group Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Group_Reference&oldid=5001140) | `5001140`, 2024-10-11 | Order and inheritance merge |
| [Flag Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Flag_Reference&oldid=4995796) | `4995796`, 2024-10-07 | Sites and flags |
| [Array Reference](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Array_Reference&oldid=4995239) | `4995239`, 2024-10-07 | Expression sizes and methods |
| [Add](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Add_-_Array&oldid=4995190) | `4995190`, 2024-10-07 | Repeated struct reference |
| [FindStruct](https://fallout.wiki/index.php?title=Resource:Creation_Kit/FindStruct_-_Array&oldid=5145973) | `5145973`, 2025-02-08 | Literal member-name restriction |
| [RFindStruct](https://fallout.wiki/index.php?title=Resource:Creation_Kit/RFindStruct_-_Array&oldid=4998938) | `4998938`, 2024-10-08 | Signature/example disagreement |
| [RegisterForCustomEvent](https://fallout.wiki/index.php?title=Resource:Creation_Kit/RegisterForCustomEvent_-_ScriptObject&oldid=5009810) | `5009810`, 2024-10-19 | Lifecycle notes |
| [SendCustomEvent](https://fallout.wiki/index.php?title=Resource:Creation_Kit/SendCustomEvent_-_ScriptObject&oldid=5010809) | `5010809`, 2024-10-19 | Payload and asynchronous send |
| [Differences from Skyrim](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Differences_from_Skyrim_to_Fallout_4&oldid=5145860) | `5145860`, 2025-02-08 | Migration coverage |
| [Papyrus Compiler](https://fallout.wiki/index.php?title=Resource:Creation_Kit/Papyrus_Compiler&oldid=5146243) | `5146243`, 2025-02-09 | Options and modes |
| [Starfield syntax inventory](https://starfieldwiki.net/w/index.php?title=Starfield_Mod:Papyrus_Syntax_Reference&oldid=99541) | `99541`, 2025-02-10; `PCompiler.dll 4.7.0.5` | Community extraction, explicitly incomplete |
| [OpenPapyrus](https://github.com/fireundubh/OpenPapyrus/tree/39065b24e61a66c070f20d86c5f669490cfa6ef1) | commit `39065b24e61a66c070f20d86c5f669490cfa6ef1` | Maintainer reconstruction, internally inconsistent |
| [Caprica](https://github.com/Orvid/Caprica/tree/e4dee0860914d75e770d3f9ab374f7aba474b701) | commit `e4dee0860914d75e770d3f9ab374f7aba474b701` | Experimental syntax is not CK standard |
| [Champollion](https://github.com/Orvid/Champollion/tree/bc961a0bdfb4831f8240e6dacee0818b4bf81e00) | commit `bc961a0bdfb4831f8240e6dacee0818b4bf81e00` | Artifact evidence only |
