# Declarative module schema 1 (pure model checkpoint)

This document accompanies the source-only future
`crates/hoek-core/src/module_manifest.rs` model. It is not a current
Hoek user-facing configuration format. There is no file parser, asset
loader, extension installer, runtime module execution, or networking.

## Types and limits

A pack has schema 1, SDK major 1 and a compatible inclusive minor range,
a namespaced PackId, three numeric version fields and bounded module
and icon arrays. SDK 1.0 is the only supported value in this checkpoint.
A namespace is 2–8 lowercase ASCII components separated by dots,
64 bytes total; each starts with a letter and otherwise allows lowercase
letters, digits, hyphens and underscores. Every module/icon ID is a
strict child of its pack namespace; group IDs are strict children of
their launcher module. `hoek.*` is reserved for host-trusted built-ins.
Pack namespaces must not overlap. Names are not proof of publisher
identity; the future host must keep its own trusted registry.

Display-only labels support localized text, max 128 UTF-8 bytes / 64
characters, no surrounding whitespace, control or selected bidi
formatting characters. Labels are not interpreted as markup, paths,
URLs, commands or identifiers.

| Limit | Value |
|---|---:|
| Modules per pack / dependencies per module | 32 / 8 |
| Icons per pack | 32 |
| Icon dimensions / encoded bytes per icon | 256×256 / 256 KiB |
| Total encoded / decoded RGBA budget | 1 MiB / 2 MiB |
| Groups per launcher / catalog entry references per pack | 8 / 64 |
| Widget width | 8..2048 dp |
| Widget gap/padding | 0..64 dp |
| Theme radius / border | 0..32 / 0..8 dp |
| Theme spacing / font size | 0..64 / 10..40 dp |
| Opacity | 70..100% |

Encoded bytes, dimensions and format in an icon descriptor are *untrusted
metadata*; a future bounded file parser and actual decoder must enforce
its own limits, validate exact packaged data/identity and content, reject
reparse/traversal/external resources, and cap allocation/decoded frames
before use. The pure model represents only Png/Ico asset IDs; no file/URL
path or active SVG/script. For an ICO, decoded budget must include every
decoded frame actually retained, not merely the declared selected icon.

## Example typed data (illustrative Rust model construction)

A data-only, built-in clock renderer with a custom theme:

```rust
let clock = Module {
    id: ModuleId::new("owner.pack.clock")?,
    display_name: Label::new("Время")?,
    version: Version { major: 1, minor: 0, patch: 0 },
    capabilities: vec![Capability::Render, Capability::LocalClock],
    depends_on: vec![],
    kind: ModuleKind::Widget(Widget {
        renderer: WidgetRenderer::Clock,
        data: DataSource::LocalClock,
        layout: WidgetLayout {
            placement: Placement::BottomRight,
            order: 20,
            min_width_dp: 72,
            max_width_dp: 180,
            padding_dp: 4,
            gap_dp: 8,
        },
        icon: Some(IconRef::BuiltIn(BuiltInIcon::Clock)),
        style_theme: Some(ModuleId::new("owner.pack.square")?),
        interaction: None,
    }),
};
let square = Module {
    id: ModuleId::new("owner.pack.square")?,
    display_name: Label::new("Square")?,
    version: Version { major: 1, minor: 0, patch: 0 },
    capabilities: vec![Capability::Render],
    depends_on: vec![],
    kind: ModuleKind::Theme(Theme {
        base: None,
        palette: vec![
            ColorBinding {
                token: ColorToken::Accent,
                value: ColorValue::Literal(Rgb::new(84, 166, 255)),
            },
            ColorBinding {
                token: ColorToken::Focus,
                value: ColorValue::Reference(ColorToken::Accent),
            },
        ],
        style: ThemeStyle::default(),
    }),
};
let pack = Pack {
    schema: SCHEMA,
    sdk: SdkRange { major: 1, min_minor: 0, max_minor: 0 },
    id: PackId::new("owner.pack")?,
    version: Version { major: 1, minor: 0, patch: 0 },
    modules: vec![clock, square],
    icons: vec![],
};
let approved = Policy::new(
    Origin::OwnerDataOnly,
    &[Capability::Render, Capability::LocalClock],
    vec![],
)?;
let checked = validate(&pack, &approved)?;
```

The theme dependency is implicit through `style_theme`; do not also
include it in `depends_on`. Validated initialization order is
deterministic and dependencies precede dependents; renderer placement
order should be a separate stable sort by (placement, order, module ID).
Cycles and duplicate edges fail instead of guessing.

Theme colors fall back to the fixed stock palette unless a local
binding overrides them. An optional base theme must be in the same
pack; inherit its resolved concrete colors. Child alias references
resolve against child overrides or inherited colors. Ancestor aliases
do not suddenly change when descendants replace a token. Alias cycles,
duplicate tokens and out-of-range geometry fail. Geometry is explicit
for each theme; default radius is 0. High contrast and reduced motion
remain host accessibility overrides; successful validation is not a
claim that every valid palette is readable.

A launcher module groups approved catalog IDs:

```rust
let tools = LauncherGroup {
    id: GroupId::new("owner.pack.apps.tools")?,
    label: Label::new("Tools")?,
    icon: Some(IconRef::BuiltIn(BuiltInIcon::AppCatalog)),
    entries: vec![CatalogId::new("local.editor")?],
};
let apps = Module {
    id: ModuleId::new("owner.pack.apps")?,
    display_name: Label::new("Apps")?,
    version: Version { major: 1, minor: 0, patch: 0 },
    capabilities: vec![Capability::Render, Capability::CatalogView],
    depends_on: vec![],
    kind: ModuleKind::Launcher(Launcher { groups: vec![tools], style_theme: None }),
};
```

The trusted host must independently include `local.editor` in its
approved catalog. A catalog ID is not an executable path or an execute
request. The manifest only describes visual grouping; the reviewed
launcher host acts on explicit actual user selection via its own
validated app catalog. A module cannot initiate an app launch.

## Renderer contract and permissions

Widget renderer/data pairings are closed:

| Renderer | Data source | Optional interaction |
|---|---|---|
| Workspaces | DesktopSummary | SelectExistingDesktop |
| ManagedCount | LayoutSummary | None |
| Health | HealthSummary | OpenHoekSettings |
| Clock | LocalClock | None |
| Battery | BatteryStatus | None |
| Cpu / Memory | ResourceMetrics | None |

Every module declares its *exact* required capabilities; redundant,
unused, incompatible or missing capabilities fail. Trusted host
Policy selects origin and grants, separately from manifest. In
schema 1, external OwnerDataOnly packs cannot obtain the two control
capabilities even if the host incorrectly passes their grants.
Built-in interaction is only a typed annotation, not an automatic
action. Execution must pass current explicit user interaction,
native ownership/session/context and IPC controls separately.
Resource metrics require owner grant and future visible-only bounded
sampling; no process telemetry or private window contents.

There are no executable module dependencies, arbitrary hooks,
filesystem requests, shell expressions, URLs, input capture,
script evaluators, dynamic libraries, installation actions or remote
API calls. Module version does not resolve or fetch packages.

Before a public SDK, implement a bounded bytes parser, exact recognized
fields/duplicate-key handling, separate strict file/decoder budgets,
signed provenance/owner authorization, deterministic accessibility and
rendering, and approved test fixtures. The existing IPC protocol model
and this module schema are pure independent types, not yet integrated.
